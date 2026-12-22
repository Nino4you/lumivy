//! Zero-dependency CLI (`lumivy`) for scaffolding, building, and serving Lumivy apps.

mod args;
mod bundle;
mod check;
mod demangle;
mod dev;
mod devconfig;
mod devserver;
mod findings;
mod guide;
mod gzip;
mod hot;
mod release;
mod report;
mod scaffold;
mod size;
mod split;
mod wasm;

use args::{help, parse_args, Cmd};
use bundle::{build_once, resolve_manifest};
use dev::cmd_dev;
use report::Report;
use scaffold::cmd_new;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

fn run(args: &[String], json: bool) -> Result<Report, String> {
    let report = Report::success();
    match parse_args(args)? {
        Cmd::Help => {
            let text = help();
            if !json {
                println!("{text}");
            }
            Ok(report.field("help", &text))
        }
        Cmd::Version => {
            if !json {
                println!("lumivy {VERSION}");
            }
            Ok(report)
        }
        Cmd::Guide(query) => guide::run(query, json),
        Cmd::Doctor { wasm } => Ok(check::doctor(wasm, json)),
        Cmd::Check {
            build,
            wasm,
            doctor,
        } => check::run(&resolve_manifest(&build)?, wasm, doctor, json),
        Cmd::Templates => {
            let names = scaffold::names();
            if !json {
                println!("{}", names.join("\n"));
            }
            Ok(report.strings("templates", &names))
        }
        Cmd::New {
            dir,
            lumivy_path,
            template,
        } => {
            let lumivy_path = lumivy_path.or_else(|| {
                env::var_os("LUMIVY_PATH")
                    .filter(|p| !p.is_empty())
                    .map(PathBuf::from)
            });
            cmd_new(&dir, lumivy_path.as_deref(), &template)?;
            if !json {
                println!("Created Lumivy app in {}\nRun 'cargo test' in that directory. See AGENTS.md for the app layout.", dir.display());
            }
            Ok(report
                .field("template", &template)
                .field("directory", &dir.to_string_lossy())
                .field("manifest", &dir.join("Cargo.toml").to_string_lossy()))
        }
        Cmd::Build(opts) => {
            let manifest = resolve_manifest(&opts)?;
            let bundle = build_once(&opts, &manifest, false)?;
            let sizes = size::Sizes::measure(&bundle.dir, &bundle.wasm)?;
            if !json {
                eprintln!("{}", sizes.table());
            }
            if opts.breakdown {
                let module = fs::read(&bundle.raw_wasm)
                    .map_err(|e| format!("read {}: {e}", bundle.raw_wasm.display()))?;
                let text = size::breakdown_text(&module, 12)
                    .ok_or("could not read the wasm module for --breakdown")?;
                if !json {
                    eprintln!("{text}");
                }
            }
            let budget = match devconfig::manifest_metadata(&manifest, "budget")? {
                Some(meta) => size::Budget::parse(&meta)?,
                None => size::Budget::default(),
            };
            let bytes = |path: &Path| {
                fs::metadata(path)
                    .map(|m| m.len())
                    .map_err(|e| format!("read bundle {}: {e}", path.display()))
            };
            let mut report = report
                .field("manifest", &manifest.to_string_lossy())
                .field("out_dir", &bundle.dir.to_string_lossy())
                .field("wasm", &bundle.wasm.to_string_lossy())
                .field("js", &bundle.js.to_string_lossy())
                .bytes("wasm_bytes", bytes(&bundle.wasm)?)
                .bytes("js_bytes", bytes(&bundle.js)?)
                .raw("sizes", &sizes.json());
            // Debug builds are not optimized, so budgets apply to --release.
            if opts.release && !budget.is_empty() {
                let over = budget.check(&sizes);
                if !over.is_empty() {
                    let message = format!("size budget exceeded:\n  {}", over.join("\n  "));
                    if !json {
                        eprintln!("error: {message}");
                    }
                    report = report.field("error", &message);
                    report.ok = false;
                } else if !json {
                    eprintln!("[lumivy] size budget ok");
                }
            }
            Ok(report)
        }
        Cmd::Release { dry_run } => release::run(dry_run, json),
        Cmd::Dev { build, dev } => {
            if json {
                return Err("dev is interactive. Use build --json for one bundle".into());
            }
            cmd_dev(build, dev)?;
            Ok(report)
        }
    }
}

fn main() {
    let mut args: Vec<String> = env::args().skip(1).collect();
    let json = args.iter().any(|s| s == "--json");
    args.retain(|s| s != "--json");
    let report = run(&args, json).unwrap_or_else(|error| {
        if !json {
            eprintln!("error: {error}");
        }
        let mut report = Report::success().field("error", &error);
        report.ok = false;
        report
    });
    if json {
        report.emit(args.first().map_or("help", String::as_str));
    }
    if !report.ok {
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cmd_new_scaffolds_valid_project_files() {
        let tmp = env::temp_dir().join(format!("lumivy_cli_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        cmd_new(&tmp, None, "counter").expect("scaffold succeeds");
        assert!(tmp.join("Cargo.toml").exists());
        assert!(tmp.join("index.html").exists());
        assert!(tmp.join("src/lib.rs").exists());
        assert!(tmp.join("src/main.rs").exists());
        let cargo = fs::read_to_string(tmp.join("Cargo.toml")).unwrap();
        assert!(cargo.contains("[workspace]"));
        assert!(cargo.contains(&format!(
            "lumivy = {{ version = \"{}\", default-features = false, features = [\"wasm-alloc\"] }}",
            env!("CARGO_PKG_VERSION")
        )));
        let _ = fs::remove_dir_all(&tmp);
    }
}
