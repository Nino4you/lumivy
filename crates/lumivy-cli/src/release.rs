//! Dependency-ordered crate publishing for maintainers.
//!
//! `lumivy release` checks that every workspace crate uses the workspace
//! version, then runs `cargo publish` in dependency order. `--dry-run`
//! passes `--dry-run` to Cargo and does not upload anything.

use crate::devconfig::Json;
use crate::report::Report;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Workspace crates in dependency order. Dependents come after their
/// path dependencies.
pub(crate) const PUBLISH_ORDER: &[(&str, &str)] = &[
    ("lumivy-template", "crates/lumivy-template"),
    ("lumivy-core", "crates/lumivy-core"),
    ("lumivy-macros", "crates/lumivy-macros"),
    ("lumivy-view", "crates/lumivy-view"),
    ("lumivy-router", "crates/lumivy-router"),
    ("lumivy-web", "crates/lumivy-web"),
    ("lumivy-i18n", "crates/lumivy-i18n"),
    ("lumivy-a11y", "crates/lumivy-a11y"),
    ("lumivy-cli", "crates/lumivy-cli"),
    ("lumivy", "crates/lumivy"),
    ("lumivy-axum", "crates/lumivy-axum"),
];

pub(crate) fn run(dry_run: bool, _json: bool) -> Result<Report, String> {
    let cwd = env::current_dir().map_err(|e| format!("current directory: {e}"))?;
    let root = find_workspace_root(&cwd)?;
    let workspace_manifest = fs::read_to_string(root.join("Cargo.toml"))
        .map_err(|e| format!("read {}: {e}", root.join("Cargo.toml").display()))?;
    let version = parse_workspace_version(&workspace_manifest)
        .ok_or("workspace Cargo.toml has no [workspace.package] version")?;
    let metadata = read_metadata(&root)?;
    check_versions(&metadata, &version)?;

    let commands = crate_commands(dry_run);
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    for (name, args) in &commands {
        if !dry_run {
            eprintln!("[lumivy] publishing {name} {version}");
        }
        let status = Command::new(&cargo)
            .args(args)
            .current_dir(&root)
            .status()
            .map_err(|e| format!("run cargo publish for {name}: {e}"))?;
        if !status.success() {
            return Err(format!("cargo publish failed for {name}"));
        }
    }

    let crates: Vec<&str> = PUBLISH_ORDER.iter().map(|(name, _)| *name).collect();
    let command_lines: Vec<String> = commands
        .iter()
        .map(|(_, args)| format!("cargo {}", args.join(" ")))
        .collect();
    let command_refs: Vec<&str> = command_lines.iter().map(String::as_str).collect();
    Ok(Report::success()
        .raw("dry_run", if dry_run { "true" } else { "false" })
        .field("version", &version)
        .strings("crates", &crates)
        .strings("commands", &command_refs))
}

fn crate_commands(dry_run: bool) -> Vec<(String, Vec<String>)> {
    if dry_run {
        let mut args = vec!["publish".to_string(), "--dry-run".to_string()];
        for (name, _) in PUBLISH_ORDER {
            args.push("-p".to_string());
            args.push((*name).to_string());
        }
        args.push("--locked".to_string());
        return vec![("workspace".to_string(), args)];
    }
    PUBLISH_ORDER
        .iter()
        .map(|(name, _)| {
            (
                (*name).to_string(),
                vec![
                    "publish".to_string(),
                    "-p".to_string(),
                    (*name).to_string(),
                    "--locked".to_string(),
                ],
            )
        })
        .collect()
}

fn find_workspace_root(start: &Path) -> Result<PathBuf, String> {
    for dir in start.ancestors() {
        let manifest = dir.join("Cargo.toml");
        if let Ok(text) = fs::read_to_string(&manifest) {
            if text.lines().any(|line| line.trim() == "[workspace]") {
                return Ok(dir.to_path_buf());
            }
        }
    }
    Err("could not find the workspace Cargo.toml; run from the Lumivy repository".into())
}

fn parse_workspace_version(manifest: &str) -> Option<String> {
    let mut in_package = false;
    for raw in manifest.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.starts_with('[') {
            in_package = line == "[workspace.package]";
            continue;
        }
        if !in_package {
            continue;
        }
        if let Some(value) = line.strip_prefix("version") {
            if let Some(value) = value.trim_start().strip_prefix('=') {
                let value = value.trim().trim_matches('"');
                if !value.is_empty() {
                    return Some(value.to_string());
                }
            }
        }
    }
    None
}

