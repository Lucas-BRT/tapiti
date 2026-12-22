//! Cancellation token for long-running generation passes.
//!
//! The caller keeps a clone of the token and calls [`Cancel::cancel`] from any thread;
//! the generator checks it in long loops and between phases and stops with `None`.
//! Checking it never changes what a generation that is not cancelled draws.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}
