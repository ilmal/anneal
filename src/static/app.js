"use strict";

const $ = (id) => document.getElementById(id);

const els = {
  tour: $("tour"), chart: $("chart"), stage: $("stage"),
  status: $("status"), statusText: $("status-text"),
  step: $("st-step"), temp: $("st-temp"), cost: $("st-cost"),
  best: $("st-best"), acc: $("st-acc"), rate: $("st-rate"),
  frozen: $("frozen"), wsState: $("ws-state"),
  layout: $("layout"), cities: $("cities"), citiesOut: $("cities-out"),
  temp0: $("temp0"), temp0Out: $("temp0-out"),
  alpha: $("alpha"), alphaOut: $("alpha-out"),
  speed: $("speed"), speedOut: $("speed-out"),
  seedOut: $("seed-out"), reroll: $("reroll"),
  start: $("start"), pause: $("pause"), stepBtn: $("step-btn"), reheat: $("reheat"),
  showBest: $("show-best"), tuneNote: $("tune-note"),
};

const COLD = [86, 200, 255];   // cyan
const HOT = [255, 93, 73];     // red-orange
const GOLD = "#ffb703";

const S = {
  ws: null, wsUp: false,
  running: false, paused: false, frozen: false,
  params: {
    layout: "scatter",
    cities: 120,
    temp0: 10,
    alpha: 0.9995,
    seed: (Math.random() * 0xffffffff) >>> 0,
    speed: 30,
  },
  cities: null, tour: null, bestTour: null,
  step: 0, temp: 0, cost: NaN, best: NaN, acc: NaN, rate: NaN,
  hist: { cost: [], best: [], temp: [] },
  dirty: true, dirtyChart: true,
};

/* slider <-> value mappings (log-ish) */
const s2temp0 = (v) => 0.5 * Math.pow(10, (v / 100) * 2.3);
const temp02s = (t) => Math.round((Math.log10(t / 0.5) / 2.3) * 100);
const s2alpha = (v) => 1 - Math.pow(10, -(1 + (v / 100) * 3));
const alpha2s = (a) => Math.round(((-Math.log10(1 - a)) - 1) / 3 * 100);
const s2speed = (v) => Math.round(Math.pow(10, 1 + (v / 100) * 2.7));
const speed2s = (s) => Math.round((Math.log10(s) - 1) / 2.7 * 100);

function readSliders() {
  S.params.temp0 = roundSig(s2temp0(+els.temp0.value), 3);
  S.params.alpha = roundSig(s2alpha(+els.alpha.value), 5);
  S.params.speed = s2speed(+els.speed.value);
  S.params.cities = +els.cities.value;
  S.params.layout = els.layout.value;
  els.temp0Out.textContent = fmtTemp(S.params.temp0);
  els.alphaOut.textContent = S.params.alpha.toFixed(4);
  els.speedOut.textContent = S.params.speed + " / frame";
  els.citiesOut.textContent = S.params.cities;
}

function roundSig(x, n) {
  if (x === 0) return 0;
  const d = Math.ceil(Math.log10(Math.abs(x)));
  const p = n - d;
  return Math.round(x * Math.pow(10, p)) / Math.pow(10, p);
}

function fmtTemp(t) {
  if (!isFinite(t)) return "—";
  if (t >= 100) return t.toFixed(0);
  if (t >= 1) return t.toFixed(2);
  if (t >= 0.01) return t.toFixed(3);
  return t.toExponential(1);
}

function fmtRate(r) {
  if (!isFinite(r) || r <= 0) return "—";
  if (r >= 1e6) return (r / 1e6).toFixed(1) + "M";
  if (r >= 1e3) return (r / 1e3).toFixed(1) + "k";
  return r.toFixed(0);
}

/* ---------- websocket ---------- */

let retryMs = 1000;

function scheduleReconnect() {
  setTimeout(connect, retryMs);
  retryMs = Math.min(retryMs * 2, 5000);
}

function connect() {
  let ws;
  const proto = location.protocol === "https:" ? "wss" : "ws";
  try {
    ws = new WebSocket(`${proto}://${location.host}/api/anneal`);
  } catch (e) {
    els.wsState.textContent = "ws error: " + e.message;
    scheduleReconnect();
    return;
  }
  S.ws = ws;
  ws.onopen = () => {
    retryMs = 1000;
    S.wsUp = true;
    els.wsState.textContent = "connected";
    start();
  };
  ws.onmessage = (ev) => {
    let msg;
    try { msg = JSON.parse(ev.data); } catch { return; }
    handleMessage(msg);
  };
  ws.onclose = () => {
    S.wsUp = false;
    S.running = false;
    S.paused = false;
    els.wsState.textContent = "disconnected";
    updateButtons();
    setStatus();
    scheduleReconnect();
  };
  ws.onerror = () => {
    try { ws.close(); } catch { /* already closing */ }
  };
}

