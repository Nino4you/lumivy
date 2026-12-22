use crate::Params;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

/// Decision of a guard for one hop of a navigation attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum GuardDecision {
    Allow,
    Block,
    Redirect(String),
}

/// Snapshot handed to guards for one hop of an attempt. `from` is the
/// committed path of the original attempt on every hop, and empty when the
/// start path is checked; `to` is this hop's target (may carry a query string
/// and a hash).
#[derive(Clone, Debug)]
pub struct NavRequest<'a> {
    pub from: &'a str,
    pub to: &'a str,
    pub pattern: Option<String>,
    pub params: Params,
    pub query: Params,
}

/// Outcome of one guarded navigation attempt.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum NavOutcome {
    /// Final committed path (post-redirect).
    Allowed(String),
    /// A guard blocked the attempt; nothing was committed.
    Blocked,
    /// Redirect cycle or hop cap; nothing was committed.
    RedirectLoop,
}

pub(crate) type GuardFn = Rc<dyn Fn(&NavRequest<'_>) -> GuardDecision + 'static>;

#[derive(Default)]
pub(crate) struct Guards {
    pub(crate) global: Vec<GuardFn>,
    pub(crate) by_pattern: BTreeMap<String, Vec<GuardFn>>,
}

/// Result of the guard run for the start path.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Start {
    #[default]
    Pending,
    Checked,
    Redirected,
    Blocked,
}

#[derive(Default)]
pub(crate) struct NavState {
    pub(crate) navigating: Cell<bool>,
    pub(crate) start: Cell<Start>,
}

/// Max redirects per attempt before declaring a loop.
pub(crate) const MAX_REDIRECTS: usize = 8;

/// Clears the re-entrancy flag on drop, including panic unwind.
pub(crate) struct NavReset<'a>(pub(crate) &'a Cell<bool>);

impl Drop for NavReset<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}
