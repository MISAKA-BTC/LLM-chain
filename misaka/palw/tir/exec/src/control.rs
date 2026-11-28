//! Per-job cooperative cancellation and monotonic deadlines, independent of model or backend.
use crate::{NodeValue, StepSink};
use misaka_palw_tir::{TirError, TirErrorKind, TirResult};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Instant;

#[derive(Clone, Default)]
pub struct ExecutionControl {
    cancelled: Arc<AtomicBool>,
    deadline: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interrupted {
    Cancelled,
    Deadline,
}

impl ExecutionControl {
    pub fn new(deadline: Option<Instant>) -> Self {
        Self { cancelled: Arc::default(), deadline }
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.deadline
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub fn interruption(&self) -> Option<Interrupted> {
        if self.cancelled.load(Ordering::Acquire) {
            Some(Interrupted::Cancelled)
        } else if self.deadline.is_some_and(|t| Instant::now() >= t) {
            Some(Interrupted::Deadline)
        } else {
            None
        }
    }

    pub fn check(&self) -> Result<(), &'static str> {
        match self.interruption() {
            Some(Interrupted::Cancelled) => Err("decoder execution cancelled"),
            Some(Interrupted::Deadline) => Err("decoder execution deadline exceeded"),
            None => Ok(()),
        }
    }

    pub fn observe<'a>(&'a self, inner: &'a mut dyn StepSink) -> impl StepSink + 'a {
        ControlledSink { control: self, inner }
    }
}

struct ControlledSink<'a> {
    control: &'a ExecutionControl,
    inner: &'a mut dyn StepSink,
}
impl StepSink for ControlledSink<'_> {
    fn every_node(&self) -> bool {
        self.inner.every_node()
    }
    fn check_execution(&self) -> TirResult<()> {
        self.control.check().map_err(|e| TirError::new(TirErrorKind::Operand, e))?;
        self.inner.check_execution()
    }
    fn node(&mut self, v: &NodeValue<'_>) {
        self.inner.node(v)
    }
    fn try_node(&mut self, v: &NodeValue<'_>) -> TirResult<()> {
        self.check_execution()?;
        self.inner.try_node(v)
    }
    fn finish_position(&mut self) -> TirResult<()> {
        self.check_execution()?;
        self.inner.finish_position()
    }
}
