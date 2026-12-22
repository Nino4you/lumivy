use crate::args::BuildOpts;
use crate::bundle::{
    build_server_bin, build_watched, copy_static_assets, dist_dir_for, is_asset, resolve_manifest,
    BuildFailure,
};
use crate::devconfig::{DevConfig, DevFlags, Proxy};
use crate::devserver::{pipe_head_with_snippet, AppServer};
use crate::hot::{self, Overrides, Snapshot};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

/// Thread-safe reload sequence broadcaster for SSE clients and polling fallback.
/// Each bump is a full reload, a stylesheet-only refresh or a build error.
struct ReloadBus {
    state: Mutex<BusState>,
    cv: Condvar,
}

struct BusState {
    /// Bumped on every event.
    ver: u64,
    /// Last version that needs a full reload.
    reload_ver: u64,
    /// Last version with a successful build (polling fallback).
    ok_ver: u64,
    /// Overlay text while the latest build failed.
    error: Option<Arc<str>>,
}

impl ReloadBus {
    fn new(initial: u64) -> Self {
        Self {
            state: Mutex::new(BusState {
                ver: initial,
                reload_ver: initial,
                ok_ver: initial,
                error: None,
            }),
            cv: Condvar::new(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BusState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn current(&self) -> u64 {
        self.lock().ver
    }

    fn current_ok(&self) -> u64 {
        self.lock().ok_ver
    }

    fn error(&self) -> Option<Arc<str>> {
        self.lock().error.clone()
    }

    /// A successful build: clears the error overlay.
    fn bump_kind(&self, css_only: bool) -> u64 {
        let mut g = self.lock();
        g.ver = g.ver.wrapping_add(1);
        if !css_only {
            g.reload_ver = g.ver;
        }
        g.ok_ver = g.ver;
        g.error = None;
        let v = g.ver;
        self.cv.notify_all();
        v
    }

    /// A failed build: shows `text` in the error overlay.
    fn fail(&self, text: &str) -> u64 {
        let mut g = self.lock();
        g.ver = g.ver.wrapping_add(1);
        g.error = Some(Arc::from(text));
        let v = g.ver;
        self.cv.notify_all();
        v
    }

    /// `true` if any bump after `seen` needs a full reload.
    fn needs_reload_since(&self, seen: u64) -> bool {
        self.lock().reload_ver > seen
    }

    fn wait_change(&self, last: u64, timeout: Duration) -> Option<u64> {
        let mut guard = self.lock();
        let deadline = Instant::now() + timeout;
        while guard.ver == last {
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            let (next_guard, res) = self
                .cv
                .wait_timeout(guard, deadline - now)
                .unwrap_or_else(|e| e.into_inner());
            guard = next_guard;
            if res.timed_out() && guard.ver == last {
                return None;
            }
        }
        Some(guard.ver)
    }
}

/// Largest compiler output sent to the overlay.
const OVERLAY_MAX: usize = 16 * 1024;

/// Overlay text for a failed build: the compiler output from its first
/// `error` line on (warnings before it are noise here), capped in size.
fn overlay_text(message: &str, output: &str) -> String {
    let start = output
        .lines()
        .scan(0, |pos, line| {
            let at = *pos;
            *pos += line.len() + 1;
            Some((at, line))
        })
        .find(|(_, l)| l.starts_with("error"))
        .map_or(0, |(at, _)| at);
    let body = output[start..].trim_end();
    if body.is_empty() {
        return message.to_string();
    }
    if body.len() <= OVERLAY_MAX {
        return body.to_string();
    }
    let mut cut = OVERLAY_MAX;
    while !body.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}\n...", &body[..cut])
}

/// SSE frame whose data may span lines.
fn sse_event(kind: &str, data: &str) -> String {
    let mut msg = format!("event: {kind}\n");
    for line in data.lines() {
        msg.push_str("data: ");
        msg.push_str(line);
        msg.push('\n');
    }
    if data.is_empty() {
        msg.push_str("data:\n");
    }
    msg.push('\n');
    msg
}

/// `true` when every changed watched file is a stylesheet.
fn only_css_changed(
    prev: &BTreeMap<PathBuf, SystemTime>,
    cur: &BTreeMap<PathBuf, SystemTime>,
) -> bool {
    let is_css = |p: &PathBuf| {
        p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("css"))
    };
    let mut any = false;
    for (p, t) in cur {
        if prev.get(p) != Some(t) {
            any = true;
            if !is_css(p) {
                return false;
            }
        }
    }
    for p in prev.keys() {
        if !cur.contains_key(p) {
            any = true;
            if !is_css(p) {
                return false;
            }
        }
    }
    any
}

const LIVE_RELOAD_SNIPPET: &str = r#"<script>
(function(){
  window.$lumivyHot = true;
  var S = null;
  try { S = window.sessionStorage; } catch (e) {}
  if (S) {
    try {
      if (S.getItem('lumivy:hot') !== '1') {
        for (var i = S.length - 1; i >= 0; i--) {
          var k = S.key(i);
          if (k && k.indexOf('lumivy:hot:') === 0) S.removeItem(k);
        }
      }
      S.removeItem('lumivy:hot');
    } catch (e) {}
  }
  function reload(){
    try { if (S) S.setItem('lumivy:hot', '1'); } catch (e) {}
    location.reload();
  }
  function css(){
    var l = document.querySelectorAll('link[rel="stylesheet"]');
    for (var i = 0; i < l.length; i++) {
      var h = l[i].getAttribute('href').replace(/[?&]lumivy-css=\d+$/, '');
      l[i].setAttribute('href', h + (h.indexOf('?') < 0 ? '?' : '&') + 'lumivy-css=' + Date.now());
    }
  }
  var ov = null;
  function hide(){ if (ov) { ov.remove(); ov = null; } }
  function show(t){
    if (!document.body) {
      document.addEventListener('DOMContentLoaded', function(){ show(t); });
      return;
    }
    hide();
    ov = document.createElement('div');
    ov.id = 'lumivy-build-error';
    ov.setAttribute('role', 'alert');
    ov.style.cssText = 'position:fixed;inset:0;z-index:2147483647;overflow:auto;padding:24px;background:rgba(16,16,16,.95);color:#eee;font:13px/1.5 ui-monospace,Menlo,Consolas,monospace';
    var h = document.createElement('p');
    h.style.cssText = 'margin:0 0 12px;font-weight:700;color:#ff8080';
    h.textContent = 'lumivy dev: build failed. Save a fix and the page updates. Esc hides this.';
    var pre = document.createElement('pre');
    pre.style.cssText = 'margin:0;white-space:pre-wrap';
    pre.textContent = t;
    ov.appendChild(h);
    ov.appendChild(pre);
    document.body.appendChild(ov);
  }
  document.addEventListener('keydown', function(e){ if (e.key === 'Escape') hide(); });
  if (typeof EventSource !== 'undefined') {
    var es = new EventSource('/__lumivy_events');
    es.addEventListener('reload', reload);
    es.addEventListener('css', function(){ hide(); css(); });
    es.addEventListener('build-error', function(e){ show(e.data); });
    return;
  }
  var ver = null;
  setInterval(function(){
    fetch('/__lumivy_version', {cache:'no-store'})
      .then(function(r){ return r.text(); })
      .then(function(v){
        if (ver === null) { ver = v; }
        else if (v !== ver) { reload(); }
      })
      .catch(function(){});
  }, 700);
})();
</script>"#;

pub(crate) fn inject_live_reload(html: &str) -> String {
    if let Some(pos) = html.rfind("</body>") {
        let mut out = String::with_capacity(html.len() + LIVE_RELOAD_SNIPPET.len());
        out.push_str(&html[..pos]);
        out.push_str(LIVE_RELOAD_SNIPPET);
        out.push_str(&html[pos..]);
        out
    } else {
        format!("{html}\n{LIVE_RELOAD_SNIPPET}")
    }
}

fn scan_mtimes(roots: &[PathBuf], output: &Path) -> Mtimes {
    let mut map = BTreeMap::new();
    let public = roots[0].join("public");
    let mut stack: Vec<PathBuf> = roots.iter().filter(|p| p.exists()).cloned().collect();
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p == output || p.is_symlink() {
                continue;
            }
            if p.is_dir() {
                let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if !matches!(name, "target" | ".git" | "node_modules") {
                    stack.push(p);
                }
            } else if matches!(
                p.extension().and_then(|e| e.to_str()),
                Some("rs" | "toml" | "html")
            ) || is_asset(&p)
                || p.starts_with(&public)
            {
                if let Ok(mtime) = entry.metadata().and_then(|m| m.modified()) {
                    map.insert(p, mtime);
                }
            }
        }
    }
    map
}