fn read_metadata(root: &Path) -> Result<Json, String> {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let out = Command::new(&cargo)
        .args(["metadata", "--format-version", "1", "--no-deps", "--locked"])
        .current_dir(root)
        .output()
        .map_err(|e| format!("run cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "cargo metadata failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    Json::parse(&text).ok_or_else(|| "cargo metadata returned invalid JSON".to_string())
}

fn check_versions(metadata: &Json, version: &str) -> Result<(), String> {
    let Some(Json::Arr(packages)) = metadata.get("packages") else {
        return Err("cargo metadata has no packages".into());
    };
    let mut published = std::collections::BTreeMap::new();
    for (name, _) in PUBLISH_ORDER {
        published.insert(*name, false);
    }
    let mut internal = std::collections::BTreeSet::new();
    for pkg in packages {
        let Some(name) = pkg.get("name").and_then(json_str) else {
            return Err("cargo metadata package has no name".into());
        };
        internal.insert(name.to_string());
        let Some(pkg_version) = pkg.get("version").and_then(json_str) else {
            return Err(format!("{name} has no version in cargo metadata"));
        };
        if pkg_version != version {
            return Err(format!(
                "{name} has version {pkg_version}, expected workspace version {version}"
            ));
        }
        if let Some(slot) = published.get_mut(name) {
            *slot = true;
        }
    }
    for (name, found) in &published {
        if !found {
            return Err(format!("{name} is missing from cargo metadata"));
        }
    }
    for pkg in packages {
        let Some(name) = pkg.get("name").and_then(json_str) else {
            continue;
        };
        let Some(Json::Arr(deps)) = pkg.get("dependencies") else {
            continue;
        };
        for dep in deps {
            let Some(dep_name) = dep.get("name").and_then(json_str) else {
                continue;
            };
            if !internal.contains(dep_name) {
                continue;
            }
            let Some(req) = dep.get("req").and_then(json_str) else {
                return Err(format!("{name} dependency {dep_name} has no version req"));
            };
            let expected = format!("^{version}");
            if req != version && req != expected && req != format!("={version}") {
                return Err(format!(
                    "{name} requires {dep_name} {req}, expected workspace version {version}"
                ));
            }
        }
    }
    Ok(())
}

fn json_str(value: &Json) -> Option<&str> {
    match value {
        Json::Str(s) => Some(s),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_workspace_version() {
        let manifest =
            "[workspace]\nmembers = []\n\n[workspace.package]\nversion = \"1.2.3\" # comment\n";
        assert_eq!(parse_workspace_version(manifest).as_deref(), Some("1.2.3"));
        assert_eq!(
            parse_workspace_version("[package]\nversion = \"9.9.9\""),
            None
        );
    }

    #[test]
    fn publish_order_puts_dependencies_first() {
        let index = |name: &str| {
            PUBLISH_ORDER
                .iter()
                .position(|(crate_name, _)| *crate_name == name)
                .unwrap_or_else(|| panic!("missing {name}"))
        };
        for (before, after) in [
            ("lumivy-template", "lumivy-macros"),
            ("lumivy-template", "lumivy-cli"),
            ("lumivy-core", "lumivy-view"),
            ("lumivy-macros", "lumivy-view"),
            ("lumivy-view", "lumivy-router"),
            ("lumivy-router", "lumivy-web"),
            ("lumivy-web", "lumivy"),
            ("lumivy-cli", "lumivy"),
            ("lumivy", "lumivy-axum"),
        ] {
            assert!(
                index(before) < index(after),
                "{before} must precede {after}"
            );
        }
    }

    #[test]
    fn workspace_versions_are_synchronized() {
        let cwd = env::current_dir().expect("cwd");
        let root = find_workspace_root(&cwd).expect("workspace root");
        let manifest = fs::read_to_string(root.join("Cargo.toml")).expect("root manifest");
        let version = parse_workspace_version(&manifest).expect("workspace version");
        let metadata = read_metadata(&root).expect("metadata");
        check_versions(&metadata, &version).expect("versions match");
    }

    #[test]
    fn version_check_reads_package_versions_and_internal_pins() {
        let root = json_obj(vec![(
            "packages",
            Json::Arr(vec![
                json_pkg("lumivy-template", "0.4.0", vec![]),
                json_pkg(
                    "lumivy-macros",
                    "0.4.0",
                    vec![json_dep("lumivy-template", "^0.4.0", true)],
                ),
                json_pkg("lumivy-core", "0.4.0", vec![]),
                json_pkg("lumivy-view", "0.4.0", vec![]),
                json_pkg("lumivy-router", "0.4.0", vec![]),
                json_pkg("lumivy-web", "0.4.0", vec![]),
                json_pkg("lumivy-i18n", "0.4.0", vec![]),
                json_pkg("lumivy-a11y", "0.4.0", vec![]),
                json_pkg("lumivy-cli", "0.4.0", vec![]),
                json_pkg("lumivy", "0.4.0", vec![]),
                json_pkg("lumivy-axum", "0.4.0", vec![]),
            ]),
        )]);
        check_versions(&root, "0.4.0").expect("valid metadata");
        let bad_pin = json_obj(vec![(
            "packages",
            Json::Arr(vec![
                json_pkg("lumivy-template", "0.4.0", vec![]),
                json_pkg(
                    "lumivy-macros",
                    "0.4.0",
                    vec![json_dep("lumivy-template", "^0.3.0", true)],
                ),
                json_pkg("lumivy-core", "0.4.0", vec![]),
                json_pkg("lumivy-view", "0.4.0", vec![]),
                json_pkg("lumivy-router", "0.4.0", vec![]),
                json_pkg("lumivy-web", "0.4.0", vec![]),
                json_pkg("lumivy-i18n", "0.4.0", vec![]),
                json_pkg("lumivy-a11y", "0.4.0", vec![]),
                json_pkg("lumivy-cli", "0.4.0", vec![]),
                json_pkg("lumivy", "0.4.0", vec![]),
                json_pkg("lumivy-axum", "0.4.0", vec![]),
            ]),
        )]);
        let err = check_versions(&bad_pin, "0.4.0").unwrap_err();
        assert!(
            err.contains("lumivy-macros requires lumivy-template ^0.3.0"),
            "{err}"
        );
    }

    #[test]
    fn version_check_rejects_unpublished_internal_pin_without_path() {
        let metadata = json_obj(vec![(
            "packages",
            Json::Arr(vec![
                json_pkg("lumivy-template", "0.4.0", vec![]),
                json_pkg(
                    "lumivy-macros",
                    "0.4.0",
                    vec![json_dep("lumivy-template", "^0.3.0", false)],
                ),
                json_pkg("lumivy-core", "0.4.0", vec![]),
                json_pkg("lumivy-view", "0.4.0", vec![]),
                json_pkg("lumivy-router", "0.4.0", vec![]),
                json_pkg("lumivy-web", "0.4.0", vec![]),
                json_pkg("lumivy-i18n", "0.4.0", vec![]),
                json_pkg("lumivy-a11y", "0.4.0", vec![]),
                json_pkg("lumivy-cli", "0.4.0", vec![]),
                json_pkg("lumivy", "0.4.0", vec![]),
                json_pkg("lumivy-axum", "0.4.0", vec![]),
            ]),
        )]);
        let err = check_versions(&metadata, "0.4.0").unwrap_err();
        assert!(
            err.contains("lumivy-macros requires lumivy-template ^0.3.0"),
            "{err}"
        );
    }

    #[test]
    fn dry_run_plan_uses_one_combined_publish_command() {
        let dry = crate_commands(true);
        assert_eq!(dry.len(), 1);
        let (_, args) = &dry[0];
        assert!(args.contains(&"--dry-run".to_string()));
        assert!(args.iter().filter(|arg| *arg == "-p").count() == PUBLISH_ORDER.len());
        for (name, _) in PUBLISH_ORDER {
            assert!(args.contains(&(*name).to_string()), "missing {name}");
        }
        let real = crate_commands(false);
        assert_eq!(real.len(), PUBLISH_ORDER.len());
        assert!(real
            .iter()
            .all(|(_, args)| !args.iter().any(|arg| arg == "--dry-run")));
    }

    fn json_obj(fields: Vec<(&str, Json)>) -> Json {
        Json::Obj(
            fields
                .into_iter()
                .map(|(k, v)| (k.to_string(), v))
                .collect(),
        )
    }

    fn json_pkg(name: &str, version: &str, deps: Vec<Json>) -> Json {
        json_obj(vec![
            ("name", Json::Str(name.to_string())),
            ("version", Json::Str(version.to_string())),
            ("dependencies", Json::Arr(deps)),
        ])
    }

    fn json_dep(name: &str, req: &str, path: bool) -> Json {
        let mut fields = vec![
            ("name", Json::Str(name.to_string())),
            ("req", Json::Str(req.to_string())),
        ];
        if path {
            fields.push(("path", Json::Str(format!("/repo/crates/{name}"))));
        }
        json_obj(fields)
    }
}
