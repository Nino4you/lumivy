//! Zero-dependency SSR HTTP server + static WASM asset server for `fullstack-app`.
//! The server is native only; the `wasm32` build of this binary is empty.

#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
fn main() {
    server::main();
}

#[cfg(not(target_arch = "wasm32"))]
mod server {
    use lumivy::task::block_on;
    use lumivy::{
        render_page, render_page_to_async_writer, with_ssr_scope, AsyncWrite, StreamOptions,
    };
    use lumivy_fullstack_app::app::{build_app, APP_CSS};
    use lumivy_fullstack_app::guestbook::server_fns;
    use lumivy_fullstack_app::islands::islands_page;
    use std::env;
    use std::fs;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::path::{Component, Path, PathBuf};
    use std::thread;

    fn ssr_data() -> lumivy::SsrData {
        let ssr = lumivy::SsrData::new();
        ssr.insert(
            "api_status",
            "API bereit (per SSR übertragen, 0 Client-Fetches)",
        );
        ssr
    }

    /// Everything in front of the app. `head` holds the tags set by the views.
    fn document_head(head: &str) -> String {
        format!(
            "<!DOCTYPE html><html lang=\"de\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         {head}\
         <style>{APP_CSS}</style></head><body><div id=\"app\">"
        )
    }

    fn document_tail(ssr: &lumivy::SsrData) -> String {
        format!(
            "</div><div id=\"modal-root\"></div>{}\
         <script type=\"module\">import init from \"/lumivy_fullstack_app.js\";init();</script>\
         </body></html>",
            ssr.to_script_tag()
        )
    }

    /// `/islands`: static HTML plus island markers, no SSR data.
    fn islands_document() -> String {
        let page = render_page(islands_page);
        format!(
            "{}{}{}",
            document_head(&page.head),
            page.body,
            document_tail(&lumivy::SsrData::new())
        )
    }

    fn render_document(path: &str) -> String {
        if path == "/islands" {
            return islands_document();
        }
        let ssr = ssr_data();
        let page = render_page(|| {
            lumivy::provide_ssr_data(ssr.clone());
            build_app(path, true).0
        });
        format!(
            "{}{}{}",
            document_head(&page.head),
            page.body,
            document_tail(&ssr)
        )
    }