fn mime_type(path: &Path) -> &'static str {
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    match ext.to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "application/javascript; charset=utf-8",
        "wasm" => "application/wasm",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json; charset=utf-8",
        "webmanifest" => "application/manifest+json",
        "txt" | "md" => "text/plain; charset=utf-8",
        "xml" => "text/xml; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// Decodes `%XX`. `None` for text that is not UTF-8 or has a NUL.
fn percent_decode(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%')
            .then(|| s.get(i + 1..i + 3))
            .flatten()
            .filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(bytes[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).ok().filter(|s| !s.contains('\0'))
}

fn safe_rel_path(url_path: &str) -> Option<PathBuf> {
    let clean = url_path.split('?').next().unwrap_or(url_path);
    let decoded = percent_decode(clean)?;
    let trimmed = decoded.trim_start_matches('/');
    let mut rel = PathBuf::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(p) => rel.push(p),
            Component::CurDir => {}
            _ => return None,
        }
    }
    Some(rel)
}

fn write_http_response(
    mut stream: TcpStream,
    status: &str,
    content_type: &str,
    extra: &[(String, String)],
    body: &[u8],
) -> std::io::Result<()> {
    let mut header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    for (name, value) in extra {
        header.push_str(name);
        header.push_str(": ");
        header.push_str(value);
        header.push_str("\r\n");
    }
    header.push_str("\r\n");
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

/// Largest request head read before routing.
const HEAD_MAX: usize = 64 * 1024;

/// Reads until the end of the request head (or `HEAD_MAX`). Returns every
/// byte read, which may include the start of the body.
fn read_head(stream: &TcpStream) -> Option<Vec<u8>> {
    let mut buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 4096];
    loop {
        let n = (&*stream).read(&mut chunk).ok()?;
        if n == 0 {
            return (!buf.is_empty()).then_some(buf);
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() >= HEAD_MAX {
            return Some(buf);
        }
    }
}

/// Rewrites the request head for `proxy`: target path, `Host`, and
/// `Connection: close` unless the client asks for an upgrade (WebSocket).
fn proxy_head(head: &str, path: &str, proxy: &Proxy) -> String {
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or_default();
    let mut parts = first.splitn(3, ' ');
    let method = parts.next().unwrap_or("GET");
    let _ = parts.next();
    let version = parts.next().unwrap_or("HTTP/1.1");
    let mut out = format!("{method} {}{path} {version}\r\n", proxy.base);
    let mut upgrade = false;
    let mut rest = Vec::new();
    for line in lines {
        if line.is_empty() {
            break;
        }
        let name = line.split(':').next().unwrap_or_default().trim();
        if name.eq_ignore_ascii_case("upgrade") {
            upgrade = true;
        }
        if name.eq_ignore_ascii_case("host") || name.eq_ignore_ascii_case("connection") {
            if name.eq_ignore_ascii_case("connection")
                && line.to_ascii_lowercase().contains("upgrade")
            {
                rest.push(line);
            }
            continue;
        }
        rest.push(line);
    }
    out.push_str(&format!("Host: {}\r\n", proxy.authority));
    for line in rest {
        out.push_str(line);
        out.push_str("\r\n");
    }
    if !upgrade {
        out.push_str("Connection: close\r\n");
    }
    out.push_str("\r\n");
    out
}

/// Forwards the request to `proxy` and pipes bytes both ways until one side
/// closes. `buf` is everything read from the client so far.
fn forward(
    client: TcpStream,
    buf: &[u8],
    path: &str,
    proxy: &Proxy,
    headers: &[(String, String)],
    inject: bool,
) {
    let split = buf
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map_or(buf.len(), |p| p + 4);
    let head = String::from_utf8_lossy(&buf[..split]);
    let mut upstream = match TcpStream::connect(&proxy.authority) {
        Ok(s) => s,
        Err(e) => {
            eprintln!(
                "[lumivy] proxy {} -> {}: {e}",
                proxy.prefix, proxy.authority
            );
            let msg = format!(
                "lumivy dev: proxy target {} unreachable: {e}",
                proxy.authority
            );
            let _ = write_http_response(
                client,
                "502 Bad Gateway",
                "text/plain; charset=utf-8",
                headers,
                msg.as_bytes(),
            );
            return;
        }
    };
    let out = proxy_head(&head, path, proxy);
    if upstream.write_all(out.as_bytes()).is_err() || upstream.write_all(&buf[split..]).is_err() {
        return;
    }
    let (Ok(mut up_read), Ok(mut client_read)) = (upstream.try_clone(), client.try_clone()) else {
        return;
    };
    let mut client_write = client;
    thread::spawn(move || {
        let _ = std::io::copy(&mut client_read, &mut upstream);
        let _ = upstream.shutdown(std::net::Shutdown::Write);
    });
    if inject
        && pipe_head_with_snippet(&mut up_read, &mut client_write, LIVE_RELOAD_SNIPPET).is_err()
    {
        return;
    }
    let _ = std::io::copy(&mut up_read, &mut client_write);
    let _ = client_write.shutdown(std::net::Shutdown::Both);
}

fn serve_sse_events(mut stream: TcpStream, bus: &ReloadBus) {
    let mut ver = bus.current();
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\nConnection: keep-alive\r\n\r\nevent: init\ndata: {ver}\n\n"
    );
    if stream.write_all(head.as_bytes()).is_err() || stream.flush().is_err() {
        return;
    }
    if let Some(err) = bus.error() {
        let msg = sse_event("build-error", &err);
        if stream.write_all(msg.as_bytes()).is_err() || stream.flush().is_err() {
            return;
        }
    }
    loop {
        match bus.wait_change(ver, Duration::from_secs(20)) {
            Some(next) => {
                let msg = if let Some(err) = bus.error() {
                    sse_event("build-error", &err)
                } else if bus.needs_reload_since(ver) {
                    sse_event("reload", &next.to_string())
                } else {
                    sse_event("css", &next.to_string())
                };
                ver = next;
                if stream.write_all(msg.as_bytes()).is_err() || stream.flush().is_err() {
                    break;
                }
            }
            None => {
                if stream.write_all(b": ping\n\n").is_err() || stream.flush().is_err() {
                    break;
                }
            }
        }
    }
}

