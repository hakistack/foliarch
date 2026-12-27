//! Ends the work on a document that takes too long or that nobody wants any more.

use std::cell::Cell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use foliarch_core::{Error, Limits, Result};

/// Ends the layout of a document from another thread. Clones belong together.
#[derive(Clone, Debug, Default)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    /// One that lets the work go on.
    pub fn new() -> Self {
        Self::default()
    }

    /// Ends the work soon, which then fails with [`Error::Cancelled`].
    pub fn stop(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    /// Whether the work has to end.
    pub fn is_stopped(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Looks at the clock while a document gets its layout. The usual one never ends anything.
#[derive(Default)]
pub(crate) struct Watch {
    start: Option<Instant>,
    most: Option<Duration>,
    stop: Stop,
    is_over: Cell<bool>,
}

impl Watch {
    pub fn new(limits: &Limits, stop: &Stop) -> Self {
        Self {
            start: Some(Instant::now()),
            most: limits.max_duration,
            stop: stop.clone(),
            is_over: Cell::new(false),
        }
    }

    /// Whether the work has to end. Steps that cannot fail do nothing more then, and the next
    /// [`check`](Self::check) ends it.
    pub fn is_over(&self) -> bool {
        let time = || Some((self.start?.elapsed(), self.most?));
        let is_late = || time().is_some_and(|(own, most)| own > most);
        let is_over = self.is_over.get() || self.stop.is_stopped() || is_late();
        self.is_over.set(is_over);
        is_over
    }

    pub fn check(&self) -> Result<()> {
        if !self.is_over() {
            return Ok(());
        }
        Err(match self.most {
            Some(most) if !self.stop.is_stopped() => Error::LimitExceeded {
                limit: "max_duration (milliseconds)",
                max: most.as_millis() as u64,
            },
            _ => Error::Cancelled,
        })
    }
}
