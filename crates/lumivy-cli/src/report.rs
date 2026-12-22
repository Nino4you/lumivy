//! Stable stdout for callers that request `--json`. Child process output
//! belongs in a check result or on stderr, never alongside the JSON object.

use std::fmt::Write as _;

pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\0'..='\x1f' => write!(out, "\\u{:04x}", c as u32).unwrap(),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

pub struct Report {
    pub ok: bool,
    fields: String,
}

impl Report {
    pub fn success() -> Self {
        Self {
            ok: true,
            fields: String::new(),
        }
    }

    pub fn field(mut self, key: &'static str, value: &str) -> Self {
        write!(self.fields, ",\"{key}\":{}", quote(value)).unwrap();
        self
    }

    pub fn bytes(mut self, key: &'static str, value: u64) -> Self {
        write!(self.fields, ",\"{key}\":{value}").unwrap();
        self
    }

    /// Adds `value`, which must already be JSON.
    pub fn raw(mut self, key: &'static str, value: &str) -> Self {
        write!(self.fields, ",\"{key}\":{value}").unwrap();
        self
    }

    pub fn strings(mut self, key: &'static str, names: &[&str]) -> Self {
        let values = names
            .iter()
            .map(|name| quote(name))
            .collect::<Vec<_>>()
            .join(",");
        write!(self.fields, ",\"{key}\":[{values}]").unwrap();
        self
    }

    pub fn tests(mut self, passed: usize, failed: usize, ignored: usize) -> Self {
        write!(
            self.fields,
            r#","tests":{{"passed":{passed},"failed":{failed},"ignored":{ignored}}}"#
        )
        .unwrap();
        self
    }

    pub fn checks(checks: &[Check]) -> Self {
        let mut fields = String::from(",\"checks\":[");
        for (i, check) in checks.iter().enumerate() {
            if i > 0 {
                fields.push(',');
            }
            write!(
                fields,
                r#"{{"name":{},"ok":{},"output":{},"diagnostics":[{}]}}"#,
                quote(check.name),
                check.ok,
                quote(&check.output),
                if check.findings.is_empty() {
                    diagnostics(&check.output)
                } else {
                    check.findings.join(",")
                }
            )
            .unwrap();
        }
        fields.push(']');
        Self {
            ok: checks.iter().all(|c| c.ok),
            fields,
        }
    }

    pub fn emit(&self, command: &str) {
        println!(
            r#"{{"schema":1,"version":"{}","command":{},"ok":{}{}}}"#,
            super::VERSION,
            quote(command),
            self.ok,
            self.fields
        );
    }
}

pub struct Check {
    pub name: &'static str,
    pub ok: bool,
    pub output: String,
    /// Lens Doctor findings, each a diagnostic in JSON.
    pub findings: Vec<String>,
}

impl Check {
    pub fn print(&self) {
        println!(
            "[{}] {} {}",
            if self.ok { "ok" } else { "failed" },
            self.name,
            self.output
        );
    }
}

// Short Cargo diagnostics and standard libtest panic locations are useful
// to editors. Keep the original text for custom runners and multiline errors.
fn diagnostics(output: &str) -> String {
    let mut lines = output.lines().peekable();
    let mut items = Vec::new();
    while let Some(line) = lines.next() {
        let diagnostic = compiler_error(line)
            .or_else(|| test_error(line, lines.peek().copied().unwrap_or_default()));
        if let Some(item) = diagnostic {
            items.push(item);
        }
    }
    items.join(",")
}

fn location(s: &str) -> Option<String> {
    let mut parts = s.rsplitn(3, ':');
    let column: usize = parts.next()?.parse().ok()?;
    let row: usize = parts.next()?.parse().ok()?;
    let file = parts.next()?;
    Some(format!(
        r#""file":{},"line":{row},"column":{column}"#,
        quote(file)
    ))
}

fn test_error(line: &str, message: &str) -> Option<String> {
    let (thread, position) = line.strip_prefix("thread '")?.split_once(" panicked at ")?;
    // Rust may include a numeric thread id after the quoted test name.
    let (name, _) = thread.rsplit_once('\'')?;
    let position = location(position.strip_suffix(':')?)?;
    Some(format!(
        r#"{{{position},"level":"error","code":null,"test":{},"message":{}}}"#,
        quote(name),
        quote(message)
    ))
}

fn compiler_error(line: &str) -> Option<String> {
    let (position, rest) = line.split_once(": ")?;
    let (level, message) = rest.split_once(": ")?;
    let kind = level.split('[').next()?;
    if !matches!(kind, "error" | "warning") {
        return None;
    }
    let position = location(position)?;
    let code = level
        .strip_prefix(kind)?
        .strip_prefix('[')
        .and_then(|v| v.strip_suffix(']'));
    Some(format!(
        r#"{{{position},"level":{},"code":{},"message":{}}}"#,
        quote(kind),
        code.map_or_else(|| "null".into(), quote),
        quote(message)
    ))
}