/// What every request handler needs.
struct Server {
    dist_dir: PathBuf,
    bus: Arc<ReloadBus>,
    cfg: DevConfig,
    /// Fullstack mode: port of the app server while it runs.
    upstream: Arc<Mutex<Option<u16>>>,
    /// `<script>` with the current template overrides, added to pages.
    templates: Arc<Mutex<String>>,
}

fn handle_client(stream: TcpStream, srv: &Server) {
    let Some(buf) = read_head(&stream) else {
        return;
    };
    let req = String::from_utf8_lossy(&buf);
    let raw_path = req
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .unwrap_or("/")
        .to_string();
    let clean = raw_path.split('?').next().unwrap_or("/");
    let headers = &srv.cfg.headers;

    if clean == "/__lumivy_events" {
        serve_sse_events(stream, &srv.bus);
        return;
    }

    if clean == "/__lumivy_version" {
        let v = srv.bus.current_ok().to_string();
        let _ = write_http_response(
            stream,
            "200 OK",
            "text/plain; charset=ascii",
            headers,
            v.as_bytes(),
        );
        return;
    }

    if let Some(proxy) = srv.cfg.proxy_for(&raw_path) {
        forward(stream, &buf, &raw_path, proxy, headers, false);
        return;
    }

    let Some(rel) = safe_rel_path(clean) else {
        let _ = write_http_response(
            stream,
            "400 Bad Request",
            "text/plain",
            headers,
            b"bad path",
        );
        return;
    };

    let dist_dir = &srv.dist_dir;
    if srv.cfg.server.is_some() {
        // Built files come from dist; pages and APIs from the app server.
        let file = dist_dir.join(&rel);
        let is_file =
            !rel.as_os_str().is_empty() && rel != Path::new("index.html") && file.is_file();
        if !is_file {
            let port = *srv.upstream.lock().unwrap_or_else(|e| e.into_inner());
            match port {
                Some(port) => {
                    let app = Proxy {
                        prefix: String::new(),
                        authority: format!("127.0.0.1:{port}"),
                        base: String::new(),
                    };
                    forward(stream, &buf, &raw_path, &app, headers, true);
                }
                None => {
                    // Server not up yet (building or failed): the shell shows the overlay.
                    let page = inject_live_reload(FALLBACK_INDEX);
                    let _ = write_http_response(
                        stream,
                        "200 OK",
                        "text/html; charset=utf-8",
                        headers,
                        page.as_bytes(),
                    );
                }
            }
            return;
        }
    }
    let mut target = if clean == "/" || rel.as_os_str().is_empty() {
        dist_dir.join("index.html")
    } else {
        dist_dir.join(&rel)
    };

    if !target.exists() && !clean.contains('.') {
        target = dist_dir.join("index.html");
    }

    match fs::read(&target) {
        Ok(mut bytes) => {
            if target.extension().and_then(|e| e.to_str()) == Some("html") {
                let script = srv.templates.lock().unwrap_or_else(|e| e.into_inner());
                if !script.is_empty() {
                    bytes = hot::insert_script(&bytes, &script);
                }
            }
            let _ = write_http_response(stream, "200 OK", mime_type(&target), headers, &bytes);
        }
        Err(_) => {
            let _ =
                write_http_response(stream, "404 Not Found", "text/plain", headers, b"not found");
        }
    }
}

