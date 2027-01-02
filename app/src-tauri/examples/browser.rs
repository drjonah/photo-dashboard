//! The same app in a browser, for working on the interface: the built window files and the real
//! commands, served on this computer only. Opens the sample library and nothing else.
//!
//!     npm run build && cargo run --example browser -- <sample folder> [port]

use lumen_lib::{picture, setup, Opened};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::mpsc;
use tauri::ipc::{CallbackFn, InvokeBody, InvokeResponseBody};
use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, INVOKE_KEY};
use tauri::webview::InvokeRequest;

/// Stands in for what the real window gives its page.
const SHIM: &str = r#"<script>window.__TAURI_INTERNALS__={
  convertFileSrc:(p,k)=>k==="lumen"?"/pic/"+p:"/file?"+encodeURIComponent(p),
  invoke:async(cmd,args)=>{const r=await fetch("/ipc/"+cmd,{method:"POST",body:JSON.stringify(args??{})});const v=await r.json();if(!r.ok)throw v;return v}
};</script>"#;

struct Call {
    cmd: String,
    args: serde_json::Value,
    answer: mpsc::Sender<Result<Vec<u8>, String>>,
}

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = args.next().expect("which folder holds the sample library?");
    let port = args.next().unwrap_or_else(|| "1422".into());
    std::env::set_var("LUMEN_SAMPLE", "1");
    std::env::set_var("LUMEN_SAMPLE_DIR", dir);

    let opened = Opened::default();
    let app = setup(mock_builder(), opened.clone()).build(mock_context(noop_assets())).expect("the app starts");
    let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default()).build().expect("a window");
    let (send, calls) = mpsc::channel::<Call>();
    let listener = TcpListener::bind(format!("127.0.0.1:{port}")).expect("the port is free");
    println!("http://127.0.0.1:{port}");
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (send, opened) = (send.clone(), opened.clone());
            std::thread::spawn(move || {
                let _ = serve(stream, &send, &opened);
            });
        }
    });
    for call in calls {
        let window = window.clone();
        std::thread::spawn(move || {
            let request = InvokeRequest {
                cmd: call.cmd,
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: "tauri://localhost".parse().unwrap(),
                body: InvokeBody::Json(call.args),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_string(),
            };
            let _ = call.answer.send(match get_ipc_response(&window, request) {
                Ok(InvokeResponseBody::Json(s)) => Ok(s.into_bytes()),
                Ok(InvokeResponseBody::Raw(b)) => Ok(b),
                Err(e) => Err(e.to_string()),
            });
        });
    }
}

fn serve(mut stream: TcpStream, calls: &mpsc::Sender<Call>, opened: &Opened) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let path = line.split(' ').nth(1).unwrap_or("/").to_string();
    let mut length = 0;
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h)? == 0 || h == "\r\n" {
            break;
        }
        if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
            length = v.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;

    let (status, kind, out) = if let Some(cmd) = path.strip_prefix("/ipc/") {
        let (answer, wait) = mpsc::channel();
        let args = serde_json::from_slice(&body).unwrap_or_default();
        let _ = calls.send(Call { cmd: cmd.into(), args, answer });
        match wait.recv() {
            Ok(Ok(b)) => (200, "application/json", b),
            Ok(Err(e)) => (500, "application/json", e.into_bytes()),
            Err(_) => (500, "application/json", b"\"No answer\"".to_vec()),
        }
    } else if let Some(p) = path.strip_prefix("/pic/") {
        picture(opened, p).map_or((404, "text/plain", vec![]), |b| (200, "image/jpeg", b))
    } else {
        page(path.split('?').next().unwrap_or("/"))
    };
    write!(stream, "HTTP/1.1 {status} x\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", out.len())?;
    stream.write_all(&out)
}

fn page(path: &str) -> (u16, &'static str, Vec<u8>) {
    let rel = Path::new(path.trim_start_matches('/'));
    if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return (404, "text/plain", vec![]);
    }
    let dist = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../dist");
    if path == "/" {
        let html = std::fs::read_to_string(dist.join("index.html")).unwrap_or_default();
        return (200, "text/html", html.replace("<head>", &format!("<head>{SHIM}")).into_bytes());
    }
    let kind = match rel.extension().and_then(|e| e.to_str()) {
        Some("js") => "text/javascript",
        Some("css") => "text/css",
        Some("json") => "application/json",
        _ => "application/octet-stream",
    };
    std::fs::read(dist.join(rel)).map_or((404, "text/plain", vec![]), |b| (200, kind, b))
}
