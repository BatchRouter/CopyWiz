//! Self-tuning concurrency: how many files to copy at once, found while copying.
//!
//! The best number depends on the machine, the disks, the network and the antivirus, and it
//! has a sharp knee (bench FINDINGS: 8 threads 3.5 s, 32 threads 13.7 s on one SSD; the old
//! 24 threads took 17 min to a NAS). So instead of guessing, a controller watches throughput:
//!
//! 1. Slow start: begin at the route's default and double while throughput rises > 10 %.
//! 2. Hill climb: try one step up or down; keep a step only if it beats the best by > 3 %.
//! 3. Back off: if throughput falls far below the best (something else got busy), halve.
//!
//! In the spirit of TCP congestion control and of Falcon (SC'21) / Netflix concurrency-limits;
//! see research/hdd_nas_algorithms.md.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

/// Lets at most `limit` workers copy at once; the controller moves the limit.
pub struct Gate {
    limit: AtomicUsize,
    active: Mutex<usize>,
    cv: Condvar,
}

impl Gate {
    pub fn new(limit: usize) -> Self {
        Gate {
            limit: AtomicUsize::new(limit.max(1)),
            active: Mutex::new(0),
            cv: Condvar::new(),
        }
    }
    pub fn acquire(&self) {
        let mut a = self.active.lock().unwrap();
        while *a >= self.limit.load(Relaxed) {
            a = self.cv.wait(a).unwrap();
        }
        *a += 1;
    }
    pub fn release(&self) {
        *self.active.lock().unwrap() -= 1;
        self.cv.notify_one();
    }
    pub fn limit(&self) -> usize {
        self.limit.load(Relaxed)
    }
    fn set(&self, n: usize) {
        self.limit.store(n.max(1), Relaxed);
        self.cv.notify_all();
    }
}

/// One controller decision, for the summary: seconds since start, limit, measured rate.
pub type Step = (f64, usize, f64);

/// The decision logic, separate from clocks and threads so it can be tested exactly.
///
/// After slow start it alternates: exploit (run at the best limit, which also re-measures it),
/// then probe one step up or down, then back to the best, then probe the other way. A probe
/// that beats the best becomes the new best and the climb continues in that direction. If a
/// re-measurement at the best collapses (the machine got busier), the limit is halved.
pub struct Climber {
    max: usize,
    best_rate: f64,
    best_limit: usize,
    slow_start: bool,
    probe_up: bool,
}

impl Climber {
    pub fn new(start: usize, max: usize) -> Self {
        Climber {
            max,
            best_rate: 0.0,
            best_limit: start.max(1),
            slow_start: true,
            probe_up: true,
        }
    }

    fn step(&self, from: usize) -> usize {
        let step = (from / 6).max(1);
        if self.probe_up {
            (from + step).min(self.max)
        } else {
            from.saturating_sub(step).max(1)
        }
    }

    /// Given the limit that was in force and the rate it achieved, the next limit to try.
    pub fn next(&mut self, limit: usize, rate: f64) -> usize {
        if self.slow_start {
            if rate > self.best_rate * 1.10 {
                self.best_rate = rate;
                self.best_limit = limit;
                if limit * 2 <= self.max {
                    return limit * 2;
                }
            }
            // Doubling stopped helping (or hit the cap): settle on the best, then fine-tune.
            self.slow_start = false;
            return self.best_limit;
        }
        if limit == self.best_limit {
            // Exploit window = a fresh measurement of the best.
            if self.best_rate > 0.0 && rate < self.best_rate * 0.6 {
                // The same setting got much slower: something else is busy. Back off and
                // forget the old rate, so the new optimum can be found.
                self.best_limit = (limit / 2).max(1);
                self.best_rate = 0.0;
                return self.best_limit;
            }
            self.best_rate = rate;
            return self.step(limit);
        }
        // A probe window.
        if rate > self.best_rate * 1.03 {
            self.best_rate = rate;
            self.best_limit = limit;
            return self.step(limit); // it paid off: keep climbing the same way
        }
        self.probe_up = !self.probe_up;
        self.best_limit
    }
}