/// Opens `url` in the default browser; failures only log.
fn open_browser(url: &str) {
    let mut cmd = if cfg!(target_os = "macos") {
        Command::new("open")
    } else if cfg!(windows) {
        let mut c = Command::new("cmd");
        c.args(["/C", "start", ""]);
        c
    } else {
        Command::new("xdg-open")
    };
    let res = cmd
        .arg(url)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    if let Err(e) = res {
        eprintln!("[lumivy] could not open a browser: {e}");
    }
}

/// How often the watcher scans for changes.
const POLL: Duration = Duration::from_millis(200);
/// Quiet time before a burst of saves counts as settled.
const SETTLE: Duration = Duration::from_millis(50);

/// Rescans until two scans `SETTLE` apart agree, so one save of several
/// files (or an editor's write-then-rename) starts a single build.
fn settle(roots: &[PathBuf], ignore: &Path, mut cur: Mtimes) -> Mtimes {
    for _ in 0..10 {
        thread::sleep(SETTLE);
        let next = scan_mtimes(roots, ignore);
        if next == cur {
            break;
        }
        cur = next;
    }
    cur
}

type Mtimes = BTreeMap<PathBuf, SystemTime>;

/// Shell page served until the first build succeeds, so the overlay can show.
const FALLBACK_INDEX: &str = "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>lumivy dev</title></head><body></body></html>";

