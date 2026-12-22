use crate::args::BuildOpts;
use crate::dev::inject_live_reload;
use std::fs;
use std::io::{BufRead, BufReader, IsTerminal};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

pub(crate) fn resolve_manifest(opts: &BuildOpts) -> Result<PathBuf, String> {
    if let Some(m) = &opts.manifest_path {
        if m.is_file() {
            return Ok(m.clone());
        }
        return Err(format!("manifest not found: {}", m.display()));
    }
    if let Some(ex) = &opts.example {
        let p = PathBuf::from("examples").join(ex).join("Cargo.toml");
        if p.exists() {
            return Ok(p);
        }
        return Err(format!("example manifest not found: {}", p.display()));
    }
    let local = PathBuf::from("Cargo.toml");
    let todo = PathBuf::from("examples")
        .join("todo-app")
        .join("Cargo.toml");
    if todo.exists() && local.exists() {
        let text = fs::read_to_string(&local).unwrap_or_default();
        if text.contains("[workspace]") && !text.contains("[package]") {
            return Ok(todo);
        }
    }
    if local.is_file() {
        Ok(local)
    } else {
        Err("no Cargo.toml found in current directory".to_string())
    }
}

pub(crate) fn parse_pkg_name(cargo_toml: &str) -> Option<String> {
    parse_name_in(cargo_toml, "[package]")
}

fn parse_name_in(cargo_toml: &str, section: &str) -> Option<String> {
    let mut in_package = false;
    for raw in cargo_toml.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            in_package = line == section;
            continue;
        }
        if in_package {
            if let Some(rest) = line.strip_prefix("name") {
                let rest = rest.trim_start();
                if let Some(val) = rest.strip_prefix('=') {
                    let val = val.split('#').next()?.trim().trim_matches(['"', '\'']);
                    return Some(val.replace('-', "_"));
                }
            }
        }
    }
    None
}

pub(crate) fn extract_json_str(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\":\"");
    let start = json.find(&needle)? + needle.len();
    let mut chars = json[start..].chars();
    let mut out = String::new();
    while let Some(c) = chars.next() {
        match c {
            '"' => return Some(out),
            '\\' => out.push(match chars.next()? {
                c @ ('\\' | '"' | '/') => c,
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                'b' => '\u{8}',
                'f' => '\u{c}',
                'u' => {
                    let mut code = 0;
                    for _ in 0..4 {
                        code = code * 16 + chars.next()?.to_digit(16)?;
                    }
                    char::from_u32(code)?
                }
                _ => return None,
            }),
            c => out.push(c),
        }
    }
    None
}

fn resolve_target_and_pkg(manifest: &Path) -> Result<(PathBuf, String), String> {
    let cargo_txt =
        fs::read_to_string(manifest).map_err(|e| format!("read {}: {e}", manifest.display()))?;
    let pkg = parse_name_in(&cargo_txt, "[lib]")
        .or_else(|| parse_pkg_name(&cargo_txt))
        .ok_or_else(|| format!("missing [package] name in {}", manifest.display()))?;

    let out = Command::new("cargo")
        .args([
            "metadata",
            "--manifest-path",
            &manifest.to_string_lossy(),
            "--no-deps",
            "--format-version",
            "1",
        ])
        .output()
        .map_err(|e| format!("failed to run cargo metadata: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).into_owned());
    }
    let json = String::from_utf8_lossy(&out.stdout);
    let target = extract_json_str(&json, "target_directory")
        .ok_or_else(|| "cargo metadata missing target_directory".to_string())?;
    Ok((PathBuf::from(target), pkg))
}

fn has_wasm_release_profile(manifest: &Path) -> bool {
    let mut dir = manifest.parent();
    while let Some(d) = dir {
        let root_toml = d.join("Cargo.toml");
        if let Ok(txt) = fs::read_to_string(&root_toml) {
            if txt.contains("[profile.wasm-release]") {
                return true;
            }
            if txt.contains("[workspace]") {
                return false;
            }
        }
        dir = d.parent();
    }
    false
}

fn command_exists(name: &str) -> bool {
    Command::new(name)
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub(crate) struct Bundle {
    pub(crate) dir: PathBuf,
    pub(crate) wasm: PathBuf,
    pub(crate) js: PathBuf,
    /// Cargo's `wasm32` output, before `wasm-bindgen`.
    pub(crate) raw_wasm: PathBuf,
}

/// Link arguments for `--split`: relocations for the splitter and a table
/// the chunk loader can grow.
const SPLIT_LINK_ARGS: [&str; 2] = ["-Clink-arg=--emit-relocs", "-Clink-arg=--growable-table"];

/// Adds the Rust flags for bundles to `cmd`. Release builds strip build and
/// cargo paths from panic locations unless the caller already remaps paths.
/// Split builds add [`SPLIT_LINK_ARGS`].
///
/// Cargo reads only one source of flags. Flags from the environment are
/// extended there (0x1f-separated, so paths with spaces survive). Otherwise
/// `--config` adds to the list in `.cargo/config.toml` instead of hiding it.
fn add_rustflags(cmd: &mut Command, release: bool, split: bool) {
    let env = match std::env::var("CARGO_ENCODED_RUSTFLAGS") {
        Ok(enc) => Some(enc.split('\x1f').map(String::from).collect::<Vec<_>>()),
        Err(_) => std::env::var("RUSTFLAGS")
            .ok()
            .map(|f| f.split_whitespace().map(String::from).collect()),
    };
    let configs = match env {
        Some(_) => Vec::new(),
        None => cargo_configs(),
    };
    let remaps = |text: &String| text.contains("--remap-path-prefix");
    let mut flags = Vec::new();
    if release && !env.iter().flatten().any(remaps) && !configs.iter().any(remaps) {
        if let Ok(cwd) = std::env::current_dir() {
            flags.push(format!("--remap-path-prefix={}=.", cwd.display()));
        }
        if let Some(home) = cargo_home() {
            flags.push(format!("--remap-path-prefix={}=c", home.display()));
        }
    }
    if split {
        flags.extend(SPLIT_LINK_ARGS.iter().map(|f| f.to_string()));
    }
    if flags.is_empty() {
        return;
    }
    match env {
        Some(mut all) => {
            all.retain(|f| !f.is_empty());
            all.extend(flags);
            cmd.env_remove("RUSTFLAGS");
            cmd.env("CARGO_ENCODED_RUSTFLAGS", all.join("\x1f"));
        }
        None => {
            let key = rustflags_key(&configs);
            let list: Vec<String> = flags.iter().map(|f| toml_string(f)).collect();
            cmd.arg("--config")
                .arg(format!("{key}=[{}]", list.join(",")));
        }
    }
}

fn cargo_home() -> Option<PathBuf> {
    std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("USERPROFILE")
                .or_else(|| std::env::var_os("HOME"))
                .map(|h| PathBuf::from(h).join(".cargo"))
        })
}

