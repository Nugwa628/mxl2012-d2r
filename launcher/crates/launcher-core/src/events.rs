use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::error::{Error, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Stage(String),
    Progress { done: u64, total: u64, label: String },
    Log(String),
    Warning(String),
}

pub trait Sink: Send + Sync {
    fn emit(&self, event: Event);
}

pub struct NullSink;

impl Sink for NullSink {
    fn emit(&self, _event: Event) {}
}

pub struct FnSink<F>(pub F);

impl<F: Fn(Event) + Send + Sync> Sink for FnSink<F> {
    fn emit(&self, event: Event) {
        (self.0)(event)
    }
}

/// Shared cancellation flag; clones observe the same state.
#[derive(Debug, Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    pub fn check(&self) -> Result<()> {
        if self.is_cancelled() {
            Err(Error::Cancelled)
        } else {
            Ok(())
        }
    }
}