pub(crate) fn cmd_dev(opts: BuildOpts, flags: DevFlags) -> Result<(), String> {
    let manifest = resolve_manifest(&opts)?;
    let cfg = DevConfig::load(&manifest, &flags)?;
    let bus = Arc::new(ReloadBus::new(1));
    // Fullstack mode adds the snippet to every page it passes on.
    let snippet = cfg.server.is_none();
    let first = build_watched(&opts, &manifest, snippet, Some(&mut || false));
    let dist_dir = match first {
        Ok(bundle) => bundle.dir,
        Err(BuildFailure::Superseded) => unreachable!("first build is never stale"),
        Err(BuildFailure::Failed { message, output }) => {
            let e = overlay_text(&message, &output);
            // Keep serving: the overlay shows the error until a fix builds.
            eprintln!("[lumivy] build error: {message}");
            let dir = dist_dir_for(&opts, &manifest)?;
            fs::create_dir_all(&dir).map_err(|e| format!("create dist dir: {e}"))?;
            let index = dir.join("index.html");
            if !index.exists() {
                fs::write(&index, inject_live_reload(FALLBACK_INDEX))
                    .map_err(|e| format!("write dist index.html: {e}"))?;
            }
            bus.fail(&e);
            dir
        }
    }
    .canonicalize()
    .map_err(|e| format!("resolve output directory: {e}"))?;

    let app_dir = manifest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    let mut watch_roots = vec![app_dir
        .canonicalize()
        .map_err(|e| format!("resolve app directory: {e}"))?];
    let crates_dir = PathBuf::from("crates");
    if let Ok(crates_dir) = crates_dir.canonicalize() {
        if !crates_dir.starts_with(&watch_roots[0]) {
            watch_roots.push(crates_dir);
        }
    }

    let upstream = Arc::new(Mutex::new(None));
    let templates = Arc::new(Mutex::new(String::new()));
    let first_ok = bus.error().is_none();
    // Template hot reload needs the page from dist; fullstack pages come
    // from the app server (and hydrate), so they always rebuild.
    let hot = if cfg.server.is_none() {
        hot::workspace_root(&manifest).map(|key_root| HotTemplates {
            snapshot: first_ok.then(|| Snapshot::take(&watch_roots[..1], &key_root)),
            key_root,
            overrides: Overrides::new(),
            script: Arc::clone(&templates),
        })
    } else {
        None
    };
    let watch = Watch {
        opts,
        manifest,
        prev: scan_mtimes(&watch_roots, &dist_dir),
        roots: watch_roots,
        dist_dir: dist_dir.clone(),
        bus: Arc::clone(&bus),
        app: cfg.server.clone().map(AppServer::new),
        upstream: Arc::clone(&upstream),
        hot,
    };
    thread::spawn(move || watch.run(first_ok));

    let addr = if cfg.host.contains(':') && !cfg.host.starts_with('[') {
        format!("[{}]:{}", cfg.host, cfg.port)
    } else {
        format!("{}:{}", cfg.host, cfg.port)
    };
    let listener = TcpListener::bind(&addr).map_err(|e| format!("failed to bind {addr}: {e}"))?;
    let bound = listener
        .local_addr()
        .map_err(|e| format!("read server address: {e}"))?;
    let local = if bound.ip().is_unspecified() {
        format!("http://localhost:{}", bound.port())
    } else {
        format!("http://{bound}")
    };
    println!("[lumivy] serving {local}");
    if bound.ip().is_unspecified() {
        println!("[lumivy] listening on all interfaces ({bound}); reachable from your network");
    }
    for p in &cfg.proxies {
        println!(
            "[lumivy] proxy {} -> http://{}{}",
            p.prefix, p.authority, p.base
        );
    }
    if cfg.open {
        open_browser(&local);
    }

    let srv = Arc::new(Server {
        dist_dir,
        bus,
        cfg,
        upstream,
        templates,
    });
    for stream in listener.incoming().flatten() {
        let srv = Arc::clone(&srv);
        thread::spawn(move || handle_client(stream, &srv));
    }
    Ok(())
}

