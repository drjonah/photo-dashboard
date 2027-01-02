//! Downloads the search model into a folder given as the first argument, checks that it goes on
//! after being cut off, and prints how well and how fast it works on the JPEGs in the second.
#![allow(dead_code)]

mod clip;
mod model;

mod error {
    #[derive(Debug, thiserror::Error)]
    pub enum Error {
        #[error("{0}")]
        Msg(String),
        #[error(transparent)]
        Io(#[from] std::io::Error),
        #[error(transparent)]
        Json(#[from] serde_json::Error),
    }
    impl Error {
        pub fn msg(s: impl Into<String>) -> Self {
            Self::Msg(s.into())
        }
    }
    pub type Result<T> = std::result::Result<T, Error>;
}

mod decode {
    pub struct RgbImage {
        pub width: u32,
        pub height: u32,
        pub pixels: Vec<u8>,
    }
}

mod hash {
    use sha2::{Digest, Sha256};
    pub fn full_hash(p: &std::path::Path) -> crate::error::Result<String> {
        let (mut h, mut f) = (Sha256::new(), std::fs::File::open(p)?);
        std::io::copy(&mut f, &mut h)?;
        Ok(hex::encode(h.finalize()))
    }
}

mod drives {
    pub fn usage(p: &std::path::Path) -> Option<(u64, u64)> {
        let c = std::ffi::CString::new(p.to_string_lossy().as_bytes()).ok()?;
        unsafe {
            let mut s: libc::statvfs = std::mem::zeroed();
            (libc::statvfs(c.as_ptr(), &mut s) == 0).then(|| {
                let total = s.f_blocks as u64 * s.f_frsize as u64;
                (total, total.saturating_sub(s.f_bavail as u64 * s.f_frsize as u64))
            })
        }
    }
}

use std::path::Path;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (home, pics) = (Path::new(&args[1]), Path::new(&args[2]));
    let t = Instant::now();
    let m = Arc::new(model::Model::new(home, false));
    let (tx, rx) = mpsc::channel();
    let go = |m: &Arc<model::Model>| {
        let tx = tx.clone();
        m.get(move || tx.send(()).unwrap())
    };
    if !m.weights().is_file() {
        go(&m);
        let mut failed = 0;
        while rx.recv_timeout(Duration::from_secs(3)).is_err() {
            println!("{:?} {}", t.elapsed(), m.status());
            if !m.status()["error"].is_null() {
                failed += 1;
                assert!(failed < 3, "giving up");
                println!("trying again");
                go(&m);
            }
            assert!(t.elapsed() < Duration::from_secs(1500), "too slow");
        }
        println!("downloaded, checked and shrunk in {:?}", t.elapsed());
    }
    println!("{} MB on disk", m.weights().metadata().unwrap().len() / 1_000_000);

    let mut files: Vec<_> = std::fs::read_dir(pics).unwrap().map(|f| f.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "jpg")).collect();
    files.sort();
    let images: Vec<_> = files
        .iter()
        .map(|p| {
            let i = image::open(p).unwrap().thumbnail(480, 480).to_rgb8();
            decode::RgbImage { width: i.width(), height: i.height(), pixels: i.into_raw() }
        })
        .collect();
    let t = Instant::now();
    let p = clip::Pictures::load(&m.weights()).unwrap();
    println!("load pictures {:?}", t.elapsed());
    let v = p.read(&images);
    let t = Instant::now();
    for _ in 0..5 {
        p.read(&images);
    }
    println!("{:?} a picture", t.elapsed() / (5 * images.len() as u32));
    drop(p);
    let t = Instant::now();
    let mut w = clip::Words::load(&m.weights(), &m.merges()).unwrap();
    println!("load words {:?}", t.elapsed());
    w.read("warm up").unwrap();
    let t = Instant::now();
    for q in ["a child on the beach at sunset", "a boarding pass", "a dog", "an apple", "a motorcycle"] {
        let q_v = w.read(q).unwrap();
        let fit: Vec<String> = v.iter().zip(&files).map(|(v, f)| format!("{} {:.4}", f.file_stem().unwrap().to_string_lossy(), v.iter().zip(&q_v).map(|(a, b)| a * b).sum::<f32>())).collect();
        println!("{q:32} {}", fit.join("  "));
    }
    println!("{:?} a phrase", t.elapsed() / 5);
}