function send(obj) {
  if (S.wsUp && S.ws.readyState === WebSocket.OPEN) {
    S.ws.send(JSON.stringify(obj));
  }
}

function start() {
  readSliders();
  S.frozen = false;
  els.frozen.hidden = true;
  S.hist.cost.length = 0;
  S.hist.best.length = 0;
  S.hist.temp.length = 0;
  S.tour = null;
  S.bestTour = null;
  S.dirtyChart = true;
  send({ type: "start", params: { ...S.params } });
  S.running = true;
  S.paused = false;
  updateButtons();
  setStatus();
}

function handleMessage(msg) {
  if (msg.type === "init") {
    S.cities = msg.cities;
    S.params.temp0 = msg.temp0;
    els.seedOut.textContent = msg.seed.toString(16).toUpperCase().padStart(8, "0");
    S.dirty = true;
  } else if (msg.type === "frame") {
    S.step = msg.step;
    S.temp = msg.temp;
    S.cost = msg.cost;
    S.best = msg.best;
    S.acc = msg.accEma;
    S.rate = msg.stepsPerSec;
    S.tour = msg.tour;
    if (msg.newBest || S.bestTour === null) S.bestTour = msg.bestTour;
    if (msg.newBest) flashBest();
    S.hist.cost.push(msg.cost);
    S.hist.best.push(msg.best);
    S.hist.temp.push(msg.temp);
    if (S.hist.cost.length > 720) {
      S.hist.cost.shift(); S.hist.best.shift(); S.hist.temp.shift();
    }
    if (msg.done) {
      S.frozen = true;
      S.running = false;
      els.frozen.hidden = false;
    }
    S.dirty = true;
    S.dirtyChart = true;
    updateStats();
    setStatus();
    if (msg.done) updateButtons();
  } else if (msg.type === "error") {
    els.wsState.textContent = "server: " + msg.message;
  }
}

function flashBest() {
  els.stage.classList.add("newbest");
  clearTimeout(flashBest.t);
  flashBest.t = setTimeout(() => els.stage.classList.remove("newbest"), 320);
}

/* ---------- ui state ---------- */

function setStatus() {
  let cls = "idle", label = "idle";
  if (S.frozen) { cls = "frozen"; label = "frozen"; }
  else if (S.paused) { cls = "paused"; label = "paused"; }
  else if (S.running) {
    const heat = S.params.temp0 > 0 ? S.temp / S.params.temp0 : 0;
    if (heat > 0.4) { cls = "hot"; label = "hot"; }
    else if (heat > 0.05) { cls = "warm"; label = "cooling"; }
    else { cls = "cool"; label = "cold"; }
  }
  els.status.className = "status " + cls;
  els.statusText.textContent = label;
}

function updateButtons() {
  els.start.textContent = S.running ? "restart" : "start";
  els.pause.disabled = !S.running && !S.paused;
  els.pause.textContent = S.paused ? "resume" : "pause";
  els.stepBtn.disabled = !(S.paused && !S.frozen);
  els.reheat.disabled = S.frozen ? false : !(S.running || S.paused);
}

function updateStats() {
  els.step.textContent = S.step.toLocaleString("en-US");
  els.temp.textContent = fmtTemp(S.temp);
  els.cost.textContent = isFinite(S.cost) ? S.cost.toFixed(2) : "—";
  els.best.textContent = isFinite(S.best) ? S.best.toFixed(2) : "—";
  els.acc.textContent = isFinite(S.acc) ? (S.acc * 100).toFixed(0) + "%" : "—";
  els.rate.textContent = fmtRate(S.rate);
}

/* ---------- controls ---------- */

els.layout.addEventListener("change", () => { readSliders(); start(); });

els.cities.addEventListener("input", readSliders);
els.cities.addEventListener("change", () => { readSliders(); start(); });

els.temp0.addEventListener("input", readSliders);
els.temp0.addEventListener("change", () => { readSliders(); start(); });