/// Texts of the config files cargo reads: from the current folder upwards
/// and in the cargo home.
fn cargo_configs() -> Vec<String> {
    let cwd = std::env::current_dir().unwrap_or_default();
    let mut dirs: Vec<PathBuf> = cwd.ancestors().map(|d| d.join(".cargo")).collect();
    dirs.extend(cargo_home());
    dirs.iter()
        .filter_map(|dir| {
            let text = |name| fs::read_to_string(dir.join(name)).ok();
            text("config").or_else(|| text("config.toml"))
        })
        .collect()
}

/// The list to extend. Cargo ignores `build.rustflags` once a matching
/// `target` table has flags, so use that table only if a config does.
fn rustflags_key(configs: &[String]) -> &'static str {
    const TARGET: &str = "target.wasm32-unknown-unknown.rustflags";
    let mut table = String::new();
    for line in configs.iter().flat_map(|c| c.lines()) {
        let line = line.trim();
        if line.starts_with('[') {
            table = line.to_string();
        }
        let wasm = |s: &str| s.contains("target") && s.contains("wasm");
        let key = line.split('=').next().unwrap_or_default().trim();
        if (key == "rustflags" && wasm(&table)) || (key.ends_with(".rustflags") && wasm(key)) {
            return TARGET;
        }
    }
    if std::env::var_os("CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS").is_some() {
        return TARGET;
    }
    "build.rustflags"
}

