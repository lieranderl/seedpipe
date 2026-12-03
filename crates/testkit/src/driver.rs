//! What the simulator drives: the real scheduler, or a test double.

use seedpipe_sched::{Command, Event, SchedStats, Scheduler, Violation};
use seedpipe_types::{SlabBudget, Tick};

/// The scheduler's public surface as the simulator uses it.
pub trait Driver {
    fn on(&mut self, ev: Event, now: Tick, budget: &mut dyn SlabBudget, out: &mut Vec<Command>);
    fn next_wakeup(&self) -> Option<Tick>;
    fn check_invariants(&self, budget: &dyn SlabBudget) -> Result<(), Violation>;
    fn stats(&self) -> SchedStats {
        SchedStats::default()
    }
}

impl Driver for Scheduler {
    fn on(&mut self, ev: Event, now: Tick, budget: &mut dyn SlabBudget, out: &mut Vec<Command>) {
        Scheduler::on(self, ev, now, budget, out);
    }
    fn next_wakeup(&self) -> Option<Tick> {
        Scheduler::next_wakeup(self)
    }
    fn check_invariants(&self, budget: &dyn SlabBudget) -> Result<(), Violation> {
        Scheduler::check_invariants(self, budget)
    }
    fn stats(&self) -> SchedStats {
        Scheduler::stats(self).clone()
    }
}

/// A driver made of a closure, for unit tests of the simulator itself. It has no
/// timers and no invariants of its own.
pub struct FnDriver<F>(pub F);

impl<F> Driver for FnDriver<F>
where
    F: FnMut(&Event, Tick, &mut dyn SlabBudget, &mut Vec<Command>),
{
    fn on(&mut self, ev: Event, now: Tick, budget: &mut dyn SlabBudget, out: &mut Vec<Command>) {
        (self.0)(&ev, now, budget, out);
    }
    fn next_wakeup(&self) -> Option<Tick> {
        None
    }
    fn check_invariants(&self, _budget: &dyn SlabBudget) -> Result<(), Violation> {
        Ok(())
    }
}