const tuneFlash = () => {
  els.tuneNote.hidden = false;
  clearTimeout(tuneFlash.t);
  tuneFlash.t = setTimeout(() => { els.tuneNote.hidden = true; }, 1200);
};

els.alpha.addEventListener("input", () => {
  readSliders();
  send({ type: "tune", alpha: S.params.alpha });
  tuneFlash();
});

els.speed.addEventListener("input", () => {
  readSliders();
  send({ type: "tune", speed: S.params.speed });
  tuneFlash();
});

els.start.addEventListener("click", start);

els.pause.addEventListener("click", () => {
  if (S.paused) { send({ type: "resume" }); S.paused = false; }
  else { send({ type: "pause" }); S.paused = true; }
  updateButtons();
  setStatus();
});

els.stepBtn.addEventListener("click", () => send({ type: "step" }));

els.reheat.addEventListener("click", () => {
  send({ type: "reheat" });
  S.frozen = false;
  S.running = true;
  S.paused = false;
  els.frozen.hidden = true;
  updateButtons();
  setStatus();
});

els.reroll.addEventListener("click", () => {
  S.params.seed = (Math.random() * 0xffffffff) >>> 0;
  els.seedOut.textContent = S.params.seed.toString(16).toUpperCase().padStart(8, "0");
  if (S.running || S.frozen || S.paused) start();
});

els.showBest.addEventListener("change", () => { S.dirty = true; });

/* ---------- canvas rendering ---------- */

const tctx = els.tour.getContext("2d");
const cctx = els.chart.getContext("2d");
let dpr = 1;

function sizeCanvas(cv) {
  const r = cv.getBoundingClientRect();
  const w = Math.max(1, Math.round(r.width * dpr));
  const h = Math.max(1, Math.round(r.height * dpr));
  if (cv.width !== w || cv.height !== h) {
    cv.width = w;
    cv.height = h;
    return true;
  }
  return false;
}

function onResize() {
  dpr = Math.min(window.devicePixelRatio || 1, 2);
  if (sizeCanvas(els.tour)) S.dirty = true;
  if (sizeCanvas(els.chart)) S.dirtyChart = true;
}

new ResizeObserver(onResize).observe(els.stage);
new ResizeObserver(onResize).observe(els.chart);
onResize();

const PAD = 24;
function mapPt(p, w, h) {
  return [PAD + p[0] * (w - 2 * PAD), PAD + p[1] * (h - 2 * PAD)];
}

function lerp(a, b, t) { return a + (b - a) * t; }

function heatColor(t) {
  const r = Math.round(lerp(COLD[0], HOT[0], t));
  const g = Math.round(lerp(COLD[1], HOT[1], t));
  const b = Math.round(lerp(COLD[2], HOT[2], t));
  return [r, g, b];
}

function strokeTour(ctx, pts, order, color, width, alpha) {
  ctx.beginPath();
  const n = order.length;
  const [x0, y0] = pts[order[0]];
  ctx.moveTo(x0, y0);
  for (let i = 1; i < n; i++) {
    const [x, y] = pts[order[i]];
    ctx.lineTo(x, y);
  }
  ctx.closePath();
  ctx.strokeStyle = color;
  ctx.globalAlpha = alpha;
  ctx.lineWidth = width;
  ctx.stroke();
  ctx.globalAlpha = 1;
}

function drawTour() {
  const w = els.tour.width, h = els.tour.height;
  tctx.clearRect(0, 0, w, h);
  if (!S.cities) return;

  /* faint grid */
  tctx.strokeStyle = "#1a2330";
  tctx.globalAlpha = 0.35;
  tctx.lineWidth = 1;
  const cells = 12;
  for (let i = 1; i < cells; i++) {
    const gx = Math.round((w / cells) * i) + 0.5;
    const gy = Math.round((h / cells) * i) + 0.5;
    tctx.beginPath(); tctx.moveTo(gx, 0); tctx.lineTo(gx, h); tctx.stroke();
    tctx.beginPath(); tctx.moveTo(0, gy); tctx.lineTo(w, gy); tctx.stroke();
  }
  tctx.globalAlpha = 1;

  const pts = S.cities.map((p) => mapPt(p, w, h));

  /* cities */
  tctx.fillStyle = "#e8eef6";
  for (const [x, y] of pts) {
    tctx.globalAlpha = 0.14;
    tctx.beginPath(); tctx.arc(x, y, 5 * dpr, 0, 7); tctx.fill();
    tctx.globalAlpha = 1;
    tctx.beginPath(); tctx.arc(x, y, 2.2 * dpr, 0, 7); tctx.fill();
  }

  /* best tour */
  if (els.showBest.checked && S.bestTour) {
    strokeTour(tctx, pts, S.bestTour, GOLD, 7 * dpr, 0.10);
    strokeTour(tctx, pts, S.bestTour, GOLD, 2.2 * dpr, 0.92);
  }

  /* current tour, colored by heat */
  if (S.tour && S.running) {
    const t = Math.max(0, Math.min(1, S.temp / S.params.temp0));
    const [r, g, b] = heatColor(t);
    const col = `rgb(${r},${g},${b})`;
    strokeTour(tctx, pts, S.tour, col, (6 + 6 * t) * dpr, 0.08 + 0.14 * t);
    strokeTour(tctx, pts, S.tour, col, 1.4 * dpr, 0.95);
  }
}

