use crate::devconfig::DevFlags;
use crate::{guide, VERSION};
use std::path::{Component, Path, PathBuf};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Cmd {
    Help,
    Version,
    New {
        dir: PathBuf,
        lumivy_path: Option<PathBuf>,
        template: String,
    },
    Templates,
    Guide(guide::Query),
    Doctor {
        wasm: bool,
    },
    Check {
        build: BuildOpts,
        wasm: bool,
        /// Run the tests with Lens Doctor.
        doctor: bool,
    },
    Build(BuildOpts),
    Release {
        dry_run: bool,
    },
    Dev {
        build: BuildOpts,
        dev: DevFlags,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BuildOpts {
    pub(crate) example: Option<String>,
    pub(crate) manifest_path: Option<PathBuf>,
    pub(crate) out_dir: Option<PathBuf>,
    pub(crate) release: bool,
    pub(crate) no_opt: bool,
    /// Print code bytes per crate and the largest functions.
    pub(crate) breakdown: bool,
    /// Move `#[lazy]` bodies into chunks (`lumivy build --split`).
    pub(crate) split: bool,
    /// Put a content hash into the names of the main JS and WASM files.
    pub(crate) hash: bool,
    /// Build with the `lens` feature (`lumivy dev --lens`).
    pub(crate) lens: bool,
}

pub(crate) fn help() -> String {
    format!(
        "lumivy {VERSION} — CLI for Lumivy apps

  lumivy new <dir> [--template <name>] [--lumivy-path <path>]  Scaffold an app
  lumivy templates                         List starter apps (default counter)
  lumivy guide [topic]                     List topics or read an offline recipe
  lumivy guide --search <term>             Find recipes mentioning a symbol or phrase
  lumivy doctor [--wasm]                   Check tools and optional browser prerequisites
  lumivy check [PROJECT] [--wasm] [--doctor]  Run native tests, optionally check the WASM lib
                                           and look for reactivity mistakes (Lens Doctor)
  lumivy build [PROJECT] [OPTIONS]         Build a WASM + wasm-bindgen bundle, report sizes
  lumivy release [--dry-run]               Publish crates in dependency order after approval
  lumivy dev [PROJECT] [OPTIONS] [DEV OPTIONS]  Watch and serve on localhost

PROJECT (choose one, default ./Cargo.toml or todo-app at the repository root)
  --example <name>        Directory under examples/
  --manifest-path <path>  Path to Cargo.toml

LOCAL SOURCE FOR NEW APPS
  --lumivy-path <path>    Path to crates/lumivy (also via LUMIVY_PATH)
  Default                 Local checkout at the repository root, otherwise Git

OPTIONS
  --out-dir <dir>         Bundle directory (default target/dist-<name>)
  --release               Optimize WASM using wasm-release when available
  --no-opt                Skip wasm-opt
  --breakdown             build: show code bytes per crate and the largest functions
  --split                 build: move #[lazy] functions into chunks loaded on demand
  --hash                  build: content hash in the main JS and WASM names, for long caching
  --json                  One JSON result on stdout, except for dev
  -h, --help              Show help
  -V, --version           Show version

DEV OPTIONS (override [package.metadata.lumivy.dev] in Cargo.toml)
  --lens                  Show Lumivy Lens and Lens Doctor in the page
  --port <port>           HTTP port (default 8080, 0 selects a free port)
  --host <addr>           Listen address (default 127.0.0.1, 0.0.0.0 for the LAN)
  --open                  Open the browser once serving
  --proxy <PREFIX=URL>    Forward /PREFIX... to an http:// server (repeatable)
  --header <'Name: v'>    Add a response header (repeatable)
  --server <bin>          Fullstack: build and run this server binary, send pages to it"
    )
}

fn value(args: &[String], i: usize) -> Result<&str, String> {
    args.get(i)
        .map(String::as_str)
        .filter(|v| !v.is_empty() && !v.starts_with('-'))
        .ok_or_else(|| format!("missing value after {}", args[i - 1]))
}

pub(crate) fn parse_args(args: &[String]) -> Result<Cmd, String> {
    if args.is_empty() || args.iter().any(|a| a == "-h" || a == "--help") {
        return Ok(Cmd::Help);
    }
    match args[0].as_str() {
        "-h" | "--help" | "help" => Ok(Cmd::Help),
        "-V" | "--version" | "version" => Ok(Cmd::Version),
        "templates" if args.len() == 1 => Ok(Cmd::Templates),
        "release" => match &args[1..] {
            [] => Ok(Cmd::Release { dry_run: false }),
            [flag] if flag == "--dry-run" => Ok(Cmd::Release { dry_run: true }),
            _ => Err("usage: lumivy release [--dry-run]".into()),
        },
        "guide" => match &args[1..] {
            [] => Ok(Cmd::Guide(guide::Query::Index)),
            [topic] if !topic.starts_with('-') => {
                Ok(Cmd::Guide(guide::Query::Topic(topic.clone())))
            }
            [flag, term] if flag == "--search" && !term.trim().is_empty() => Ok(Cmd::Guide(
                guide::Query::Search(term.trim().to_ascii_lowercase()),
            )),
            _ => Err("usage: lumivy guide [topic | --search <term>]".into()),
        },
        "doctor" => match &args[1..] {
            [] => Ok(Cmd::Doctor { wasm: false }),
            [v] if v == "--wasm" => Ok(Cmd::Doctor { wasm: true }),
            _ => Err("usage: lumivy doctor [--wasm]".into()),
        },
        "check" => {
            let wasm = args.iter().any(|s| s == "--wasm");
            let doctor = args.iter().any(|s| s == "--doctor");
            let project: Vec<_> = args[1..]
                .iter()
                .filter(|s| *s != "--wasm" && *s != "--doctor")
                .cloned()
                .collect();
            let build = parse_build_opts(&project)?;
            if build.release
                || build.no_opt
                || build.breakdown
                || build.split
                || build.hash
                || build.out_dir.is_some()
            {
                return Err(
                    "check accepts --example or --manifest-path, --wasm, --doctor and --json"
                        .into(),
                );
            }
            Ok(Cmd::Check {
                build,
                wasm,
                doctor,
            })
        }
        "new" => {
            let mut dir: Option<PathBuf> = None;
            let mut lumivy_path: Option<PathBuf> = None;
            let mut template = String::from("counter");
            let mut i = 1;
            while i < args.len() {
                match args[i].as_str() {
                    "--template" => {
                        i += 1;
                        template = value(args, i)?.to_string();
                    }
                    "--lumivy-path" => {
                        i += 1;
                        let v = value(args, i)?;
                        lumivy_path = Some(PathBuf::from(v));
                    }
                    s if s.starts_with('-') => {
                        return Err(format!("unknown flag for `new`: {s}"));
                    }
                    s => {
                        if dir.is_some() {
                            return Err(format!("unexpected extra argument: {s}"));
                        }
                        dir = Some(PathBuf::from(s));
                    }
                }
                i += 1;
            }
            let dir = dir.ok_or_else(|| "usage: lumivy new <dir>".to_string())?;
            Ok(Cmd::New {
                dir,
                lumivy_path,
                template,
            })
        }
        "build" => Ok(Cmd::Build(parse_build_opts(&args[1..])?)),
        "dev" => {
            let (dev, rest) = parse_dev_flags(&args[1..])?;
            let lens = rest.iter().any(|s| s == "--lens");
            let rest: Vec<_> = rest.into_iter().filter(|s| s != "--lens").collect();
            let build = BuildOpts {
                lens,
                ..parse_build_opts(&rest)?
            };
            if build.hash {
                return Err("--hash is for `lumivy build` only".into());
            }
            Ok(Cmd::Dev { build, dev })
        }
        other => Err(format!("unknown command `{other}` (try --help)")),
    }
}

/// Splits `dev`-only flags from the build options.
fn parse_dev_flags(args: &[String]) -> Result<(DevFlags, Vec<String>), String> {
    let mut dev = DevFlags::default();
    let mut rest = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--port" => {
                i += 1;
                let v = value(args, i)?;
                dev.port = Some(
                    v.parse::<u16>()
                        .map_err(|_| format!("invalid port `{v}`"))?,
                );
            }
            "--host" => {
                i += 1;
                dev.host = Some(value(args, i)?.to_string());
            }
            "--open" => dev.open = true,
            "--proxy" => {
                i += 1;
                dev.proxies.push(value(args, i)?.to_string());
            }
            "--header" => {
                i += 1;
                dev.headers.push(value(args, i)?.to_string());
            }
            "--server" => {
                i += 1;
                dev.server = Some(value(args, i)?.to_string());
            }
            _ => rest.push(args[i].clone()),
        }
        i += 1;
    }
    Ok((dev, rest))
}

