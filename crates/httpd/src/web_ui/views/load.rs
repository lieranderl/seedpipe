//! The library page's load line: the CPU and memory Seedpipe's own process
//! uses, and the memory still available to it. It is measured only while someone
//! watches the page; `/metrics` has the same figures for charts and history.

use std::time::{Duration, Instant};

use super::bytes;
use crate::HostSampler;

/// The line without figures, for live updates to fill.
pub(super) const EMPTY: &str = r#"<span id="load"></span>"#;

/// The line is measured every this many of the page's samples (seconds).
const EVERY: u32 = 3;

/// Measures the line for all viewers at once.
pub(super) struct Meter {
    read: Option<HostSampler>,
    /// The CPU cores this process may use, read when a viewer comes. Its
    /// affinity mask counts, and a container's CPU quota in whole cores: 0.5
    /// counts as 1, and 1.5 as 1.
    cores: usize,
    /// The CPU seconds used by the last reading, and when it was taken.
    last: Option<(Instant, f64)>,
}

impl Meter {
    pub fn new(read: Option<HostSampler>) -> Self {
        Self {
            read,
            cores: 1,
            last: None,
        }
    }

    /// Nobody watches: the next viewer's figures start afresh, not with the
    /// average since the last one left.
    pub fn rest(&mut self) {
        self.last = None;
    }

    /// The line at the page's sample number `tick` since a viewer came, or
    /// `None` between readings. CPU use needs two readings, so the first one
    /// clears the last viewer's line and the second follows at once.
    pub fn line(&mut self, tick: u32) -> Option<String> {
        if tick != 1 && !tick.is_multiple_of(EVERY) {
            return None;
        }
        let sample = self.read.as_ref()?();
        let now = Instant::now();
        let last = match sample.cpu_seconds {
            Some(cpu) => self.last.replace((now, cpu)),
            None => None,
        };
        if tick == 0 {
            self.cores = std::thread::available_parallelism().map_or(1, usize::from);
            return Some(EMPTY.to_owned());
        }
        let cpu = sample
            .cpu_seconds
            .zip(last)
            .map(|(cpu, (at, before))| percent(cpu - before, now - at, self.cores));
        Some(render(
            cpu,
            sample.resident_memory_bytes,
            sample.memory_available_bytes,
        ))
    }
}

/// `cpu` seconds used over `elapsed` as a share of `cores`, in whole percent:
/// 100 is all of them busy, so it cannot pass that.
fn percent(cpu: f64, elapsed: Duration, cores: usize) -> u8 {
    let whole = elapsed.as_secs_f64() * cores as f64;
    // The cast saturates, and takes NaN (no time passed) as 0.
    ((cpu / whole * 100.0).round() as u8).min(100)
}

/// "Seedpipe: CPU 12% · RAM 180.0 MiB · 1.2 GiB free", without the figures
/// this platform does not report.
fn render(cpu: Option<u8>, used: Option<u64>, free: Option<u64>) -> String {
    let figures: Vec<String> = [
        cpu.map(|percent| format!("CPU {percent}%")),
        used.map(|used| format!("RAM {}", bytes(used))),
        free.map(|free| format!("{} free", bytes(free))),
    ]
    .into_iter()
    .flatten()
    .collect();
    if figures.is_empty() {
        return EMPTY.to_owned();
    }
    format!(
        r#"<span id="load"><span translate="no">Seedpipe:</span> {}</span>"#,
        figures.join(" · ")
    )
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    };

    use super::*;
    use crate::HostSample;

    #[test]
    fn cpu_use_is_a_share_of_all_cores() {
        let second = Duration::from_secs(1);
        assert_eq!(percent(0.5, second, 1), 50);
        assert_eq!(percent(0.5, second, 4), 13);
        assert_eq!(percent(3.0, 3 * second, 2), 50);
        assert_eq!(percent(0.001, second, 4), 0);
        // Clock ticks round up to more than the time that passed.
        assert_eq!(percent(1.01, second, 1), 100);
        assert_eq!(percent(0.0, Duration::ZERO, 4), 0);
        assert_eq!(percent(0.1, Duration::ZERO, 4), 100);
        // A clock that went back.
        assert_eq!(percent(-1.0, second, 4), 0);
    }

    #[test]
    fn a_line_has_only_the_known_figures() {
        assert_eq!(
            render(Some(12), Some(180 << 20), Some(3 << 29)),
            format!(
                r#"<span id="load"><span translate="no">Seedpipe:</span> CPU 12% · RAM {} · {} free</span>"#,
                bytes(180 << 20),
                bytes(3 << 29)
            )
        );
        let no_free = render(Some(0), Some(1 << 20), None);
        assert!(no_free.ends_with(&format!("CPU 0% · RAM {}</span>", bytes(1 << 20))));
        assert_eq!(render(None, None, None), EMPTY);
    }

    /// A reading at once, one a second later, then one every [`EVERY`]
    /// seconds; a viewer who comes later starts over without the old figures.
    #[test]
    fn it_reads_only_every_few_seconds() {
        let reads = Arc::new(AtomicU32::new(0));
        let mut meter = Meter::new(Some({
            let reads = reads.clone();
            Arc::new(move || HostSample {
                cpu_seconds: Some(f64::from(reads.fetch_add(1, Ordering::Relaxed))),
                resident_memory_bytes: Some(180 << 20),
                ..HostSample::default()
            })
        }));
        for _ in 0..2 {
            reads.store(0, Ordering::Relaxed);
            assert_eq!(meter.line(0).as_deref(), Some(EMPTY));
            let due: Vec<u32> = (1..10)
                .filter(|&tick| {
                    meter.line(tick).is_some_and(|line| {
                        assert!(line.contains("CPU ") && line.contains(" · RAM "), "{line}");
                        true
                    })
                })
                .collect();
            assert_eq!(due, [1, 3, 6, 9]);
            assert_eq!(reads.load(Ordering::Relaxed), 5);
            meter.rest();
        }
        assert_eq!(Meter::new(None).line(0), None);
    }
}
