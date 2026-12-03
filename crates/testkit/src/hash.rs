//! Hash pool timing model: jobs take time proportional to their bytes and queue
//! FIFO behind a fixed number of threads.

use seedpipe_types::Tick;

use crate::spec::HashConfig;

/// Time to process `bytes` at `rate` bytes/s, rounded up to whole µs (at least 1 µs
/// for a non-empty job).
pub fn duration(bytes: u64, rate: u64) -> Tick {
    if bytes == 0 {
        return 0;
    }
    if rate == 0 {
        return Tick::MAX / 4;
    }
    let t = (bytes as u128 * 1_000_000).div_ceil(rate as u128);
    (t as Tick).max(1)
}

#[derive(Clone, Debug)]
pub struct HashPool {
    rate: u64,
    inline_rate: u64,
    /// When each thread becomes free.
    free_at: Vec<Tick>,
    pub jobs: u64,
    pub inline_jobs: u64,
    pub bytes: u64,
    /// Longest time a job waited for a free thread.
    pub max_queue_wait: Tick,
}

impl HashPool {
    pub fn new(cfg: &HashConfig) -> Self {
        Self {
            rate: cfg.pool_rate,
            inline_rate: cfg.inline_rate,
            free_at: vec![0; cfg.pool_threads.max(1) as usize],
            jobs: 0,
            inline_jobs: 0,
            bytes: 0,
            max_queue_wait: 0,
        }
    }

    /// Queue a pool job at `now`; returns its completion time.
    pub fn submit(&mut self, now: Tick, bytes: u64) -> Tick {
        let dur = duration(bytes, self.rate);
        // FIFO across threads: the job takes the thread that frees up first.
        let mut best = 0;
        for (i, &t) in self.free_at.iter().enumerate() {
            if t < self.free_at[best] {
                best = i;
            }
        }
        let start = now.max(self.free_at[best]);
        self.max_queue_wait = self.max_queue_wait.max(start - now);
        let done = start + dur;
        self.free_at[best] = done;
        self.jobs += 1;
        self.bytes += bytes;
        done
    }

    /// The actor hashes a small tail itself; returns its completion time.
    pub fn inline(&mut self, now: Tick, bytes: u64) -> Tick {
        self.inline_jobs += 1;
        self.bytes += bytes;
        now + duration(bytes, self.inline_rate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(threads: u32) -> HashConfig {
        HashConfig {
            pool_rate: 500_000_000,
            pool_threads: threads,
            inline_rate: 250_000_000,
        }
    }

    #[test]
    fn duration_is_proportional() {
        assert_eq!(duration(500_000_000, 500_000_000), 1_000_000);
        assert_eq!(duration(2 * 1024 * 1024, 500_000_000), 4195); // 4194.304 µs rounded up
        assert_eq!(duration(1, 500_000_000), 1);
        assert_eq!(duration(0, 500_000_000), 0);
    }

    #[test]
    fn jobs_queue_behind_threads() {
        let mut p = HashPool::new(&cfg(2));
        let mb = 500_000; // 1 ms at 500 MB/s
        assert_eq!(p.submit(0, mb), 1000);
        assert_eq!(p.submit(0, mb), 1000, "second thread");
        assert_eq!(p.submit(0, mb), 2000, "queues behind the first");
        assert_eq!(p.max_queue_wait, 1000);
        // A later job on an idle pool starts immediately.
        assert_eq!(p.submit(10_000, mb), 11_000);
        assert_eq!(p.jobs, 4);
    }

    #[test]
    fn inline_does_not_use_threads() {
        let mut p = HashPool::new(&cfg(1));
        assert_eq!(p.submit(0, 500_000), 1000);
        assert_eq!(p.inline(0, 250_000), 1000);
        assert_eq!(p.submit(0, 500_000), 2000);
        assert_eq!(p.inline_jobs, 1);
    }
}
