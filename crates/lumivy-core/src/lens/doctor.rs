//! Lens Doctor: what is wrong with the reactivity of an app, on which line,
//! and how to fix it.
//!
//! [`check`] runs a closure and reports the mistakes it sees. Each rule has a
//! stable [`Code`]. Findings are about behavior that was observed, so a
//! mistake on a path that did not run is not reported.
//!
//! ```rust
//! use lumivy_core::{effect, lens::doctor, signal};
//!
//! let count = signal(1);
//! let _e = effect(move || println!("{}", count.get()));
//! let ((), report) = doctor::check(|| count.set(2));
//! assert!(report.is_empty(), "{report}");
//! ```

use super::{push_escaped, Origin};
use std::fmt::{self, Write as _};

/// The rule behind a [`Finding`]. Codes are stable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Code {
    /// `LUM001`: a write during an update made readers run again.
    WriteDuringUpdate,
    /// `LUM002`: an effect writes a signal it has read.
    OwnWrite,
    /// `LUM003`: several writes of one interaction each ran the same readers.
    MissingBatch,
    /// `LUM004`: a list changed, but none of its keys did.
    UnchangedList,
    /// `LUM005`: a resource started loading only when another one was done.
    Waterfall,
    /// `LUM006`: hydration could not use what the server sent.
    HydrationMismatch,
    /// `LUM007`: the page still shows a value that was read only once.
    FrozenRead,
}

impl Code {
    /// The code as text, such as `LUM004`.
    pub fn as_str(self) -> &'static str {
        match self {
            Code::WriteDuringUpdate => "LUM001",
            Code::OwnWrite => "LUM002",
            Code::MissingBatch => "LUM003",
            Code::UnchangedList => "LUM004",
            Code::Waterfall => "LUM005",
            Code::HydrationMismatch => "LUM006",
            Code::FrozenRead => "LUM007",
        }
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How sure a [`Finding`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Severity {
    /// Worth a look, but it can be intended.
    Hint,
    /// Wrong or wasted work.
    Warning,
}

impl Severity {
    fn as_str(self) -> &'static str {
        match self {
            Severity::Hint => "hint",
            Severity::Warning => "warning",
        }
    }
}

/// One mistake and where to fix it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Finding {
    pub(super) code: Code,
    pub(super) severity: Severity,
    pub(super) origin: Origin,
    pub(super) message: String,
    pub(super) detail: String,
    pub(super) fix: &'static str,
    pub(super) related: Vec<(&'static str, Origin)>,
    pub(super) count: usize,
}

impl Finding {
    pub fn code(&self) -> Code {
        self.code
    }

    pub fn severity(&self) -> Severity {
        self.severity
    }

    /// The line to change.
    pub fn origin(&self) -> Origin {
        self.origin
    }

    /// What is wrong, in one line.
    pub fn message(&self) -> &str {
        &self.message
    }

    /// What it leads to.
    pub fn detail(&self) -> &str {
        &self.detail
    }

    /// How to fix it.
    pub fn fix(&self) -> &str {
        self.fix
    }

    /// Other places that take part, each with its role.
    pub fn related(&self) -> impl Iterator<Item = (&str, Origin)> + '_ {
        self.related.iter().map(|&(label, at)| (label, at))
    }

    /// How often it happened. Findings with the same code and origin are one.
    pub fn count(&self) -> usize {
        self.count
    }

    /// One JSON object. `file`, `line`, `column`, `level`, `code` and
    /// `message` are named as in the diagnostics of `lumivy check --json`.
    pub fn to_json(&self) -> String {
        let mut out = String::from("{");
        push_place(&mut out, self.origin);
        let _ = write!(
            out,
            ",\"level\":\"{}\",\"code\":\"{}\"",
            self.severity.as_str(),
            self.code
        );
        for (key, text) in [
            ("message", self.message.as_str()),
            ("detail", &self.detail),
            ("fix", self.fix),
        ] {
            let _ = write!(out, ",\"{key}\":\"");
            push_escaped(&mut out, text);
            out.push('"');
        }
        let _ = write!(out, ",\"count\":{},\"related\":[", self.count);
        for (i, (label, at)) in self.related.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let _ = write!(out, "{{\"label\":\"{label}\",");
            push_place(&mut out, *at);
            out.push('}');
        }
        out.push_str("]}");
        out
    }
}

fn push_place(out: &mut String, at: Origin) {
    out.push_str("\"file\":\"");
    push_escaped(out, at.file());
    let _ = write!(out, "\",\"line\":{},\"column\":{}", at.line(), at.column());
}

impl fmt::Display for Finding {
    /// The first line has the format of `cargo --message-format short`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}: {}[{}]: {}",
            self.origin,
            self.severity.as_str(),
            self.code,
            self.message
        )?;
        if self.count > 1 {
            write!(f, " ({} times)", self.count)?;
        }
        write!(f, "\n  {}", self.detail)?;
        for (label, at) in &self.related {
            write!(f, "\n  {label}: {at}")?;
        }
        write!(f, "\n  fix: {}", self.fix)
    }
}

/// What [`check`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub(super) findings: Vec<Finding>,
}

impl Report {
    /// All findings, in the order they first happened.
    pub fn findings(&self) -> &[Finding] {
        &self.findings
    }

    pub fn is_empty(&self) -> bool {
        self.findings.is_empty()
    }

    /// Findings that are not just a [`Severity::Hint`].
    pub fn warnings(&self) -> impl Iterator<Item = &Finding> + '_ {
        self.findings
            .iter()
            .filter(|f| f.severity == Severity::Warning)
    }

    /// `{"lens":1,"findings":[..]}`, see [`Finding::to_json`].
    pub fn to_json(&self) -> String {
        let all: Vec<String> = self.findings.iter().map(Finding::to_json).collect();
        format!("{{\"lens\":1,\"findings\":[{}]}}", all.join(","))
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for finding in &self.findings {
            writeln!(f, "{finding}")?;
        }
        Ok(())
    }
}

/// Run `f` and report the reactivity mistakes that happen meanwhile on this
/// thread. Calls can be nested.
///
/// # Panics
///
/// If effects keep triggering each other without end. The message is the
/// finding, where the app itself would hang.
pub fn check<R>(f: impl FnOnce() -> R) -> (R, Report) {
    let session = Session::start();
    let out = f();
    (out, session.finish())
}

/// Collects findings until it is finished or dropped.
#[doc(hidden)]
pub struct Session(u32);

impl Session {
    #[allow(clippy::new_without_default)]
    pub fn start() -> Self {
        Self(super::watch::open())
    }

    /// Findings so far.
    pub fn report(&self) -> Report {
        super::watch::report_of(self.0)
    }

    pub fn finish(self) -> Report {
        self.report()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        super::watch::close(self.0);
    }
}

/// Watch this thread from now on and pass every new finding to `sink`. For
/// the browser overlay.
#[doc(hidden)]
pub fn __watch(sink: fn(&Finding)) {
    if super::watch::set_sink(sink) {
        std::mem::forget(Session::start());
    }
}
