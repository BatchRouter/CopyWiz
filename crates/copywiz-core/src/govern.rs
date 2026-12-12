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
        Gate { limit: AtomicUsize::new(limit.max(1)), active: Mutex::new(0), cv: Condvar::new() }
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
    let mut best_rate = 0.0f64;
    let mut best_limit = gate.limit();
    let mut slow_start = true;
    let mut probe_up = true;
    let mut weak = 0;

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
            if (el >= Duration::from_millis(300) && completed() - c0 >= 2 * limit as u64) || el >= Duration::from_secs(10) {
                break;
            }
        }
        let rate = (progress() - p0) / t0.elapsed().as_secs_f64();
        if trace.len() < 256 {
            trace.push((start.elapsed().as_secs_f64(), limit, rate));
        }

        if rate > best_rate * if slow_start { 1.10 } else { 1.03 } {
            best_rate = rate;
            best_limit = limit;
            weak = 0;
            if slow_start {
                gate.set((limit * 2).min(max));
                if limit * 2 > max {
                    slow_start = false;
                }
                continue;
            }
            // A step paid off: keep going the same way.
            let step = (limit / 4).max(1);
            gate.set(if probe_up { (limit + step).min(max) } else { limit.saturating_sub(step).max(1) });
            continue;
        }

        if slow_start {
            // Doubling stopped helping: settle on the best and start fine-tuning.
            slow_start = false;
            gate.set(best_limit);
            continue;
        }

        if rate < best_rate * 0.6 {
            // Far below the best: something else is competing. Back off, and let the best decay
            // so the controller can rediscover the new optimum.
            weak += 1;
            if weak >= 2 {
                gate.set((limit / 2).max(1));
                best_rate *= 0.7;
                weak = 0;
                continue;
            }
        }

        // No gain: go back to the best and probe the other direction next time.
        probe_up = !probe_up;
        let step = (best_limit / 4).max(1);
        gate.set(if probe_up { (best_limit + step).min(max) } else { best_limit.saturating_sub(step).max(1) });
        // Remember the best's rate may drift; decay it a little so stale peaks don't freeze us.
        best_rate *= 0.98;
    }
    trace
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;
    use std::sync::Arc;

    /// A fake workload whose throughput peaks at 8 workers: the controller should end near it.
    #[test]
    fn finds_the_knee() {
        let gate = Arc::new(Gate::new(2));
        let done = Arc::new(AtomicBool::new(false));
        let work = Arc::new(AtomicU64::new(0));
        let (g, d, w) = (gate.clone(), done.clone(), work.clone());
        let sim = std::thread::spawn(move || {
            let t0 = Instant::now();
            while t0.elapsed() < Duration::from_secs(6) {
                let n = g.limit() as f64;
                // Throughput rises to 8 and collapses beyond it, like the measured knee.
                let rate = if n <= 8.0 { n * 100.0 } else { 800.0 - (n - 8.0) * 60.0 };
                w.fetch_add((rate.max(10.0) / 20.0) as u64, Relaxed);
                std::thread::sleep(Duration::from_millis(50));
            }
            d.store(true, Relaxed);
        });
        let w2 = work.clone();
        let w3 = work.clone();
        let trace = control(&gate, 32, &done, move || w2.load(Relaxed) as f64, move || w3.load(Relaxed));
        sim.join().unwrap();
        let end = gate.limit();
        assert!((5..=12).contains(&end), "ended at {end}, trace {trace:?}");
    }
}