fn parse_build_opts(args: &[String]) -> Result<BuildOpts, String> {
    let mut opts = BuildOpts {
        example: None,
        manifest_path: None,
        out_dir: None,
        release: false,
        no_opt: false,
        breakdown: false,
        split: false,
        hash: false,
        lens: false,
    };
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--example" => {
                i += 1;
                let v = value(args, i)?;
                if !matches!(
                    Path::new(v).components().collect::<Vec<_>>().as_slice(),
                    [Component::Normal(_)]
                ) {
                    return Err("--example requires a single directory name under examples/".into());
                }
                opts.example = Some(v.to_owned());
            }
            "--manifest-path" => {
                i += 1;
                let v = value(args, i)?;
                opts.manifest_path = Some(PathBuf::from(v));
            }
            "--out-dir" => {
                i += 1;
                let v = value(args, i)?;
                opts.out_dir = Some(PathBuf::from(v));
            }
            "--release" => opts.release = true,
            "--no-opt" => opts.no_opt = true,
            "--breakdown" => opts.breakdown = true,
            "--split" => opts.split = true,
            "--hash" => opts.hash = true,
            other => return Err(format!("unknown option `{other}`")),
        }
        i += 1;
    }
    if opts.example.is_some() && opts.manifest_path.is_some() {
        return Err("choose either --example or --manifest-path".into());
    }
    Ok(opts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(slice: &[&str]) -> Vec<String> {
        slice.iter().map(|v| (*v).to_string()).collect()
    }

    #[test]
    fn parses_cli_commands() {
        assert_eq!(parse_args(&[]).unwrap(), Cmd::Help);
        assert_eq!(parse_args(&s(&["--version"])).unwrap(), Cmd::Version);
        assert_eq!(
            parse_args(&s(&["new", "my-app"])).unwrap(),
            Cmd::New {
                dir: PathBuf::from("my-app"),
                lumivy_path: None,
                template: "counter".into(),
            }
        );
        assert_eq!(
            parse_args(&s(&["build", "--example", "demo", "--release", "--no-opt"])).unwrap(),
            Cmd::Build(BuildOpts {
                example: Some("demo".into()),
                manifest_path: None,
                out_dir: None,
                release: true,
                no_opt: true,
                breakdown: false,
                split: false,
                hash: false,
                lens: false,
            })
        );
        assert_eq!(
            parse_args(&s(&["dev", "--example", "todo-app", "--port", "9090"])).unwrap(),
            Cmd::Dev {
                build: BuildOpts {
                    example: Some("todo-app".into()),
                    manifest_path: None,
                    out_dir: None,
                    release: false,
                    no_opt: false,
                    breakdown: false,
                    split: false,
                    hash: false,
                    lens: false,
                },
                dev: DevFlags {
                    port: Some(9090),
                    ..DevFlags::default()
                },
            }
        );
        let Cmd::Dev { dev, .. } = parse_args(&s(&[
            "dev",
            "--host",
            "0.0.0.0",
            "--open",
            "--proxy",
            "/api=http://127.0.0.1:3000",
            "--header",
            "X-A: 1",
        ]))
        .unwrap() else {
            panic!("dev expected");
        };
        assert_eq!(dev.host.as_deref(), Some("0.0.0.0"));
        assert!(dev.open);
        assert_eq!(dev.proxies, ["/api=http://127.0.0.1:3000"]);
        assert_eq!(dev.headers, ["X-A: 1"]);
        assert!(parse_args(&s(&["release"])).is_ok());
        assert_eq!(
            parse_args(&s(&["release", "--dry-run"])).unwrap(),
            Cmd::Release { dry_run: true }
        );
        assert!(parse_args(&s(&["release", "--unknown"])).is_err());
        assert!(parse_args(&s(&["build", "--port", "1"])).is_err());
        assert!(matches!(
            parse_args(&s(&["build", "--hash"])).unwrap(),
            Cmd::Build(BuildOpts { hash: true, .. })
        ));
        assert!(parse_args(&s(&["dev", "--hash"])).is_err());
        assert!(matches!(
            parse_args(&s(&["dev", "--lens"])).unwrap(),
            Cmd::Dev {
                build: BuildOpts { lens: true, .. },
                ..
            }
        ));
        assert!(parse_args(&s(&["build", "--lens"])).is_err());
        assert!(matches!(
            parse_args(&s(&["check", "--doctor"])).unwrap(),
            Cmd::Check {
                doctor: true,
                wasm: false,
                ..
            }
        ));
        assert!(parse_args(&s(&["unknown"])).is_err());
    }
}