/// File watcher and rebuild state, owned by the watcher thread.
struct Watch {
    opts: BuildOpts,
    manifest: PathBuf,
    roots: Vec<PathBuf>,
    dist_dir: PathBuf,
    prev: Mtimes,
    bus: Arc<ReloadBus>,
    /// Fullstack mode: the app's server process.
    app: Option<AppServer>,
    /// Port of the running app server.
    upstream: Arc<Mutex<Option<u16>>>,
    /// Template hot reload state; `None` in fullstack mode.
    hot: Option<HotTemplates>,
}

/// Template hot reload: the app's Rust files as built and the overrides
/// served since.
struct HotTemplates {
    /// `None` until a build succeeds.
    snapshot: Option<Snapshot>,
    key_root: PathBuf,
    overrides: Overrides,
    script: Arc<Mutex<String>>,
}

impl HotTemplates {
    /// Applies a change that touches only template markup; `false` when it
    /// needs a build.
    fn try_patch(&mut self, changed: &[PathBuf]) -> bool {
        let Some(snapshot) = &self.snapshot else {
            return false;
        };
        if snapshot.patch(changed, &mut self.overrides).is_none() {
            return false;
        }
        self.publish();
        true
    }

    /// After a good build: the built files are the new base.
    fn rebase(&mut self, app_dir: &Path) {
        self.snapshot = Some(Snapshot::take(&[app_dir.to_path_buf()], &self.key_root));
        self.overrides.clear();
        self.publish();
    }

    fn publish(&self) {
        *self.script.lock().unwrap_or_else(|e| e.into_inner()) =
            hot::overrides_script(&self.overrides);
    }
}

/// Result of one build attempt.
enum Step {
    Done,
    Superseded(Option<Mtimes>),
    Failed(String),
}

impl Watch {
    fn scan(&self) -> Mtimes {
        scan_mtimes(&self.roots, &self.dist_dir)
    }