fn toml_string(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Runs `wasm-opt -Oz` on `path` in place and logs the saving.
fn wasm_opt(path: &Path) {
    let before = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let status = Command::new("wasm-opt")
        .args(["-Oz", "--enable-bulk-memory"])
        .arg(path)
        .arg("-o")
        .arg(path)
        .stdout(Stdio::null())
        .status();
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if status.is_ok_and(|s| s.success()) {
        let after = fs::metadata(path).map(|m| m.len()).unwrap_or(before);
        let pct = if before > 0 && after <= before {
            ((before - after) as f64 / before as f64) * 100.0
        } else {
            0.0
        };
        eprintln!("[lumivy] wasm-opt -Oz {name}: {before} -> {after} bytes ({pct:.1}% saved)");
    } else {
        eprintln!(
            "warning: wasm-opt failed on {name}, the file is NOT optimized. Update binaryen, or pass --no-opt to skip this step"
        );
    }
}

/// Main module after [`crate::split::split`], written next to cargo's
/// output, and the chunks still in memory.
struct SplitFiles {
    main: PathBuf,
    chunks: Vec<crate::split::Chunk>,
    build_id: String,
}

fn build_hash(bytes: &[u8]) -> String {
    let mut hash = 0xcbf29ce484222325u64;
    for &byte in bytes {
        hash ^= byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn append_custom_section(bytes: &mut Vec<u8>, name: &str, data: &[u8]) {
    fn leb(mut value: usize, out: &mut Vec<u8>) {
        loop {
            let mut byte = (value & 0x7f) as u8;
            value >>= 7;
            if value != 0 {
                byte |= 0x80;
            }
            out.push(byte);
            if value == 0 {
                break;
            }
        }
    }
    let mut payload = Vec::with_capacity(name.len() + data.len() + 5);
    leb(name.len(), &mut payload);
    payload.extend_from_slice(name.as_bytes());
    payload.extend_from_slice(data);
    bytes.push(0);
    leb(payload.len(), bytes);
    bytes.extend_from_slice(&payload);
}

const SPLIT_EXPORTS: &[&str] = &[
    "ls_set_build",
    "ls_load",
    "ls_drop",
    "ls_state",
    "ls_error",
    "ls_preload",
    "ls_watch_preload",
    "ls_chunk_wait",
    "ls_route_chunks",
    "ls_throw_later",
];

fn imports_split_loader(line: &str) -> bool {
    let Some((clause, _)) = line.rsplit_once(" from ") else {
        return false;
    };
    clause
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .any(|token| SPLIT_EXPORTS.contains(&token))
}

fn inject_build_id(js: &mut String, id: &str) -> Result<(), String> {
    let spec = js
        .lines()
        .find_map(|line| {
            let line = line.trim_start();
            if !line.starts_with("import ")
                || !line.contains("snippets/")
                || !imports_split_loader(line)
            {
                return None;
            }
            let target = line
                .rsplit(" from ")
                .next()?
                .trim()
                .trim_end_matches(';')
                .trim();
            let quote = target.chars().next()?;
            if quote != '\'' && quote != '"' {
                return None;
            }
            target
                .strip_prefix(quote)?
                .strip_suffix(quote)
                .map(str::to_string)
        })
        .ok_or_else(|| "split loader import not found in main JS".to_string())?;
    let single = format!("from '{spec}'");
    let double = format!("from \"{spec}\"");
    if !js.contains(&single) && !js.contains(&double) {
        return Err("split loader import not found in main JS".to_string());
    }
    *js = js
        .replace(&single, &format!("from '{spec}?lumivy-build={id}'"))
        .replace(&double, &format!("from \"{spec}?lumivy-build={id}\""));
    js.push_str(&format!(
        "\nimport {{ ls_set_build as __lumivySetBuild }} from '{spec}?lumivy-build={id}';\n__lumivySetBuild(\"{id}\");\n"
    ));
    Ok(())
}

fn split_module(wasm_in: &Path, pkg_name: &str) -> Result<SplitFiles, String> {
    let started = Instant::now();
    let input = fs::read(wasm_in).map_err(|e| format!("read {}: {e}", wasm_in.display()))?;
    let main = wasm_in.with_file_name(format!("{pkg_name}_split.wasm"));
    let (bytes, chunks) = match crate::split::split(&input)? {
        Some(split) => (split.main, split.chunks),
        None => {
            eprintln!("[lumivy] split: no #[lazy] functions, nothing to split");
            (crate::split::strip_link_sections(&input)?, Vec::new())
        }
    };
    for c in &chunks {
        eprintln!(
            "[lumivy] split: chunk `{}` takes {} function(s), {} bytes",
            c.name,
            c.functions,
            c.wasm.len()
        );
    }
    eprintln!(
        "[lumivy] split: main {} -> {} bytes in {} ms",
        input.len(),
        bytes.len(),
        started.elapsed().as_millis()
    );
    let build_id = build_hash(&input);
    fs::write(&main, bytes).map_err(|e| format!("write {}: {e}", main.display()))?;
    Ok(SplitFiles {
        main,
        chunks,
        build_id,
    })
}

/// Why a watched build produced no bundle.
pub(crate) enum BuildFailure {
    /// A newer change arrived; the build was stopped early.
    Superseded,
    /// A tool failed. `output` holds the captured compiler output (may be empty).
    Failed { message: String, output: String },
}

impl From<String> for BuildFailure {
    fn from(message: String) -> Self {
        Self::Failed {
            message,
            output: String::new(),
        }
    }
}

/// Polls the change check this often while cargo runs.
const STALE_POLL: Duration = Duration::from_millis(25);

pub(crate) fn build_once(
    opts: &BuildOpts,
    manifest: &Path,
    live_reload: bool,
) -> Result<Bundle, String> {
    build_watched(opts, manifest, live_reload, None).map_err(|f| match f {
        BuildFailure::Superseded => "build superseded".to_string(),
        BuildFailure::Failed { message, .. } => message,
    })
}

/// Output folder `build` writes to, without building.
pub(crate) fn dist_dir_for(opts: &BuildOpts, manifest: &Path) -> Result<PathBuf, String> {
    let (target_dir, pkg_name) = resolve_target_and_pkg(manifest)?;
    Ok(opts
        .out_dir
        .clone()
        .unwrap_or_else(|| target_dir.join(format!("dist-{pkg_name}"))))
}

/// Builds like [`build_once`]. With `stale`, cargo output is captured for the
/// dev overlay, and the build stops with [`BuildFailure::Superseded`] as soon
/// as `stale` returns `true`.
pub(crate) fn build_watched(
    opts: &BuildOpts,
    manifest: &Path,
    live_reload: bool,
    mut stale: Option<&mut dyn FnMut() -> bool>,
) -> Result<Bundle, BuildFailure> {
    let started = Instant::now();
    let (target_dir, pkg_name) = resolve_target_and_pkg(manifest)?;
    let app_dir = manifest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let dist_dir = opts
        .out_dir
        .clone()
        .unwrap_or_else(|| target_dir.join(format!("dist-{pkg_name}")));

    let mut cmd = Command::new("cargo");
    cmd.args([
        "build",
        "--lib",
        "--manifest-path",
        &manifest.to_string_lossy(),
        "--target",
        "wasm32-unknown-unknown",
    ]);

    add_rustflags(&mut cmd, opts.release, opts.split);
    if opts.split {
        cmd.args(["--features", "lumivy/split"]);
    }
    if opts.lens {
        cmd.args(["--features", "lumivy/lens"]);
    }
    let profile_dir = if opts.release {
        if has_wasm_release_profile(manifest) {
            cmd.args(["--profile", "wasm-release"]);
            "wasm-release"
        } else {
            cmd.arg("--release");
            "release"
        }
    } else {
        "debug"
    };

    eprintln!(
        "[lumivy] building {} ({profile_dir})...",
        manifest.display()
    );
    let cargo_started = Instant::now();
    match stale.as_deref_mut() {
        Some(stale) => run_cargo_watched(cmd, stale)?,
        None => {
            let status = cmd
                .stdout(Stdio::null())
                .status()
                .map_err(|e| format!("failed to run cargo build: {e}"))?;
            if !status.success() {
                return Err("cargo build failed".to_string().into());
            }
        }
    }
    let cargo_ms = cargo_started.elapsed().as_millis();
    if stale.is_some_and(|f| f()) {
        return Err(BuildFailure::Superseded);
    }

    let wasm_in = target_dir
        .join("wasm32-unknown-unknown")
        .join(profile_dir)
        .join(format!("{pkg_name}.wasm"));
    if !wasm_in.exists() {
        return Err(format!("missing wasm artifact: {}", wasm_in.display()).into());
    }

    fs::create_dir_all(&dist_dir).map_err(|e| format!("create dist dir: {e}"))?;
    let resolved = dist_dir
        .canonicalize()
        .map_err(|e| format!("resolve output directory: {e}"))?;
    let source = app_dir
        .canonicalize()
        .map_err(|e| format!("resolve app directory: {e}"))?;
    if source.starts_with(&resolved) || resolved.starts_with(source.join("public")) {
        return Err(
            "choose a separate --out-dir outside public/ and distinct from the project root"
                .to_string()
                .into(),
        );
    }
    let split = if opts.split {
        Some(split_module(&wasm_in, &pkg_name)?)
    } else {
        None
    };
    let bindgen_input = split.as_ref().map_or(&wasm_in, |s| &s.main);
    let snippets_dir = dist_dir.join("snippets");
    if snippets_dir.exists() {
        fs::remove_dir_all(&snippets_dir)
            .map_err(|e| format!("clear {}: {e}", snippets_dir.display()))?;
    }
    let bindgen_started = Instant::now();
    let mut bindgen = Command::new("wasm-bindgen");
    if opts.release {
        bindgen.args(["--remove-name-section", "--remove-producers-section"]);
    }
    let wb_status = bindgen
        .args([
            "--target",
            "web",
            "--no-typescript",
            "--out-name",
            &pkg_name,
            "--out-dir",
        ])
        .arg(&dist_dir)
        .arg(bindgen_input)
        .stdout(std::process::Stdio::null())
        .status()
        .map_err(|e| format!("failed to run wasm-bindgen (see `lumivy doctor --wasm`): {e}"))?;
    if !wb_status.success() {
        return Err("wasm-bindgen failed".to_string().into());
    }
    let bindgen_ms = bindgen_started.elapsed().as_millis();

    let mut bg_wasm = dist_dir.join(format!("{pkg_name}_bg.wasm"));
    let mut js_file = dist_dir.join(format!("{pkg_name}.js"));
    let chunk_dir = dist_dir.join(crate::size::CHUNK_DIR);
    if chunk_dir.exists() {
        fs::remove_dir_all(&chunk_dir)
            .map_err(|e| format!("clear {}: {e}", chunk_dir.display()))?;
    }
    let mut chunk_files = Vec::new();
    if let Some(split) = &split {
        if !split.chunks.is_empty() {
            fs::create_dir_all(&chunk_dir).map_err(|e| format!("create chunk dir: {e}"))?;
        }
        for chunk in &split.chunks {
            let path = chunk_dir.join(format!("{}.wasm", chunk.name));
            fs::write(&path, &chunk.wasm).map_err(|e| format!("write {}: {e}", path.display()))?;
            chunk_files.push(path);
        }
        let manifest = crate::split::manifest(&split.chunks);
        fs::write(dist_dir.join("chunks.json"), manifest)
            .map_err(|e| format!("write chunks.json: {e}"))?;
    }
    if opts.release && bg_wasm.exists() && !opts.no_opt {
        if command_exists("wasm-opt") {
            for path in std::iter::once(&bg_wasm).chain(&chunk_files) {
                wasm_opt(path);
            }
        } else {
            eprintln!(
                "[lumivy] tip: install wasm-opt (binaryen) for smaller --release bundles, or pass --no-opt"
            );
        }
    }

    if let Some(split) = &split {
        for path in &chunk_files {
            let mut bytes = fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
            append_custom_section(&mut bytes, "lumivy-build", split.build_id.as_bytes());
            fs::write(path, bytes).map_err(|e| format!("write {}: {e}", path.display()))?;
        }
        let js_path = dist_dir.join(format!("{pkg_name}.js"));
        if js_path.exists() {
            let mut js = fs::read_to_string(&js_path).map_err(|e| format!("read js: {e}"))?;
            if !split.chunks.is_empty() {
                inject_build_id(&mut js, &split.build_id)?;
            }
            fs::write(&js_path, js).map_err(|e| format!("write js: {e}"))?;
        }
    }
    if let Ok(meta) = fs::metadata(&bg_wasm) {
        eprintln!(
            "[lumivy] bundle: {} ({} bytes)",
            bg_wasm.display(),
            meta.len()
        );
    }

    let mut written = Vec::new();
    let mut renamed = Vec::new();
    if opts.hash {
        renamed = hash_names(&dist_dir, &pkg_name)?;
        let [(_, wasm), (_, js)] = &renamed[..] else {
            unreachable!()
        };
        bg_wasm = dist_dir.join(wasm);
        js_file = dist_dir.join(js);
        written.extend([PathBuf::from(wasm), PathBuf::from(js)]);
        written.push(PathBuf::from(ASSETS_JSON));
    }

    let index_src = app_dir.join("index.html");
    if index_src.exists() {
        let mut html =
            fs::read_to_string(&index_src).map_err(|e| format!("read index.html: {e}"))?;
        for (from, to) in &renamed {
            html = html.replace(from, to);
        }
        let final_html = if live_reload {
            inject_live_reload(&html)
        } else {
            html
        };
        fs::write(dist_dir.join("index.html"), final_html)
            .map_err(|e| format!("write dist index.html: {e}"))?;
    }
    let assets = copy_static_assets(app_dir, &dist_dir)?;
    if !assets.is_empty() {
        eprintln!("[lumivy] copied {} static asset(s)", assets.len());
    }
    written.extend(assets);
    let id = build_hash(resolved.to_string_lossy().as_bytes());
    let record = target_dir.join(format!("lumivy-dist-{id}.txt"));
    let gone = remove_stale(&record, &dist_dir, &written)?;
    if gone > 0 {
        eprintln!("[lumivy] removed {gone} old file(s) from the output folder");
    }
    eprintln!(
        "[lumivy] built in {} ms (cargo {cargo_ms} ms, wasm-bindgen {bindgen_ms} ms)",
        started.elapsed().as_millis()
    );

    Ok(Bundle {
        js: js_file,
        wasm: bg_wasm,
        dir: dist_dir,
        raw_wasm: wasm_in,
    })
}

/// Builds the native server binary `bin` of the package at `manifest` for
/// `lumivy dev --server`, stoppable like [`build_watched`]. Returns its path.
pub(crate) fn build_server_bin(
    manifest: &Path,
    bin: &str,
    stale: &mut dyn FnMut() -> bool,
) -> Result<PathBuf, BuildFailure> {
    let started = Instant::now();
    let (target_dir, _) = resolve_target_and_pkg(manifest)?;
    let mut cmd = Command::new("cargo");
    cmd.args([
        "build",
        "--bin",
        bin,
        "--manifest-path",
        &manifest.to_string_lossy(),
    ]);
    eprintln!("[lumivy] building server `{bin}`...");
    run_cargo_watched(cmd, stale)?;
    let exe = target_dir
        .join("debug")
        .join(format!("{bin}{}", std::env::consts::EXE_SUFFIX));
    if !exe.exists() {
        return Err(format!("missing server binary: {}", exe.display()).into());
    }
    eprintln!(
        "[lumivy] server built in {} ms",
        started.elapsed().as_millis()
    );
    Ok(exe)
}

/// Runs cargo with its stderr echoed and captured, and stops it once `stale`
/// reports a newer change.
fn run_cargo_watched(
    mut cmd: Command,
    stale: &mut dyn FnMut() -> bool,
) -> Result<(), BuildFailure> {
    let color = std::io::stderr().is_terminal();
    cmd.arg(if color {
        "--color=always"
    } else {
        "--color=never"
    });
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Own process group, so an interrupt reaches rustc as well as cargo.
        cmd.process_group(0);
    }
    let mut child = cmd
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("failed to run cargo build: {e}"))?;
    let pipe = child.stderr.take();
    let reader = thread::spawn(move || {
        let mut out = String::new();
        if let Some(pipe) = pipe {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                eprintln!("{line}");
                out.push_str(&line);
                out.push('\n');
            }
        }
        out
    });
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let out = reader.join().unwrap_or_default();
                if status.success() {
                    return Ok(());
                }
                return Err(BuildFailure::Failed {
                    message: "cargo build failed".to_string(),
                    output: strip_ansi(&out),
                });
            }
            Ok(None) => {}
            Err(e) => return Err(format!("wait for cargo build: {e}").into()),
        }
        if cfg!(unix) && stale() {
            interrupt(&mut child);
            let _ = reader.join();
            return Err(BuildFailure::Superseded);
        }
        thread::sleep(STALE_POLL);
    }
}

