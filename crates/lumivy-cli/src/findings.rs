//! `lumivy check --doctor`: runs the app's tests with Lens Doctor watching
//! every view mounted by `testing::mount`, and reads back what it found.

use super::devconfig::Json;
use super::report::{quote, Check};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::Command;

/// The file the tests append to, removed at the end.
pub struct Findings(PathBuf);

impl Drop for Findings {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl Findings {
    pub fn new() -> Self {
        let name = format!("lumivy-doctor-{}.jsonl", std::process::id());
        let file = std::env::temp_dir().join(name);
        let _ = std::fs::remove_file(&file);
        Self(file)
    }

    pub fn collect_from(&self, cmd: &mut Command) {
        cmd.args(["--features", "lumivy/lens"])
            .env("LUMIVY_DOCTOR_OUT", &self.0);
    }

    pub fn check(&self) -> Check {
        summarize(&std::fs::read_to_string(&self.0).unwrap_or_default())
    }
}

struct Finding<'a> {
    fields: &'a Json,
    count: f64,
}

impl Finding<'_> {
    fn text(&self, key: &str) -> &str {
        text(self.fields, key)
    }

    fn place(&self) -> String {
        place(self.fields)
    }

    fn json(&self) -> String {
        let place = |j: &Json| {
            format!(
                r#""file":{},"line":{},"column":{}"#,
                quote(text(j, "file")),
                number(j, "line"),
                number(j, "column")
            )
        };
        let mut out = format!("{{{}", place(self.fields));
        for key in ["level", "code", "message", "detail", "fix"] {
            let _ = write!(out, ",\"{key}\":{}", quote(self.text(key)));
        }
        let related: Vec<String> = related(self.fields)
            .map(|r| format!("{{\"label\":{},{}}}", quote(text(r, "label")), place(r)))
            .collect();
        let _ = write!(
            out,
            ",\"count\":{},\"related\":[{}]}}",
            self.count,
            related.join(",")
        );
        out
    }
}

fn text<'a>(json: &'a Json, key: &str) -> &'a str {
    match json.get(key) {
        Some(Json::Str(s)) => s,
        _ => "",
    }
}

fn number(json: &Json, key: &str) -> f64 {
    match json.get(key) {
        Some(Json::Num(n)) => *n,
        _ => 0.0,
    }
}

fn place(json: &Json) -> String {
    let (line, column) = (number(json, "line"), number(json, "column"));
    format!("{}:{line}:{column}", text(json, "file"))
}

fn related(json: &Json) -> impl Iterator<Item = &Json> {
    match json.get("related") {
        Some(Json::Arr(all)) => all.as_slice(),
        _ => &[],
    }
    .iter()
}

/// One line per mounted view, each a report of `lens::doctor`. The same
/// mistake in several tests is one finding.
fn summarize(lines: &str) -> Check {
    let reports: Vec<Json> = lines.lines().filter_map(Json::parse).collect();
    let mut found: Vec<Finding> = Vec::new();
    for report in &reports {
        let Some(Json::Arr(all)) = report.get("findings") else {
            continue;
        };
        for fields in all {
            let count = number(fields, "count");
            let same = |f: &&mut Finding| {
                f.fields.get("code") == fields.get("code") && f.place() == place(fields)
            };
            match found.iter_mut().find(same) {
                Some(known) => known.count += count,
                None => found.push(Finding { fields, count }),
            }
        }
    }
    found.sort_by(|a, b| {
        let key = |f: &Finding| {
            (
                text(f.fields, "file").to_owned(),
                number(f.fields, "line") as u64,
            )
        };
        key(a).cmp(&key(b))
    });
    let mut output = if reports.is_empty() {
        "nothing checked: no test mounts a view with `testing::mount`, or this `lumivy` has no \
         Lens Doctor yet"
            .to_owned()
    } else {
        format!(
            "{} finding{} in {} mounted view{}",
            found.len(),
            if found.len() == 1 { "" } else { "s" },
            reports.len(),
            if reports.len() == 1 { "" } else { "s" }
        )
    };
    for f in &found {
        let (level, code, message) = (f.text("level"), f.text("code"), f.text("message"));
        let _ = write!(output, "\n{}: {level}[{code}]: {message}", f.place());
        let _ = write!(output, "\n  {}", f.text("detail"));
        for r in related(f.fields) {
            let _ = write!(output, "\n  {}: {}", text(r, "label"), place(r));
        }
        let _ = write!(output, "\n  fix: {}", f.text("fix"));
    }
    Check {
        name: "doctor",
        ok: !found.iter().any(|f| f.text("level") == "warning"),
        output,
        findings: found.iter().map(Finding::json).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(line: u32, level: &str) -> String {
        format!(
            r#"{{"file":"src/app.rs","line":{line},"column":5,"level":"{level}","code":"LUM004","message":"m","detail":"d \"q\"","fix":"f","count":1,"related":[{{"label":"last write at","file":"src/app.rs","line":9,"column":1}}]}}"#
        )
    }

    #[test]
    fn the_same_mistake_in_two_tests_is_one_finding() {
        let one = format!(r#"{{"lens":1,"findings":[{}]}}"#, finding(7, "warning"));
        let two = format!(
            r#"{{"lens":1,"findings":[{},{}]}}"#,
            finding(7, "warning"),
            finding(3, "hint")
        );
        let check = summarize(&format!("{one}\n{two}\n"));
        assert!(!check.ok);
        assert!(
            check
                .output
                .starts_with("2 findings in 2 mounted views\nsrc/app.rs:3:5: hint[LUM004]: m\n"),
            "{}",
            check.output
        );
        assert_eq!(
            check.findings,
            [
                finding(3, "hint"),
                finding(7, "warning").replace("\"count\":1", "\"count\":2")
            ]
        );
    }

    #[test]
    fn hints_pass_and_an_empty_run_says_so() {
        let hint = format!(r#"{{"lens":1,"findings":[{}]}}"#, finding(3, "hint"));
        assert!(summarize(&hint).ok);
        let clean = summarize("{\"lens\":1,\"findings\":[]}\n");
        assert!(clean.ok);
        assert_eq!(clean.output, "0 findings in 1 mounted view");
        assert!(summarize("").output.starts_with("nothing checked"));
    }
}