    /// Watches and rebuilds on change. A change during a build stops it and
    /// starts over; stylesheet-only changes skip cargo and just copy assets.
    fn run(mut self, first_ok: bool) {
        // A failed first build served a shell page, so the next success must reload.
        let mut css_only = first_ok;
        if first_ok && self.app.is_some() {
            self.rebuild(true, &mut css_only);
        }
        loop {
            thread::sleep(POLL);
            let cur = self.scan();
            if cur == self.prev {
                continue;
            }
            let cur = settle(&self.roots, &self.dist_dir, cur);
            let changed = hot::changed_paths(&self.prev, &cur);
            css_only &= only_css_changed(&self.prev, &cur);
            self.prev = cur;

            if !css_only && self.bus.error().is_none() {
                let started = Instant::now();
                if let Some(hot) = self.hot.as_mut() {
                    if hot.try_patch(&changed) {
                        eprintln!(
                            "[lumivy] templates updated in {} ms (no cargo build)",
                            started.elapsed().as_millis()
                        );
                        self.bus.bump_kind(false);
                        css_only = true;
                        continue;
                    }
                }
            }

            if css_only && self.bus.error().is_none() {
                match copy_static_assets(&self.roots[0], &self.dist_dir) {
                    Ok(_) => {
                        eprintln!("[lumivy] stylesheets updated");
                        self.bus.bump_kind(true);
                    }
                    Err(e) => {
                        eprintln!("[lumivy] copy error: {e}");
                        self.bus.fail(&e);
                    }
                }
                continue;
            }
            self.rebuild(false, &mut css_only);
        }
    }

    /// Builds until a build finishes on the current files, then reloads or
    /// shows the error. `server_only` skips the client build once.
    fn rebuild(&mut self, mut server_only: bool, css_only: &mut bool) {
        loop {
            let step = if server_only {
                self.build_server()
            } else {
                match self.build_client() {
                    Step::Done if self.app.is_some() => self.build_server(),
                    other => other,
                }
            };
            server_only = false;
            match step {
                Step::Done => {
                    if let Some(hot) = self.hot.as_mut() {
                        hot.rebase(&self.roots[0]);
                    }
                    // A save after the last stale check is not in the build:
                    // drop the base, so the next change builds.
                    if self.hot.is_some() && self.scan() != self.prev {
                        if let Some(hot) = self.hot.as_mut() {
                            hot.snapshot = None;
                        }
                    }
                    self.bus.bump_kind(*css_only);
                    *css_only = true;
                    return;
                }
                Step::Superseded(newer) => {
                    eprintln!("[lumivy] newer change, restarting build");
                    let next = newer.unwrap_or_else(|| self.scan());
                    let next = settle(&self.roots, &self.dist_dir, next);
                    *css_only &= only_css_changed(&self.prev, &next);
                    self.prev = next;
                }
                Step::Failed(text) => {
                    self.bus.fail(&text);
                    return;
                }
            }
        }
    }

    /// Runs `build` with a stale check that rescans every `POLL`.
    fn watched<T>(
        &self,
        build: impl FnOnce(&mut dyn FnMut() -> bool) -> Result<T, BuildFailure>,
    ) -> Result<T, Step> {
        let mut newer: Option<Mtimes> = None;
        let mut last_check = Instant::now();
        let mut stale = || {
            if last_check.elapsed() < POLL {
                return false;
            }
            last_check = Instant::now();
            let now = self.scan();
            if now == self.prev {
                return false;
            }
            newer = Some(now);
            true
        };
        let res = build(&mut stale);
        match res {
            Ok(v) => Ok(v),
            Err(BuildFailure::Superseded) => Err(Step::Superseded(newer)),
            Err(BuildFailure::Failed { message, output }) => {
                eprintln!("[lumivy] rebuild error: {message}");
                Err(Step::Failed(overlay_text(&message, &output)))
            }
        }
    }

    fn build_client(&self) -> Step {
        let snippet = self.app.is_none();
        match self.watched(|stale| build_watched(&self.opts, &self.manifest, snippet, Some(stale)))
        {
            Ok(_) => Step::Done,
            Err(step) => step,
        }
    }

    fn build_server(&mut self) -> Step {
        let Some(bin) = self.app.as_ref().map(|a| a.bin().to_string()) else {
            return Step::Done;
        };
        let exe = match self.watched(|stale| build_server_bin(&self.manifest, &bin, stale)) {
            Ok(exe) => exe,
            Err(step) => return step,
        };
        set_upstream(&self.upstream, None);
        let Some(app) = self.app.as_mut() else {
            return Step::Done;
        };
        match app.restart(&exe, &self.dist_dir) {
            Ok(port) => {
                set_upstream(&self.upstream, Some(port));
                Step::Done
            }
            Err(e) => {
                eprintln!("[lumivy] {e}");
                Step::Failed(e)
            }
        }
    }
}