/// Stops cargo the way Ctrl-C does: SIGINT to its whole process group, so
/// no rustc keeps writing to the target folder. Falls back to a hard kill.
fn interrupt(child: &mut Child) {
    let group = format!("-{}", child.id());
    let sent = Command::new("kill")
        .args(["-INT", "--", &group])
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !sent {
        let _ = child.kill();
    }
    let _ = child.wait();
}

/// Removes ANSI escape sequences (colors) from compiler output.
pub(crate) fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        if chars.next() == Some('[') {
            for c in chars.by_ref() {
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
        }
    }
    out
}

/// Extensions of files next to `index.html` that `build` copies to dist
/// (stylesheets, images, fonts, manifests).
const ASSET_EXTS: &[&str] = &[
    "css",
    "svg",
    "png",
    "jpg",
    "jpeg",
    "gif",
    "webp",
    "avif",
    "ico",
    "woff",
    "woff2",
    "ttf",
    "otf",
    "webmanifest",
    "txt",
    "xml",
];

pub(crate) fn is_asset(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ASSET_EXTS.iter().any(|a| a.eq_ignore_ascii_case(e)))
}

/// Maps the plain names to the hashed ones, for servers that render the HTML.
const ASSETS_JSON: &str = "assets.json";

/// Renames the main WASM and JS files to `<name>-<hash>` and writes
/// [`ASSETS_JSON`]. Returns `[(old, new)]`, the WASM file first. The JS hash
/// covers the WASM name, so it changes with either file.
fn hash_names(dist: &Path, pkg: &str) -> Result<Vec<(String, String)>, String> {
    let err = |e| format!("hash file names: {e}");
    let short = |bytes: &[u8]| build_hash(bytes)[..10].to_string();
    let wasm = format!("{pkg}_bg.wasm");
    let js = format!("{pkg}.js");
    let hash = short(&fs::read(dist.join(&wasm)).map_err(err)?);
    let wasm_new = format!("{pkg}_bg-{hash}.wasm");
    let code = fs::read_to_string(dist.join(&js))
        .map_err(err)?
        .replace(&wasm, &wasm_new);
    let js_new = format!("{pkg}-{}.js", short(code.as_bytes()));
    fs::rename(dist.join(&wasm), dist.join(&wasm_new)).map_err(err)?;
    fs::write(dist.join(&js_new), code).map_err(err)?;
    fs::remove_file(dist.join(&js)).map_err(err)?;
    let map = format!("{{\"{js}\":\"{js_new}\",\"{wasm}\":\"{wasm_new}\"}}\n");
    fs::write(dist.join(ASSETS_JSON), map).map_err(err)?;
    Ok(vec![(wasm, wasm_new), (js, js_new)])
}

