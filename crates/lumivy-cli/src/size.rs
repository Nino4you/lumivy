//! Bundle sizes after `lumivy build` and the budgets in
//! `[package.metadata.lumivy.budget]`.

use crate::devconfig::Json;
use crate::gzip::gzip_len;
use crate::report::quote;
use crate::wasm::Breakdown;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

/// Folder under the bundle for chunks loaded on demand.
pub(crate) const CHUNK_DIR: &str = "chunks";

pub(crate) struct FileSize {
    /// Path relative to the bundle folder, with `/`.
    pub(crate) name: String,
    pub(crate) raw: u64,
    pub(crate) gzip: u64,
    /// Loaded with the page, not on demand.
    pub(crate) initial: bool,
}

impl FileSize {
    fn is_chunk(&self) -> bool {
        self.name.starts_with(CHUNK_DIR) && self.name[CHUNK_DIR.len()..].starts_with('/')
    }
}

pub(crate) struct Sizes {
    pub(crate) files: Vec<FileSize>,
    /// Main `_bg.wasm`, relative like [`FileSize::name`].
    pub(crate) main_wasm: String,
}

impl Sizes {
    /// Measures every `.wasm`, `.js` and `.css` file in `dir`.
    pub(crate) fn measure(dir: &Path, main_wasm: &Path) -> Result<Self, String> {
        let mut paths = Vec::new();
        collect(dir, &mut paths)?;
        paths.sort();
        let mut files = Vec::with_capacity(paths.len());
        let mut sources = Vec::new();
        for path in paths {
            let bytes = fs::read(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
            let name = relative(dir, &path);
            let mut file = FileSize {
                name,
                raw: bytes.len() as u64,
                gzip: gzip_len(&bytes),
                initial: false,
            };
            // `wasm-bindgen` also writes snippets that nothing imports.
            file.initial = !file.is_chunk() && !file.name.starts_with("snippets/");
            let is_js = file.name.ends_with("js") && !file.is_chunk();
            sources.push(if is_js { bytes } else { Vec::new() });
            files.push(file);
        }
        mark_imported(&mut files, &sources);
        Ok(Self {
            files,
            main_wasm: relative(dir, main_wasm),
        })
    }

    pub(crate) fn main(&self) -> Option<&FileSize> {
        self.files.iter().find(|f| f.name == self.main_wasm)
    }

    /// `(raw, gzip)` of everything the page loads before any chunk.
    pub(crate) fn initial(&self) -> (u64, u64) {
        self.files
            .iter()
            .filter(|f| f.initial)
            .fold((0, 0), |(r, g), f| (r + f.raw, g + f.gzip))
    }

    pub(crate) fn table(&self) -> String {
        let width = self
            .files
            .iter()
            .map(|f| f.name.len())
            .max()
            .unwrap_or(0)
            .max(9);
        let mut out = format!("{:width$}  {:>10}  {:>10}\n", "file", "raw", "gzip");
        for f in &self.files {
            let lazy = match (f.initial, f.is_chunk()) {
                (true, _) => "",
                (_, true) => "  (on demand)",
                _ => "  (not loaded)",
            };
            let _ = writeln!(
                out,
                "{:width$}  {:>10}  {:>10}{lazy}",
                f.name,
                group(f.raw),
                group(f.gzip)
            );
        }
        let (raw, gzip) = self.initial();
        let _ = write!(
            out,
            "{:width$}  {:>10}  {:>10}",
            "initial",
            group(raw),
            group(gzip)
        );
        out
    }

    pub(crate) fn json(&self) -> String {
        let files = self
            .files
            .iter()
            .map(|f| {
                format!(
                    r#"{{"file":{},"raw":{},"gzip":{},"initial":{}}}"#,
                    quote(&f.name),
                    f.raw,
                    f.gzip,
                    f.initial
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let (raw, gzip) = self.initial();
        format!(r#"{{"files":[{files}],"initial":{{"raw":{raw},"gzip":{gzip}}}}}"#)
    }
}

/// Mark the snippets that a loaded script imports, directly or through others.
fn mark_imported(files: &mut [FileSize], sources: &[Vec<u8>]) {
    let mut queue: Vec<usize> = (0..files.len()).filter(|&i| files[i].initial).collect();
    while let Some(from) = queue.pop() {
        let text = String::from_utf8_lossy(&sources[from]);
        for i in 0..files.len() {
            let name = &files[i].name;
            if files[i].initial || !name.starts_with("snippets/") {
                continue;
            }
            let sibling = name.rsplit_once('/').is_some_and(|(dir, file)| {
                files[from].name.rsplit_once('/').map(|f| f.0) == Some(dir)
                    && text.contains(&format!("./{file}"))
            });
            if sibling || text.contains(name.as_str()) {
                files[i].initial = true;
                queue.push(i);
            }
        }
    }
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("read {}: {e}", dir.display()))?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect(&path, out)?;
        } else if matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("wasm" | "js" | "mjs" | "css")
        ) {
            out.push(path);
        }
    }
    Ok(())
}

fn relative(dir: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(dir).unwrap_or(path);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// `30360` -> `30,360`.
pub(crate) fn group(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Limits from `[package.metadata.lumivy.budget]`, in bytes.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Budget {
    /// Main `_bg.wasm`, raw.
    pub(crate) wasm: Option<u64>,
    /// Main `_bg.wasm`, gzip.
    pub(crate) wasm_gzip: Option<u64>,
    /// Everything loaded with the page, gzip.
    pub(crate) initial_gzip: Option<u64>,
    /// Each chunk loaded on demand, gzip.
    pub(crate) chunk_gzip: Option<u64>,
}

impl Budget {
    pub(crate) fn parse(meta: &Json) -> Result<Self, String> {
        let Json::Obj(fields) = meta else {
            return Err("[package.metadata.lumivy.budget] must be a table".into());
        };
        let mut b = Budget::default();
        for (key, value) in fields {
            let slot = match key.as_str() {
                "wasm" => &mut b.wasm,
                "wasm-gzip" => &mut b.wasm_gzip,
                "initial-gzip" => &mut b.initial_gzip,
                "chunk-gzip" => &mut b.chunk_gzip,
                other => {
                    return Err(format!(
                        "[package.metadata.lumivy.budget]: unknown `{other}` (wasm, wasm-gzip, initial-gzip, chunk-gzip)"
                    ))
                }
            };
            *slot = Some(parse_bytes(value).ok_or_else(|| {
                format!(
                    "budget `{key}`: use bytes (45000) or a string such as \"45 kB\" or \"44 KiB\""
                )
            })?);
        }
        Ok(b)
    }

    pub(crate) fn is_empty(&self) -> bool {
        *self == Budget::default()
    }

    /// One message per exceeded limit.
    pub(crate) fn check(&self, sizes: &Sizes) -> Vec<String> {
        let mut over = Vec::new();
        let mut test = |what: &str, limit: Option<u64>, actual: u64| {
            if let Some(limit) = limit.filter(|&l| actual > l) {
                over.push(format!(
                    "{what} is {} bytes, budget {} (+{})",
                    group(actual),
                    group(limit),
                    group(actual - limit)
                ));
            }
        };
        if let Some(main) = sizes.main() {
            test(&format!("{} raw", main.name), self.wasm, main.raw);
            test(&format!("{} gzip", main.name), self.wasm_gzip, main.gzip);
        }
        test("initial load gzip", self.initial_gzip, sizes.initial().1);
        for f in sizes.files.iter().filter(|f| f.is_chunk()) {
            test(&format!("chunk {} gzip", f.name), self.chunk_gzip, f.gzip);
        }
        over
    }
}

/// `45000`, `"45000"`, `"45000 B"`, `"45 kB"` (1000) or `"44 KiB"` (1024).
fn parse_bytes(value: &Json) -> Option<u64> {
    match value {
        Json::Num(n) if n.fract() == 0.0 && *n >= 0.0 => Some(*n as u64),
        Json::Str(s) => {
            let s = s.trim();
            let split = s
                .find(|c: char| !(c.is_ascii_digit() || c == '.'))
                .unwrap_or(s.len());
            let number: f64 = s[..split].parse().ok()?;
            let unit = match s[split..].trim() {
                "" | "B" => 1.0,
                "kB" | "KB" | "k" => 1000.0,
                "KiB" => 1024.0,
                "MB" => 1_000_000.0,
                "MiB" => 1_048_576.0,
                _ => return None,
            };
            Some((number * unit).round() as u64)
        }
        _ => None,
    }
}

/// Where the code bytes of a `wasm32` build go, before `wasm-bindgen`.
pub(crate) fn breakdown_text(module: &[u8], top: usize) -> Option<String> {
    let b = Breakdown::read(module)?;
    let mut out = format!(
        "before wasm-bindgen: {} bytes, code {} ({} in descriptors that wasm-bindgen removes), data {}\n",
        group(b.total),
        group(b.code),
        group(b.descriptors),
        group(b.data)
    );
    out.push_str("code by crate:\n");
    for (name, len) in b.crates().iter().take(top) {
        let _ = writeln!(out, "  {:>10}  {name}", group(*len));
    }
    out.push_str("largest functions:\n");
    for (name, len) in b.functions.iter().take(top) {
        let short: String = name.chars().take(100).collect();
        let _ = writeln!(out, "  {:>10}  {short}", group(*len));
    }
    Some(out.trim_end().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_digits() {
        assert_eq!(group(0), "0");
        assert_eq!(group(999), "999");
        assert_eq!(group(30_360), "30,360");
        assert_eq!(group(1_234_567), "1,234,567");
    }

    #[test]
    fn parses_budgets() {
        let meta = Json::parse(
            r#"{"wasm":45000,"wasm-gzip":"18 kB","initial-gzip":"20 KiB","chunk-gzip":"8000 B"}"#,
        )
        .unwrap();
        assert_eq!(
            Budget::parse(&meta).unwrap(),
            Budget {
                wasm: Some(45_000),
                wasm_gzip: Some(18_000),
                initial_gzip: Some(20_480),
                chunk_gzip: Some(8_000),
            }
        );
        for bad in [r#"{"wasm":"lots"}"#, r#"{"js":1}"#, r#"{"wasm":-1}"#, "[]"] {
            assert!(Budget::parse(&Json::parse(bad).unwrap()).is_err(), "{bad}");
        }
    }

    #[test]
    fn measures_and_checks_a_bundle() {
        let dir = std::env::temp_dir().join(format!("lumivy_size_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join(CHUNK_DIR)).unwrap();
        fs::write(dir.join("app_bg.wasm"), vec![7u8; 4000]).unwrap();
        fs::write(dir.join("index.html"), "<html></html>").unwrap();
        let snippets = dir.join("snippets/web-1");
        fs::create_dir_all(&snippets).unwrap();
        fs::write(
            dir.join("app.js"),
            "import { a } from './snippets/web-1/inline0.js';",
        )
        .unwrap();
        fs::write(
            snippets.join("inline0.js"),
            "export * from './inline1.js';\n",
        )
        .unwrap();
        fs::write(snippets.join("inline1.js"), "export let a;\n").unwrap();
        fs::write(snippets.join("inline2.js"), "unused").unwrap();
        let noise: Vec<u8> = (0..3000u32).map(|i| (i * 7919 % 251) as u8).collect();
        fs::write(dir.join(CHUNK_DIR).join("chart.wasm"), noise).unwrap();

        let sizes = Sizes::measure(&dir, &dir.join("app_bg.wasm")).unwrap();
        let names: Vec<_> = sizes.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "app.js",
                "app_bg.wasm",
                "chunks/chart.wasm",
                "snippets/web-1/inline0.js",
                "snippets/web-1/inline1.js",
                "snippets/web-1/inline2.js"
            ]
        );
        assert_eq!(sizes.main().unwrap().raw, 4000);
        assert!(sizes.main().unwrap().gzip < 100);
        assert_eq!(sizes.initial().0, 4000 + 48 + 30 + 14);
        assert!(sizes.table().contains("(on demand)"));
        assert_eq!(sizes.table().matches("(not loaded)").count(), 1);
        assert!(Json::parse(&sizes.json()).is_some());

        let budget = Budget {
            wasm: Some(3999),
            wasm_gzip: Some(1000),
            initial_gzip: None,
            chunk_gzip: Some(100),
        };
        let over = budget.check(&sizes);
        assert_eq!(over.len(), 2, "{over:?}");
        assert!(over[0].starts_with("app_bg.wasm raw is 4,000 bytes, budget 3,999 (+1)"));
        assert!(over[1].starts_with("chunk chunks/chart.wasm gzip"));
        let _ = fs::remove_dir_all(&dir);
    }
}