fn set_upstream(slot: &Mutex<Option<u16>>, port: Option<u16>) {
    *slot.lock().unwrap_or_else(|e| e.into_inner()) = port;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mime_and_live_reload_injection() {
        assert_eq!(mime_type(Path::new("app_bg.wasm")), "application/wasm");
        assert_eq!(
            mime_type(Path::new("app.js")),
            "application/javascript; charset=utf-8"
        );
        let injected = inject_live_reload("<html><body><div id=\"app\"></div></body></html>");
        assert!(injected.contains("/__lumivy_events"));
        assert!(injected.contains("/__lumivy_version"));
        assert!(safe_rel_path("/../secret").is_none());
        assert_eq!(safe_rel_path("/app.js"), Some(PathBuf::from("app.js")));
        assert_eq!(
            safe_rel_path("/my%20photo%C3%A4.JPG?x=%2F"),
            Some(PathBuf::from("my photo\u{e4}.JPG"))
        );
        assert_eq!(safe_rel_path("/100%"), Some(PathBuf::from("100%")));
        assert!(safe_rel_path("/%2e%2e/secret").is_none());
        assert!(safe_rel_path("/a%00b").is_none());
        assert_eq!(mime_type(Path::new("a.JPG")), "image/jpeg");
        assert_eq!(mime_type(Path::new("a.woff2")), "font/woff2");
    }

    #[test]
    fn reload_bus_wakes_waiter_on_bump() {
        let bus = Arc::new(ReloadBus::new(1));
        let bus_c = Arc::clone(&bus);
        let handle = thread::spawn(move || bus_c.wait_change(1, Duration::from_secs(2)));
        thread::sleep(Duration::from_millis(20));
        let next = bus.bump_kind(false);
        assert_eq!(next, 2);
        assert_eq!(handle.join().unwrap(), Some(2));
    }

    #[test]
    fn css_changes_refresh_styles_without_reload() {
        let t0 = SystemTime::UNIX_EPOCH;
        let t1 = t0 + Duration::from_secs(1);
        let prev = BTreeMap::from([
            (PathBuf::from("style.css"), t0),
            (PathBuf::from("src/lib.rs"), t0),
        ]);
        let mut cur = prev.clone();
        assert!(!only_css_changed(&prev, &cur), "nothing changed");
        cur.insert(PathBuf::from("style.css"), t1);
        assert!(only_css_changed(&prev, &cur));
        cur.insert(PathBuf::from("src/lib.rs"), t1);
        assert!(!only_css_changed(&prev, &cur));

        let bus = ReloadBus::new(1);
        bus.bump_kind(true);
        assert!(!bus.needs_reload_since(1));
        bus.bump_kind(false);
        bus.bump_kind(true);
        assert!(bus.needs_reload_since(2), "a reload between wins");
        assert!(!bus.needs_reload_since(3));

        let html = inject_live_reload("<body></body>");
        assert!(html.contains("$lumivyHot") && html.contains("addEventListener('css'"));
    }

    #[test]
    fn build_errors_reach_the_overlay_and_clear_on_success() {
        let bus = ReloadBus::new(1);
        assert!(bus.error().is_none());
        bus.fail("error[E0308]: mismatched types");
        assert_eq!(bus.current(), 2);
        assert_eq!(bus.current_ok(), 1, "polling clients keep the page");
        assert!(bus.error().is_some());
        assert!(!bus.needs_reload_since(1));
        bus.bump_kind(false);
        assert!(bus.error().is_none());
        assert_eq!(bus.current_ok(), 3);
        assert!(bus.needs_reload_since(2));

        let out = "   Compiling app v0.1.0\nwarning: unused\nerror[E0425]: cannot find value `x`\n --> src/lib.rs:3:5\n\nerror: could not compile `app`\n";
        let text = overlay_text("cargo build failed", out);
        assert!(text.starts_with("error[E0425]"));
        assert!(text.contains("src/lib.rs:3:5") && !text.contains("warning"));
        assert_eq!(
            overlay_text("wasm-bindgen failed", ""),
            "wasm-bindgen failed"
        );
        let long = format!("error: {}", "\u{e4}".repeat(OVERLAY_MAX));
        assert!(overlay_text("x", &long).len() <= OVERLAY_MAX + 4);

        assert_eq!(
            sse_event("build-error", "a\nb"),
            "event: build-error\ndata: a\ndata: b\n\n"
        );
        assert_eq!(sse_event("reload", "7"), "event: reload\ndata: 7\n\n");
        let html = inject_live_reload("<body></body>");
        assert!(html.contains("addEventListener('build-error'"));
    }
}
