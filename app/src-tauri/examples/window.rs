//! Goes through the app in its real window and says what failed. It uses a sample library, and moves
//! and deletes files in it, so it starts only on a folder named for that.
//!
//!     npm run build && cargo run --example window --features tauri/custom-protocol -- <folder ending in -window-test>

use lumen_lib::{setup, Opened};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use tauri::Manager;

fn main() {
    let dir = std::env::args().nth(1).expect("which folder holds the sample library?");
    assert!(dir.ends_with("-window-test"), "this test deletes files, so the folder's name must end in -window-test");
    std::env::set_var("LUMEN_SAMPLE", "1");
    std::env::set_var("LUMEN_SAMPLE_DIR", dir);
    let app = setup(tauri::Builder::default(), Opened::default()).build(tauri::generate_context!()).expect("the app starts");
    let handle = app.handle().clone();
    std::thread::spawn(move || {
        let window = loop {
            match handle.get_webview_window("main") {
                Some(w) => break w,
                None => std::thread::sleep(Duration::from_millis(100)),
            }
        };
        std::thread::sleep(Duration::from_secs(2));
        window.eval(include_str!("window.js")).expect("the page runs scripts");
        let (send, got) = mpsc::channel();
        let begun = Instant::now();
        let mut shown = 0;
        loop {
            std::thread::sleep(Duration::from_millis(500));
            let send = send.clone();
            // What is run from here counts as the person's own click, and `tap` is for that.
            let _ = window.eval_with_callback("window.__test?.tap?.(), JSON.stringify(window.__test || {lines: [], done: false})", move |s| drop(send.send(s)));
            let Ok(text) = got.recv_timeout(Duration::from_secs(20)) else {
                println!("FAIL the window stopped answering");
                std::process::exit(1);
            };
            // The answer is JSON holding a string of JSON.
            let inner: String = serde_json::from_str(&text).unwrap_or_default();
            let v: serde_json::Value = serde_json::from_str(&inner).unwrap_or_default();
            let lines: Vec<&str> = v["lines"].as_array().map(|a| a.iter().filter_map(|l| l.as_str()).collect()).unwrap_or_default();
            lines.iter().skip(shown).for_each(|l| println!("{l}"));
            shown = lines.len();
            if v["done"] == true {
                std::process::exit(lines.iter().any(|l| l.starts_with("FAIL")) as i32);
            }
            if begun.elapsed() > Duration::from_secs(240) {
                println!("FAIL took too long");
                std::process::exit(1);
            }
        }
    });
    app.run(|_, _| {});
}
