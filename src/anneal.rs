use rand::{Rng, SeedableRng};
use rand_chacha::ChaCha8Rng;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    Scatter,
    Ring,
    Grid,
    Clusters,
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

pub fn gen_cities(n: usize, layout: Layout, rng: &mut ChaCha8Rng) -> Vec<[f64; 2]> {
    match layout {
        Layout::Scatter => (0..n)
            .map(|_| [rng.random::<f64>(), rng.random::<f64>()])
            .collect(),
        Layout::Ring => {
            let r = 0.40;
            (0..n)
                .map(|i| {
                    let a = (i as f64) * std::f64::consts::TAU / n as f64;
                    let j = 0.03;
                    [
                        0.5 + r * a.cos() + (rng.random::<f64>() - 0.5) * j,
                        0.5 + r * a.sin() + (rng.random::<f64>() - 0.5) * j,
                    ]
                })
                .collect()
        }
        Layout::Grid => {
            let cols = (n as f64).sqrt().ceil() as usize;
            let spacing = 1.0 / (cols.max(2) as f64 - 1.0).max(1.0) * 0.8;
            (0..n)
                .map(|i| {
                    let x = i % cols;
                    let y = i / cols;
                    let j = spacing * 0.15;
                    [
                        0.1 + x as f64 * spacing + (rng.random::<f64>() - 0.5) * j,
                        0.1 + y as f64 * spacing + (rng.random::<f64>() - 0.5) * j,
                    ]
                })
                .collect()
        }
        Layout::Clusters => {
            let k = (n / 20).clamp(3, 8);
            let centers: Vec<[f64; 2]> = (0..k)
                .map(|_| [0.15 + rng.random::<f64>() * 0.7, 0.15 + rng.random::<f64>() * 0.7])
                .collect();
            (0..n)
                .map(|i| {
                    let c = centers[i % k];
                    let g = |v: f64| (v * 2.0 - 1.0) * 0.06;
                    [c[0] + g(rng.random::<f64>()), c[1] + g(rng.random::<f64>())]
                })
                .collect()
        }
    }
}

pub fn tour_cost(points: &[[f64; 2]], tour: &[usize]) -> f64 {
    let n = tour.len();
    (0..n)
        .map(|k| dist(points[tour[k]], points[tour[(k + 1) % n]]))
        .sum()
}

pub struct Annealer {
    pub points: Vec<[f64; 2]>,
    pub tour: Vec<usize>,
    pub cost: f64,
    pub best_tour: Vec<usize>,
    pub best_cost: f64,
    pub temp: f64,
    pub temp0: f64,
    pub step: u64,
    rng: ChaCha8Rng,
    freeze_at: f64,
}

impl Annealer {
    pub fn new(points: Vec<[f64; 2]>, temp0: f64, seed: u64) -> Self {
        let n = points.len();
        let mut rng = ChaCha8Rng::seed_from_u64(seed);
        let mut tour: Vec<usize> = (0..n).collect();
        for i in (1..n).rev() {
            let j = rng.random_range(0..=i);
            tour.swap(i, j);
        }
        let cost = tour_cost(&points, &tour);
        Self {
            best_tour: tour.clone(),
            best_cost: cost,
            temp: temp0,
            temp0,
            freeze_at: temp0 * 1e-4,
            rng,
            points,
            tour,
            cost,
            step: 0,
        }
    }

    /// One 2-opt Metropolis move. Returns true if the move was accepted.
    pub fn step(&mut self) -> bool {
        let n = self.tour.len();
        if n < 4 {
            return false;
        }
        let mut u = 0usize;
        let mut v = 1usize;
        let mut ok = false;
        for _ in 0..8 {
            u = self.rng.random_range(0..n);
            v = self.rng.random_range(0..n);
            if u > v {
                std::mem::swap(&mut u, &mut v);
            }
            if v > u && !(u == 0 && v == n - 1) {
                ok = true;
                break;
            }
        }
        if !ok {
            return false;
        }

        let p = &self.points;
        let t = &self.tour;
        let a = p[t[(u + n - 1) % n]];
        let b = p[t[u]];
        let c = p[t[v]];
        let d = p[t[(v + 1) % n]];
        let delta = dist(a, c) + dist(b, d) - dist(a, b) - dist(c, d);

        let accept = delta < 0.0
            || (-delta / self.temp).exp() > self.rng.random::<f64>();
        if accept {
            self.tour[u..=v].reverse();
            self.cost += delta;
            if self.cost < self.best_cost {
                self.best_cost = self.cost;
                self.best_tour = self.tour.clone();
            }
        }
        accept
    }

    pub fn cool(&mut self, alpha: f64) {
        self.temp = (self.temp * alpha).max(1e-9);
        self.step += 1;
    }

    pub fn frozen(&self) -> bool {
        self.temp <= self.freeze_at
    }

    pub fn reheat(&mut self) {
        self.temp = self.temp0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rng(seed: u64) -> ChaCha8Rng {
        ChaCha8Rng::seed_from_u64(seed)
    }

    #[test]
    fn cities_in_bounds_and_counted() {
        for layout in [Layout::Scatter, Layout::Ring, Layout::Grid, Layout::Clusters] {
            let cities = gen_cities(150, layout, &mut rng(7));
            assert_eq!(cities.len(), 150);
            for c in cities {
                assert!(c[0] > -0.05 && c[0] < 1.05 && c[1] > -0.05 && c[1] < 1.05);
            }
        }
    }

    #[test]
    fn tour_cost_invariant_under_reversal() {
        let cities = gen_cities(60, Layout::Scatter, &mut rng(1));
        let a = Annealer::new(cities.clone(), 10.0, 42);
        let mut rev = a.tour.clone();
        rev.reverse();
        assert!((tour_cost(&cities, &a.tour) - tour_cost(&cities, &rev)).abs() < 1e-9);
    }

    #[test]
    fn annealing_improves_a_lot() {
        let cities = gen_cities(100, Layout::Scatter, &mut rng(3));
        let mut an = Annealer::new(cities, 10.0, 99);
        let init = an.cost;
        for _ in 0..30_000 {
            an.step();
            an.cool(0.995);
        }
        assert!(
            an.best_cost < init * 0.5,
            "best {} vs init {}",
            an.best_cost,
            init
        );
    }

    #[test]
    fn permutation_preserved() {
        let cities = gen_cities(50, Layout::Clusters, &mut rng(5));
        let mut an = Annealer::new(cities, 5.0, 123);
        for _ in 0..10_000 {
            an.step();
            an.cool(0.999);
        }
        let mut sorted = an.tour.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..50).collect::<Vec<_>>());
    }

    #[test]
    fn freezes_eventually() {
        let cities = gen_cities(40, Layout::Scatter, &mut rng(11));
        let mut an = Annealer::new(cities, 1.0, 7);
        let mut steps = 0;
        while !an.frozen() {
            an.step();
            an.cool(0.99);
            steps += 1;
            assert!(steps < 100_000, "never froze");
        }
    }
}