/// Deletes files that the previous build put into `dist` and this one did
/// not, then stores `written` in `record`. Files from elsewhere stay.
fn remove_stale(record: &Path, dist: &Path, written: &[PathBuf]) -> Result<usize, String> {
    let mut gone = 0;
    for old in fs::read_to_string(record).unwrap_or_default().lines() {
        let old = Path::new(old);
        let inside = old
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)));
        if inside && !written.iter().any(|w| w == old) && fs::remove_file(dist.join(old)).is_ok() {
            gone += 1;
        }
    }
    let list: Vec<_> = written.iter().map(|p| p.to_string_lossy()).collect();
    fs::write(record, list.join("\n")).map_err(|e| format!("write {}: {e}", record.display()))?;
    Ok(gone)
}

/// Copies static assets into `dist`: every file in `public/` (keeping its
/// folders) and asset files next to `index.html`, e.g. `style.css`.
/// Returns the copied files, relative to `dist`.
pub(crate) fn copy_static_assets(app_dir: &Path, dist_dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut copied = Vec::new();
    if let Ok(entries) = fs::read_dir(app_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if entry.file_type().is_ok_and(|ty| ty.is_file()) && is_asset(&p) {
                fs::copy(&p, dist_dir.join(entry.file_name()))
                    .map_err(|e| format!("copy {}: {e}", p.display()))?;
                copied.push(entry.file_name().into());
            }
        }
    }
    let public = app_dir.join("public");
    if public.is_symlink() {
        return Ok(copied);
    }
    let mut stack = vec![public.clone()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            let ty = entry
                .file_type()
                .map_err(|e| format!("read {}: {e}", p.display()))?;
            let rel = p.strip_prefix(&public).unwrap_or(&p);
            if ty.is_dir() {
                fs::create_dir_all(dist_dir.join(rel))
                    .map_err(|e| format!("create {}: {e}", rel.display()))?;
                stack.push(p);
            } else if ty.is_file() {
                fs::copy(&p, dist_dir.join(rel))
                    .map_err(|e| format!("copy {}: {e}", p.display()))?;
                copied.push(rel.to_path_buf());
            }
        }
    }
    Ok(copied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::env;

    #[test]
    fn build_id_rewrites_split_loader_import_only() {
        let mut js = "import { ls_chunk_wait, ls_load } from './snippets/lumivy-web-abc/inline0.js';\nimport * as import4 from \"./snippets/lumivy-web-abc/inline0.js\"\nconst x = { \"./snippets/lumivy-web-abc/inline0.js\": import4 };\n".to_string();
        inject_build_id(&mut js, "abcd").unwrap();
        assert!(
            js.contains("from './snippets/lumivy-web-abc/inline0.js?lumivy-build=abcd';"),
            "{js}"
        );
        assert!(
            js.contains("from \"./snippets/lumivy-web-abc/inline0.js?lumivy-build=abcd\""),
            "{js}"
        );
        assert!(
            js.contains("\"./snippets/lumivy-web-abc/inline0.js\": import4"),
            "{js}"
        );
        assert!(js.contains("ls_set_build as __lumivySetBuild"), "{js}");
        assert!(js.contains("__lumivySetBuild(\"abcd\");"), "{js}");
    }

    #[test]
    fn build_id_picks_split_loader_after_stream_snippet() {
        let mut js = "import { ls_value } from './snippets/lumivy-web-abc/inline1.js';\nimport { ls_load } from './snippets/lumivy-web-abc/inline0.js';\n".to_string();
        inject_build_id(&mut js, "abcd").unwrap();
        assert!(
            js.contains("from './snippets/lumivy-web-abc/inline1.js';"),
            "{js}"
        );
        assert!(
            js.contains("from './snippets/lumivy-web-abc/inline0.js?lumivy-build=abcd';"),
            "{js}"
        );
        assert!(
            js.contains("import { ls_set_build as __lumivySetBuild } from './snippets/lumivy-web-abc/inline0.js?lumivy-build=abcd';"),
            "{js}"
        );
    }

    #[test]
    fn strips_color_codes() {
        assert_eq!(
            strip_ansi("\u{1b}[0m\u{1b}[1m\u{1b}[38;5;9merror\u{1b}[0m: bad"),
            "error: bad"
        );
        assert_eq!(strip_ansi("plain"), "plain");
    }

    #[test]
    fn parses_cargo_toml_and_metadata_json() {
        let toml = "[package]\nname = \"lumivy-todo-app\"\nversion = \"0.1.0\"\n";
        assert_eq!(parse_pkg_name(toml).as_deref(), Some("lumivy_todo_app"));

        let json = r#"{"packages":[],"target_directory":"C:\\Dev\\lumivy\\target","version":1}"#;
        assert_eq!(
            extract_json_str(json, "target_directory").as_deref(),
            Some(r"C:\Dev\lumivy\target")
        );
    }

    #[test]
    fn copies_assets_next_to_index_and_public_dir() {
        let base = env::temp_dir().join(format!("lumivy_cli_assets_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let app = base.join("app");
        let dist = base.join("dist");
        fs::create_dir_all(app.join("public/fonts")).unwrap();
        fs::create_dir_all(&dist).unwrap();
        fs::write(app.join("style.css"), "body{}").unwrap();
        fs::write(app.join("logo.SVG"), "<svg/>").unwrap();
        fs::write(app.join("Cargo.toml"), "[package]").unwrap();
        fs::write(app.join("notes.md"), "x").unwrap();
        fs::write(app.join("public/robots.txt"), "User-agent: *").unwrap();
        fs::write(app.join("public/fonts/a.woff2"), "x").unwrap();
        fs::write(app.join("public/data.bin"), "x").unwrap();

        #[cfg(unix)]
        std::os::unix::fs::symlink(app.join("public"), app.join("public/loop")).unwrap();
        assert_eq!(copy_static_assets(&app, &dist).unwrap().len(), 5);
        assert_eq!(
            fs::read_to_string(dist.join("style.css")).unwrap(),
            "body{}"
        );
        assert!(dist.join("logo.SVG").exists());
        assert!(dist.join("robots.txt").exists());
        assert!(dist.join("fonts/a.woff2").exists());
        assert!(dist.join("data.bin").exists(), "public/ is copied as is");
        assert!(!dist.join("Cargo.toml").exists());
        assert!(!dist.join("notes.md").exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn hashed_names_follow_the_content_and_old_files_go() {
        let base = env::temp_dir().join(format!("lumivy_cli_hash_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let dist = base.join("dist");
        fs::create_dir_all(dist.join("img")).unwrap();
        let build = |wasm: &str| {
            fs::write(dist.join("app_bg.wasm"), wasm).unwrap();
            fs::write(dist.join("app.js"), "new URL('app_bg.wasm', u)").unwrap();
            hash_names(&dist, "app").unwrap()
        };
        let a = build("one");
        assert_eq!(a, build("one"));
        let b = build("two");
        assert!(a[0].1 != b[0].1 && a[1].1 != b[1].1);
        let js = fs::read_to_string(dist.join(&b[1].1)).unwrap();
        assert_eq!(js, format!("new URL('{}', u)", b[0].1));
        assert!(!dist.join("app.js").exists() && !dist.join("app_bg.wasm").exists());
        let map = fs::read_to_string(dist.join(ASSETS_JSON)).unwrap();
        assert_eq!(extract_json_str(&map, "app.js"), Some(b[1].1.clone()));

        let record = base.join("record.txt");
        fs::write(dist.join("img/old.png"), "x").unwrap();
        fs::write(dist.join("foreign.txt"), "x").unwrap();
        fs::write(base.join("outside.txt"), "x").unwrap();
        let first = [PathBuf::from("img/old.png"), PathBuf::from(&a[1].1)];
        assert_eq!(remove_stale(&record, &dist, &first).unwrap(), 0);
        let text = fs::read_to_string(&record).unwrap();
        fs::write(&record, format!("{text}\n../outside.txt")).unwrap();
        let gone = remove_stale(&record, &dist, &[PathBuf::from(&b[1].1)]).unwrap();
        assert_eq!(gone, 2);
        assert!(!dist.join("img/old.png").exists() && !dist.join(&a[1].1).exists());
        assert!(dist.join("foreign.txt").exists() && base.join("outside.txt").exists());
        assert!(dist.join(&b[1].1).exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn rustflags_extend_the_list_cargo_reads() {
        let key = |text: &str| rustflags_key(&[text.to_string()]);
        const TARGET: &str = "target.wasm32-unknown-unknown.rustflags";
        assert_eq!(key(""), "build.rustflags");
        assert_eq!(key("[build]\nrustflags = ['--cfg=x']"), "build.rustflags");
        assert_eq!(
            key("[target.wasm32-unknown-unknown]\nrustflags = []"),
            TARGET
        );
        assert_eq!(
            key("[target.'cfg(target_family = \"wasm\")']\nrustflags = []"),
            TARGET
        );
        assert_eq!(key("target.wasm32-unknown-unknown.rustflags = []"), TARGET);
        let other = "[target.wasm32-unknown-unknown]\nrunner = 'x'\n[target.x86_64-pc-windows-msvc]\nrustflags = []";
        assert_eq!(key(other), "build.rustflags");
        assert_eq!(toml_string(r#"C:\a "b""#), r#""C:\\a \"b\"""#);
    }

    #[test]
    fn standalone_workspace_stops_wasm_release_lookup() {
        let base = env::temp_dir().join(format!("lumivy_cli_ws_{}", std::process::id()));
        let child = base.join("examples").join("sub");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&child).unwrap();
        fs::write(
            base.join("Cargo.toml"),
            "[workspace]\n[profile.wasm-release]\nopt-level = \"z\"\n",
        )
        .unwrap();
        let child_manifest = child.join("Cargo.toml");
        fs::write(&child_manifest, "[package]\nname = \"sub\"\n[workspace]\n").unwrap();
        assert!(!has_wasm_release_profile(&child_manifest));
        let _ = fs::remove_dir_all(&base);
    }
}
