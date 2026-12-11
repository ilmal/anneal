mod anneal;

use anneal::{gen_cities, Annealer, Layout};
use axum::{
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    http::{header, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::get,
    Router,
};
use futures::{SinkExt, StreamExt};
use rand::SeedableRng;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

const INDEX_HTML: &str = include_str!("static/index.html");
const APP_JS: &str = include_str!("static/app.js");
const STYLE_CSS: &str = include_str!("static/style.css");

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
enum WsOut {
    Init {
        cities: Vec<[f64; 2]>,
        seed: u64,
        temp0: f64,
    },
    Frame {
        step: u64,
        temp: f64,
        cost: f64,
        best: f64,
        acc_ema: f32,
        steps_per_sec: f64,
        accepted: bool,
        new_best: bool,
        tour: Vec<u32>,
        best_tour: Vec<u32>,
        done: bool,
    },
    Error {
        message: String,
    },
}

/// Never deserialized from JSON: "bad" is only constructed when parsing fails.
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
#[serde(rename_all_fields = "camelCase")]
enum WsIn {
    Start { params: ParamsIn },
    Tune { speed: Option<u16>, alpha: Option<f64> },
    Pause,
    Resume,
    Step,
    Reheat,
    #[serde(other)]
    Bad,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ParamsIn {
    layout: Layout,
    cities: u16,
    temp0: f64,
    alpha: f64,
    seed: u64,
    speed: u16,
}

#[derive(Debug, Clone)]
struct Params {
    layout: Layout,
    cities: usize,
    temp0: f64,
    alpha: f64,
    seed: u64,
    speed: u32,
}

fn validate(p: ParamsIn) -> Result<Params, String> {
    if !(4..=600).contains(&p.cities) {
        return Err("cities must be 4..=600".into());
    }
    if !(1e-2..=1e3).contains(&p.temp0) {
        return Err("temp0 must be 0.01..=1000".into());
    }
    if !(0.5..=0.99999).contains(&p.alpha) {
        return Err("alpha must be 0.5..=0.99999".into());
    }
    if !(1..=50_000).contains(&p.speed) {
        return Err("speed must be 1..=50000 steps/frame".into());
    }
    Ok(Params {
        layout: p.layout,
        cities: p.cities as usize,
        temp0: p.temp0,
        alpha: p.alpha,
        seed: p.seed,
        speed: p.speed as u32,
    })
}

struct Run {
    an: Annealer,
    speed: u32,
    alpha: f64,
    acc_ema: f32,
    last_accepted: bool,
    last_report: (u64, Instant),
    done: bool,
}

impl Run {
    fn new(p: &Params) -> Self {
        let cities = gen_cities(
            p.cities,
            p.layout,
            &mut rand_chacha::ChaCha8Rng::seed_from_u64(p.seed),
        );
        Self {
            an: Annealer::new(cities, p.temp0, p.seed ^ 0xdead_beef_cafe_f00d),
            speed: p.speed,
            alpha: p.alpha,
            acc_ema: 0.0,
            last_accepted: false,
            last_report: (0, Instant::now()),
            done: false,
        }
    }
}

async fn index() -> Html<&'static str> {
    Html(INDEX_HTML)
}

async fn app_js() -> Response {
    (
        [
            (header::CONTENT_TYPE, "application/javascript; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        APP_JS,
    )
        .into_response()
}

async fn style_css() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        STYLE_CSS,
    )
        .into_response()
}

async fn health() -> Response {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/json")],
        format!(
            "{{\"ok\":true,\"service\":\"anneal\",\"version\":\"{}\"}}",
            env!("CARGO_PKG_VERSION")
        ),
    )
        .into_response()
}

async fn ws_handler(ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(handle_socket)
}

fn frame_out(r: &mut Run, new_best: bool) -> WsOut {
    let dt = r.last_report.1.elapsed().as_secs_f64().max(1e-6);
    let dstep = r.an.step - r.last_report.0;
    let sps = dstep as f64 / dt;
    r.last_report = (r.an.step, Instant::now());
    WsOut::Frame {
        step: r.an.step,
        temp: r.an.temp,
        cost: r.an.cost,
        best: r.an.best_cost,
        acc_ema: r.acc_ema,
        steps_per_sec: sps,
        accepted: r.last_accepted,
        new_best,
        tour: r.an.tour.iter().map(|&i| i as u32).collect(),
        best_tour: r.an.best_tour.iter().map(|&i| i as u32).collect(),
        done: r.done,
    }
}

async fn send_error(tx: &mpsc::Sender<WsOut>, message: String) -> bool {
    tx.send(WsOut::Error { message }).await.is_err()
}

