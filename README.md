# anneal

Simulated annealing, served from a single Rust binary.

A 2-opt traveling-salesman annealer runs **on the server** (axum + tokio).
The browser is only a viewport: it opens one WebSocket, receives ~30 frames a
second, and draws the tour melting into place. Every annealing step — the
Metropolis accept/reject, the geometric cooling — happens in Rust.

## Run

    cargo run --release

Then open http://localhost:8123.

`ANNEAL_ADDR` overrides the bind address (default `127.0.0.1:8123`).

## What you see

- **cyan tour** — the current state; its color tracks temperature (red = hot,
  blue = cold) and it rips itself apart while hot
- **gold tour** — best-ever state found
- **energy chart** — tour cost (cyan), best cost (gold), temperature (dashed)

Controls: layout (scatter / ring / grid / clusters), city count, start
temperature, cooling rate α and speed are adjustable; α and speed apply live
mid-run. Pause, single-step, and reheat (raise the temperature again, keeping
the best-ever tracker) work on the same run.

## The schedule

Moves are 2-opt segment reversals with an O(1) edge-delta. A move is accepted
if it shortens the tour, or with probability `exp(-ΔE/T)` otherwise. `T` decays
geometrically (`T ← α·T`); the run freezes when `T ≤ T₀·10⁻⁴`. RNG is a seeded
ChaCha8, so a given seed reproduces the same instance and the same anneal.

## Protocol

`GET /api/anneal` upgrades to a WebSocket.

Client → server JSON: `start` (params: layout, cities, temp0, alpha, seed,
speed), `tune` (live speed/alpha), `pause`, `resume`, `step`, `reheat`.
Server → client: `init` (cities), `frame` (step, temp, cost, best, tour,
bestTour, done, …), `error`.

All parameters are validated server-side; bad input returns an `error` frame,
never a panic.

## Docker

    docker build -t anneal .
    docker run -p 8123:8123 -e ANNEAL_ADDR=0.0.0.0:8123 anneal

## Tests

    cargo test

Five tests: city generation bounds, tour-cost invariance under reversal,
annealing quality, permutation validity, and eventual freezing.
