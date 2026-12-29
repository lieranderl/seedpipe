use std::time::{Duration, Instant};

/// An outage is over once it worked again and has not failed for this long. A
/// nearly full disk lets a write through now and then, and that is no end.
const CALM: Duration = Duration::from_secs(10 * 60);
/// How often a failure that goes on is told again: a log may start over.
const AGAIN: Duration = Duration::from_secs(6 * 60 * 60);

/// Which lines of the log a failure is worth that comes back again and again: one
/// when it begins, one every few hours, and one when it is over.
#[derive(Debug, Default)]
pub struct Outage(Option<Failing>);

#[derive(Debug)]
struct Failing {
    since: Instant,
    last: Instant,
    told: Instant,
    /// It worked since `last`.
    worked: bool,
}

impl Outage {
    /// It failed at `now`. `Some` when that is to be told: `Some(None)` the first
    /// time, later with how long it has been failing.
    pub fn failed(&mut self, now: Instant) -> Option<Option<Duration>> {
        // One that ended without anybody asking: this is the next.
        self.over(now);
        let Some(failing) = &mut self.0 else {
            self.0 = Some(Failing {
                since: now,
                last: now,
                told: now,
                worked: false,
            });
            return Some(None);
        };
        failing.last = now;
        failing.worked = false;
        if now.saturating_duration_since(failing.told) < AGAIN {
            return None;
        }
        failing.told = now;
        Some(Some(now.saturating_duration_since(failing.since)))
    }

    /// It worked at `now`; the same answer as [`Self::over`].
    pub fn worked(&mut self, now: Instant) -> Option<Duration> {
        if let Some(failing) = &mut self.0 {
            failing.worked = true;
        }
        self.over(now)
    }

    /// For how long it had been failing, when that is over by `now`. For who
    /// does not try often enough to learn it from [`Self::worked`].
    pub fn over(&mut self, now: Instant) -> Option<Duration> {
        let failing = self.0.take_if(|failing| {
            failing.worked && now.saturating_duration_since(failing.last) >= CALM
        })?;
        Some(failing.last.saturating_duration_since(failing.since))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A disk that is full for a day, with a small write getting through now
    /// and then, is told as it fills, a few times, and once it has room.
    #[test]
    fn a_failure_that_goes_on_is_told_a_few_times() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut outage = Outage::default();
        assert_eq!(outage.worked(at(0)), None);
        let mut told = Vec::new();
        for s in (300..=24 * 3600).step_by(300) {
            told.extend(outage.failed(at(s)).map(|d| d.map(|d| d.as_secs())));
            assert_eq!(outage.worked(at(s + 10)), None);
        }
        assert_eq!(told, [None, Some(21600), Some(43200), Some(64800)]);

        let last = 24 * 3600;
        assert_eq!(outage.worked(at(last + 599)), None);
        let over = outage.worked(at(last + 600));
        assert_eq!(over, Some(Duration::from_secs(last - 300)));
        assert_eq!(outage.worked(at(last + 601)), None);
        // The next one is new.
        assert_eq!(outage.failed(at(last + 602)), Some(None));
    }

    /// The write that is tried again works, and then there is none for hours:
    /// that is an end too, and the next failure is told.
    #[test]
    fn one_success_is_enough_for_an_end() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut outage = Outage::default();
        assert_eq!(outage.failed(at(0)), Some(None));
        assert_eq!(outage.over(at(3600)), None, "nothing worked yet");
        assert_eq!(outage.failed(at(3600)), None);
        assert_eq!(outage.worked(at(3630)), None);
        assert_eq!(outage.over(at(4199)), None);
        assert_eq!(outage.over(at(4200)), Some(Duration::from_secs(3600)));
        assert_eq!(outage.over(at(4300)), None);

        // The same with nobody asking in between.
        assert_eq!(outage.failed(at(5000)), Some(None));
        assert_eq!(outage.worked(at(5030)), None);
        assert_eq!(outage.failed(at(9000)), Some(None));
    }
}