async fn handle_socket(socket: WebSocket) {
    let (mut sink, mut stream) = socket.split();
    let (tx, mut rx) = mpsc::channel::<WsOut>(256);
    let pump = tokio::spawn(async move {
        while let Some(out) = rx.recv().await {
            let Ok(json) = serde_json::to_string(&out) else {
                continue;
            };
            if sink.send(Message::Text(json.into())).await.is_err() {
                break;
            }
        }
    });

    let (cmd_tx, mut cmd_rx) = mpsc::channel::<WsIn>(32);
    let reader = tokio::spawn(async move {
        while let Some(Ok(msg)) = stream.next().await {
            match msg {
                Message::Text(t) => {
                    let cmd = serde_json::from_slice::<WsIn>(t.as_bytes()).unwrap_or(WsIn::Bad);
                    if cmd_tx.send(cmd).await.is_err() {
                        break;
                    }
                }
                Message::Close(_) => break,
                _ => {}
            }
        }
    });

    let mut run: Option<Run> = None;
    let mut paused = false;

    loop {
        let Some(r) = run.as_mut() else {
            match cmd_rx.recv().await {
                Some(WsIn::Start { params }) => match validate(params) {
                    Ok(p) => {
                        let fresh = Run::new(&p);
                        let init = WsOut::Init {
                            cities: fresh.an.points.clone(),
                            seed: p.seed,
                            temp0: p.temp0,
                        };
                        if tx.send(init).await.is_err() {
                            break;
                        }
                        paused = false;
                        run = Some(fresh);
                    }
                    Err(message) => {
                        if send_error(&tx, message).await {
                            break;
                        }
                    }
                },
                Some(WsIn::Bad) => {
                    if send_error(&tx, "unparseable command".to_owned()).await {
                        break;
                    }
                }
                None => break,
                _ => {}
            }
            continue;
        };

        enum Out {
            Continue,
            Break,
        }

        let action = tokio::select! {
            cmd = cmd_rx.recv() => match cmd {
                None | Some(WsIn::Bad) => Out::Break,
                Some(WsIn::Start { params }) => match validate(params) {
                    Ok(p) => {
                        let fresh = Run::new(&p);
                        let init = WsOut::Init {
                            cities: fresh.an.points.clone(),
                            seed: p.seed,
                            temp0: p.temp0,
                        };
                        if tx.send(init).await.is_err() {
                            Out::Break
                        } else {
                            paused = false;
                            *r = fresh;
                            Out::Continue
                        }
                    }
                    Err(message) => {
                        let _ = tx
                            .send(WsOut::Error { message })
                            .await;
                        Out::Continue
                    }
                },
                Some(WsIn::Tune { speed, alpha }) => {
                    if let Some(s) = speed {
                        r.speed = s.clamp(1, 50_000) as u32;
                    }
                    if let Some(a) = alpha {
                        if (0.5..=0.99999).contains(&a) {
                            r.alpha = a;
                        }
                    }
                    Out::Continue
                }
                Some(WsIn::Pause) => {
                    paused = true;
                    Out::Continue
                }
                Some(WsIn::Resume) => {
                    paused = false;
                    Out::Continue
                }
                Some(WsIn::Step) => {
                    if tx.send(frame_out(r, false)).await.is_err() {
                        Out::Break
                    } else {
                        Out::Continue
                    }
                }
                Some(WsIn::Reheat) => {
                    r.an.reheat();
                    r.done = false;
                    Out::Continue
                }
            },
            _ = tokio::time::sleep(Duration::from_millis(33)), if !paused && !r.done => {
                let mut accepted_any = false;
                let mut improved = false;
                for _ in 0..r.speed {
                    let before = r.an.best_cost;
                    if r.an.step() {
                        accepted_any = true;
                    }
                    r.an.cool(r.alpha);
                    if r.an.best_cost < before {
                        improved = true;
                    }
                }
                r.last_accepted = accepted_any;
                r.acc_ema = 0.8 * r.acc_ema + 0.2 * if accepted_any { 1.0 } else { 0.0 };
                if tx.send(frame_out(r, improved)).await.is_err() {
                    Out::Break
                } else if r.an.frozen() || r.an.step >= 5_000_000 {
                    r.done = true;
                    Out::Continue
                } else {
                    Out::Continue
                }
            }
        };

        let mut broke = false;
        if let Out::Break = action {
            broke = true;
        } else if r.done {
            let mut out = frame_out(r, false);
            if let WsOut::Frame { ref mut done, .. } = out {
                *done = true;
            }
            if tx.send(out).await.is_err() {
                broke = true;
            }
        }
        if broke {
            break;
        }
    }

    drop(tx);
    reader.abort();
    let _ = pump.await;
}

#[tokio::main]
async fn main() {
    let addr: std::net::SocketAddr = std::env::var("ANNEAL_ADDR")
        .unwrap_or_else(|_| "127.0.0.1:8123".to_owned())
        .parse()
        .expect("ANNEAL_ADDR must be a socket address");

    let app = Router::new()
        .route("/", get(index))
        .route("/app.js", get(app_js))
        .route("/style.css", get(style_css))
        .route("/api/anneal", get(ws_handler))
        .route("/api/health", get(health));

    let listener = tokio::net::TcpListener::bind(addr).await.expect("failed to bind");
    println!(
        "anneal v{} serving on http://{addr}",
        env!("CARGO_PKG_VERSION")
    );

    axum::serve(listener, app).await.expect("server error");
}
