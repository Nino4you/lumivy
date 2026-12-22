use super::findings::Findings;
use super::report::{Check, Report};
use std::path::Path;
use std::process::Command;

const TARGET: &str = "wasm32-unknown-unknown";

fn tool(program: &'static str, hint: &str) -> Check {
    let (ok, output) = match Command::new(program).arg("--version").output() {
        Ok(o) if o.status.success() => (true, String::from_utf8_lossy(&o.stdout).trim().to_owned()),
        _ => (false, hint.to_owned()),
    };
    Check {
        name: program,
        ok,
        output,
        findings: Vec::new(),
    }
}

// Cargo generates one [[package]] table per locked version. If there are
// multiple bindgen versions, leave selection to the bundler.
fn bindgen() -> Check {
    let lock = std::fs::read_to_string("Cargo.lock").unwrap_or_default();
    let mut versions = lock.split("[[package]]").filter_map(|record| {
        let mut lines = record.trim_start().lines();
        if lines.next()? != "name = \"wasm-bindgen\"" {
            return None;
        }
        let version = lines
            .next()?
            .strip_prefix("version = \"")?
            .strip_suffix('"')?;
        version
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.')
            .then_some(version)
    });
    let mut cli = tool(
        "wasm-bindgen",
        "Install wasm-bindgen-cli matching Cargo.lock",
    );
    if let (Some(version), None) = (versions.next(), versions.next()) {
        if cli.output.split_whitespace().nth(1) != Some(version) {
            cli.ok = false;
            cli.output = format!("{}. Cargo.lock requires {version}. Run `cargo install wasm-bindgen-cli --version {version}`", cli.output);
        }
    }
    cli
}

pub fn doctor(wasm: bool, json: bool) -> Report {
    let mut checks = vec![
        tool("cargo", "Install Rust with Cargo"),
        tool("rustc", "Install Rust"),
    ];
    if wasm {
        // rustc prints a path even for targets whose standard library is absent.
        let installed = Command::new("rustc")
            .args(["--print", "target-libdir", "--target", TARGET])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .and_then(|o| std::fs::read_dir(String::from_utf8_lossy(&o.stdout).trim()).ok())
            .is_some_and(|mut dir| {
                dir.any(|entry| {
                    entry.is_ok_and(|f| f.file_name().to_string_lossy().starts_with("libstd-"))
                })
            });
        checks.push(Check {
            name: TARGET,
            ok: installed,
            output: if installed {
                "installed".into()
            } else {
                format!("rustup target add {TARGET}")
            },
            findings: Vec::new(),
        });
        checks.push(bindgen());
    }
    if !json {
        for check in &checks {
            check.print();
        }
    }
    Report::checks(&checks)
}

pub fn run(manifest: &Path, wasm: bool, doctor: bool, json: bool) -> Result<Report, String> {
    let mut checks = Vec::new();
    let mut totals = None;
    let findings = doctor.then(Findings::new);
    for (name, args) in [
        ("native", &["test"][..]),
        ("wasm", &["check", "--lib", "--target", TARGET][..]),
    ] {
        if name == "wasm" && !wasm {
            break;
        }
        let mut cmd = Command::new("cargo");
        cmd.args(args).arg("--manifest-path").arg(manifest);
        if let Some(findings) = findings.as_ref().filter(|_| name == "native") {
            findings.collect_from(&mut cmd);
        }
        let err = |e| format!("cannot run cargo {name}: {e}");
        let (ok, output) = if json {
            let result = cmd
                .args(["--color", "never", "--message-format", "short", "--quiet"])
                .output()
                .map_err(err)?;
            let mut output = String::from_utf8_lossy(&result.stderr).into_owned();
            let stdout = String::from_utf8_lossy(&result.stdout);
            if name == "native" {
                totals = test_totals(&stdout);
            }
            if !result.status.success() {
                output.push_str(&stdout);
            }
            (result.status.success(), output.trim().to_owned())
        } else {
            (cmd.status().map_err(err)?.success(), String::new())
        };
        checks.push(Check {
            name,
            ok,
            output,
            findings: Vec::new(),
        });
        // Also after a failed test: a finding may be the reason.
        if let Some(findings) = findings.as_ref().filter(|_| name == "native") {
            let check = findings.check();
            if !json {
                check.print();
            }
            checks.push(check);
        }
        if !ok {
            break;
        }
    }
    let mut report = Report::checks(&checks).field("manifest", &manifest.to_string_lossy());
    if let Some([passed, failed, ignored]) = totals {
        report = report.tests(passed, failed, ignored);
    }
    Ok(report)
}

// Only report totals if libtest printed a recognizable summary. A custom
// test runner's exit status remains authoritative.
fn test_totals(output: &str) -> Option<[usize; 3]> {
    let mut totals = [0usize; 3];
    let mut seen = false;
    for line in output.lines().filter(|l| l.starts_with("test result: ")) {
        let mut counts = line.split_once(". ")?.1.split("; ");
        for (total, suffix) in totals.iter_mut().zip([" passed", " failed", " ignored"]) {
            let count = counts.next()?.strip_suffix(suffix)?.parse().ok()?;
            *total = total.checked_add(count)?;
        }
        seen = true;
    }
    seen.then_some(totals)
}