function drawChart() {
  const w = els.chart.width, h = els.chart.height;
  cctx.clearRect(0, 0, w, h);
  const { cost, best, temp } = S.hist;
  if (cost.length < 2) return;

  let lo = Infinity, hi = -Infinity, tmax = 0;
  for (let i = 0; i < cost.length; i++) {
    if (cost[i] < lo) lo = cost[i];
    if (cost[i] > hi) hi = cost[i];
    if (best[i] < lo) lo = best[i];
    if (temp[i] > tmax) tmax = temp[i];
  }
  if (!isFinite(lo) || !isFinite(hi) || hi - lo < 1e-9) { hi = lo + 1; }
  const pad = (hi - lo) * 0.08;
  lo -= pad; hi += pad;

  const X = (i) => (i / (cost.length - 1)) * w;
  const Y = (v) => h - ((v - lo) / (hi - lo)) * h;

  /* gridlines */
  cctx.strokeStyle = "#1a2330";
  cctx.globalAlpha = 0.5;
  cctx.lineWidth = 1;
  for (const f of [0.25, 0.5, 0.75]) {
    const gy = Math.round(h * f) + 0.5;
    cctx.beginPath(); cctx.moveTo(0, gy); cctx.lineTo(w, gy); cctx.stroke();
  }
  cctx.globalAlpha = 1;

  const line = (arr, color, width, dash) => {
    cctx.beginPath();
    for (let i = 0; i < arr.length; i++) {
      const x = X(i), y = Y(arr[i]);
      if (i === 0) cctx.moveTo(x, y); else cctx.lineTo(x, y);
    }
    cctx.strokeStyle = color;
    cctx.lineWidth = width;
    cctx.setLineDash(dash || []);
    cctx.stroke();
    cctx.setLineDash([]);
  };

  if (tmax > 0) {
    const Yt = (v) => h - (v / tmax) * h * 0.9;
    cctx.beginPath();
    for (let i = 0; i < temp.length; i++) {
      const x = X(i), y = Yt(temp[i]);
      if (i === 0) cctx.moveTo(x, y); else cctx.lineTo(x, y);
    }
    cctx.strokeStyle = "#b78cff";
    cctx.globalAlpha = 0.7;
    cctx.lineWidth = 1.2 * dpr;
    cctx.setLineDash([5 * dpr, 4 * dpr]);
    cctx.stroke();
    cctx.setLineDash([]);
    cctx.globalAlpha = 1;
  }

  line(best, GOLD, 1.6 * dpr);
  line(cost, "#56c8ff", 1.2 * dpr);

  /* labels */
  cctx.fillStyle = "#7d8ca0";
  cctx.font = `${10 * dpr}px "JetBrains Mono", monospace`;
  cctx.fillText(hi.toFixed(1), 4 * dpr, 11 * dpr);
  cctx.fillText(lo.toFixed(1), 4 * dpr, h - 4 * dpr);
}

function tick() {
  if (S.dirty) { drawTour(); S.dirty = false; }
  if (S.dirtyChart) { drawChart(); S.dirtyChart = false; }
  requestAnimationFrame(tick);
}

/* ---------- boot ---------- */

els.temp0.value = temp02s(S.params.temp0);
els.alpha.value = alpha2s(S.params.alpha);
els.speed.value = speed2s(S.params.speed);
els.seedOut.textContent = S.params.seed.toString(16).toUpperCase().padStart(8, "0");
readSliders();
connect();
requestAnimationFrame(tick);

window.anneal = { state: S, connect, start };