    /// Blocking socket writes behind the dependency-free `AsyncWrite` trait.
    struct SocketWriter<'a>(&'a mut TcpStream);

    impl AsyncWrite for SocketWriter<'_> {
        type Error = std::io::Error;

        fn poll_write(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
            buf: &[u8],
        ) -> std::task::Poll<Result<usize, Self::Error>> {
            std::task::Poll::Ready(self.get_mut().0.write(buf))
        }

        fn poll_flush(
            self: std::pin::Pin<&mut Self>,
            _cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Result<(), Self::Error>> {
            std::task::Poll::Ready(self.get_mut().0.flush())
        }
    }

    /// Stream the page: shell with fallbacks first, resolved chunks after.
    fn stream_document(mut stream: TcpStream, path: &str) {
        let head = "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\n\
                Cache-Control: no-store\r\nConnection: close\r\n\r\n";
        if stream.write_all(head.as_bytes()).is_err() {
            return;
        }
        let ssr = ssr_data();
        let ok = with_ssr_scope(|| {
            lumivy::provide_ssr_data(ssr.clone());
            let view = build_app(path, true).0;
            let mut writer = SocketWriter(&mut stream);
            block_on(render_page_to_async_writer(
                &view,
                &mut writer,
                StreamOptions::with_client_swap(),
                document_head,
            ))
            .is_ok()
        });
        if ok {
            let _ = stream.write_all(document_tail(&ssr).as_bytes());
            let _ = stream.flush();
        }
    }

    /// Read the request body announced by `Content-Length`.
    fn read_body(stream: &TcpStream, head: &[u8], already: &[u8]) -> Option<String> {
        let text = String::from_utf8_lossy(head);
        let len: usize = text
            .lines()
            .find_map(|l| {
                let (k, v) = l.split_once(':')?;
                k.eq_ignore_ascii_case("content-length")
                    .then(|| v.trim().parse().ok())
                    .flatten()
            })
            .unwrap_or(0);
        if len > 1 << 20 {
            return None;
        }
        let mut body = already.to_vec();
        while body.len() < len {
            let mut chunk = [0u8; 4096];
            let n = (&*stream).read(&mut chunk).ok()?;
            if n == 0 {
                break;
            }
            body.extend_from_slice(&chunk[..n]);
        }
        body.truncate(len);
        String::from_utf8(body).ok()
    }

    fn mime_type(path: &Path) -> &'static str {
        match path.extension().and_then(|e| e.to_str()).unwrap_or("") {
            "wasm" => "application/wasm",
            "js" | "mjs" => "application/javascript; charset=utf-8",
            "css" => "text/css; charset=utf-8",
            "html" => "text/html; charset=utf-8",
            "json" => "application/json; charset=utf-8",
            _ => "application/octet-stream",
        }
    }

    fn safe_rel(clean: &str) -> Option<PathBuf> {
        let mut rel = PathBuf::new();
        for comp in Path::new(clean.trim_start_matches('/')).components() {
            match comp {
                Component::Normal(p) => rel.push(p),
                Component::CurDir => {}
                _ => return None,
            }
        }
        Some(rel)
    }

    fn write_response(mut stream: TcpStream, status: &str, ctype: &str, body: &[u8]) {
        let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
        let _ = stream.write_all(header.as_bytes());
        let _ = stream.write_all(body);
        let _ = stream.flush();
    }

    fn handle_request(stream: TcpStream, dist_dir: &Path) {
        let mut buf = [0u8; 4096];
        let Ok(n) = (&stream).read(&mut buf) else {
            return;
        };
        let req = String::from_utf8_lossy(&buf[..n]);
        let is_post = req.starts_with("POST ");
        let raw_path = req
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .unwrap_or("/");
        let clean = raw_path.split('?').next().unwrap_or("/");

        if is_post && clean.starts_with(lumivy::server::SERVER_FN_PREFIX) {
            let split = buf[..n].windows(4).position(|w| w == b"\r\n\r\n");
            let (head, rest) = match split {
                Some(i) => (&buf[..i], &buf[i + 4..n]),
                None => (&buf[..n], &[][..]),
            };
            let Some(body) = read_body(&stream, head, rest) else {
                write_response(stream, "400 Bad Request", "text/plain", b"bad body");
                return;
            };
            match server_fns().call(clean, body) {
                Some(reply) => {
                    let json = block_on(reply);
                    write_response(stream, "200 OK", "application/json", json.as_bytes());
                }
                None => write_response(stream, "404 Not Found", "text/plain", b"no such function"),
            }
            return;
        }

        if clean == "/api/notes" {
            let json = br#"[{"id":1,"text":"SSR Note"},{"id":2,"text":"Hydrated Note"}]"#;
            write_response(stream, "200 OK", "application/json; charset=utf-8", json);
            return;
        }

        if clean.contains('.') {
            if let Some(rel) = safe_rel(clean) {
                let file_path = dist_dir.join(rel);
                if let Ok(bytes) = fs::read(&file_path) {
                    write_response(stream, "200 OK", mime_type(&file_path), &bytes);
                    return;
                }
            }
            write_response(stream, "404 Not Found", "text/plain", b"asset not found");
            return;
        }

        if clean == "/islands" {
            let html = islands_document();
            write_response(
                stream,
                "200 OK",
                "text/html; charset=utf-8",
                html.as_bytes(),
            );
            return;
        }

        stream_document(stream, clean);
    }

    pub fn main() {
        let args: Vec<String> = env::args().skip(1).collect();
        if args.first().map(String::as_str) == Some("--print-ssr") {
            let path = args.get(1).map(String::as_str).unwrap_or("/");
            println!("{}", render_document(path));
            return;
        }

        let port: u16 = args
            .windows(2)
            .find(|w| w[0] == "--port")
            .and_then(|w| w[1].parse().ok())
            .unwrap_or(8090);
        let dist_dir = args
            .windows(2)
            .find(|w| w[0] == "--dist")
            .map(|w| PathBuf::from(&w[1]))
            .unwrap_or_else(|| {
                PathBuf::from("examples/fullstack-app/target/dist-lumivy_fullstack_app")
            });

        let addr = format!("127.0.0.1:{port}");
        let listener = TcpListener::bind(&addr).expect("bind SSR server");
        println!(
            "Lumivy fullstack SSR server listening on http://{}",
            listener.local_addr().unwrap()
        );
        for stream in listener.incoming().flatten() {
            let dist = dist_dir.clone();
            thread::spawn(move || handle_request(stream, &dist));
        }
    }
}