/// Runs until `done` is set. `progress()` returns completed work units (monotonic);
/// `completed()` the number of finished files (to size measurement windows).
pub fn control(
    gate: &Gate,
    max: usize,
    done: &AtomicBool,
    progress: impl Fn() -> f64,
    completed: impl Fn() -> u64,
) -> Vec<Step> {
    let start = Instant::now();
    let mut trace: Vec<Step> = Vec::new();
    let mut climber = Climber::new(gate.limit(), max);
    while !done.load(Relaxed) {
        // A window lasts at least 300 ms and covers a couple of files per worker, so a slow
        // network share still gets a meaningful sample (capped at 10 s).
        let (p0, c0, t0, limit) = (progress(), completed(), Instant::now(), gate.limit());
        loop {
            std::thread::sleep(Duration::from_millis(50));
            if done.load(Relaxed) {
                return trace;
            }
            let el = t0.elapsed();
            if (el >= Duration::from_millis(300) && completed() - c0 >= 2 * limit as u64)
                || el >= Duration::from_secs(10)
            {
                break;
            }
        }
        let rate = (progress() - p0) / t0.elapsed().as_secs_f64();
        if trace.len() < 256 {
            trace.push((start.elapsed().as_secs_f64(), limit, rate));
        }
        gate.set(climber.next(limit, rate));
    }
    trace
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Throughput rises to a peak at 8 workers and collapses beyond, like the measured knee.
    fn knee(n: usize) -> f64 {
        let n = n as f64;
        if n <= 8.0 {
            n * 100.0
        } else {
            (800.0 - (n - 8.0) * 60.0).max(10.0)
        }
    }

    fn run(start: usize, max: usize, rate: impl Fn(usize) -> f64, steps: usize) -> Vec<usize> {
        let mut c = Climber::new(start, max);
        let mut limit = start;
        let mut seen = vec![limit];
        for _ in 0..steps {
            limit = c.next(limit, rate(limit));
            seen.push(limit);
        }
        seen
    }

    #[test]
    fn finds_the_knee_from_below() {
        let seen = run(2, 32, knee, 30);
        let tail = &seen[seen.len() - 10..];
        // It keeps probing one step either side, but half its windows are spent at the best.
        assert!(tail.iter().all(|&n| (6..=10).contains(&n)), "{seen:?}");
        assert!(tail.iter().filter(|&&n| n == 8).count() >= 5, "{seen:?}");
    }

    #[test]
    fn finds_the_knee_from_above() {
        let seen = run(24, 32, knee, 40);
        let tail = &seen[seen.len() - 10..];
        assert!(tail.iter().all(|&n| (6..=10).contains(&n)), "{seen:?}");
        assert!(tail.iter().filter(|&&n| n == 8).count() >= 5, "{seen:?}");
    }

    /// A flat curve (e.g. bandwidth-bound) must not wander off to extremes.
    #[test]
    fn stays_put_on_a_plateau() {
        let seen = run(8, 64, |n| if n < 4 { n as f64 * 200.0 } else { 800.0 }, 40);
        assert!(seen.iter().all(|&n| n <= 24), "{seen:?}");
    }

    #[test]
    fn backs_off_when_the_world_gets_slower() {
        let mut c = Climber::new(8, 32);
        let mut limit = 8;
        for _ in 0..20 {
            limit = c.next(limit, knee(limit));
        }
        // Something else starts competing: everything is 3x slower now.
        let before = limit;
        for _ in 0..4 {
            limit = c.next(limit, knee(limit) / 3.0);
        }
        assert!(limit < before, "{before} -> {limit}");
    }

    #[test]
    fn gate_never_admits_more_than_the_limit() {
        use std::sync::atomic::AtomicUsize;
        use std::sync::Arc;
        let gate = Arc::new(Gate::new(3));
        let inside = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let hs: Vec<_> = (0..12)
            .map(|_| {
                let (g, i, p) = (gate.clone(), inside.clone(), peak.clone());
                std::thread::spawn(move || {
                    for _ in 0..50 {
                        g.acquire();
                        let now = i.fetch_add(1, Relaxed) + 1;
                        p.fetch_max(now, Relaxed);
                        std::thread::yield_now();
                        i.fetch_sub(1, Relaxed);
                        g.release();
                    }
                })
            })
            .collect();
        for h in hs {
            h.join().unwrap();
        }
        assert!(peak.load(Relaxed) <= 3);
    }
}
