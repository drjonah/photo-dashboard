//! Getting the search model onto this computer, once the person asks for it.
//!
//! Nothing about the library is sent. The files are fixed to one version and checked before use.

use parking_lot::Mutex;
use serde_json::{json, Value};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use crate::error::{Error, Result};
use crate::{clip, drives, hash};

const FROM: &str = "https://huggingface.co/laion/CLIP-ViT-B-32-DataComp.XL-s13B-b90K/resolve/f0e2ffa09cbadab3db6a261ec1ec56407ce42912";
const WEIGHTS: &str = "model.safetensors";
const MERGES: &str = "merges.txt";

struct Part {
    name: &'static str,
    size: u64,
    sha: &'static str,
}

const PARTS: [Part; 2] = [
    Part { name: MERGES, size: 524_657, sha: "f526393189112391ce6f9795d4695f704121ce452c3aad1f5335cc41337eba85" },
    Part { name: "open_clip_model.safetensors", size: 605_143_284, sha: "3c00043509d2e3f35ec62bd85a643a393883dcda624d8208d034cc390c708297" },
];

#[derive(Default)]
struct State {
    wanted: bool,
    working: bool,
    error: Option<String>,
}

pub struct Model {
    dir: PathBuf,
    state: Mutex<State>,
}

impl Model {
    pub fn new(home: &Path, wanted: bool) -> Self {
        Self { dir: home.join("model"), state: Mutex::new(State { wanted, ..Default::default() }) }
    }

    pub fn weights(&self) -> PathBuf {
        self.dir.join(WEIGHTS)
    }

    pub fn merges(&self) -> PathBuf {
        self.dir.join(MERGES)
    }

    /// Turned on, and all here. The weights are put in place last, and only when they are whole.
    pub fn ready(&self) -> bool {
        self.state.lock().wanted && self.weights().is_file()
    }

    pub fn status(&self) -> Value {
        let s = self.state.lock();
        let here = self.weights().is_file();
        let got: u64 = if here { 0 } else { PARTS.iter().map(|p| size(&self.partial(p))).sum() };
        json!({
            "on": s.wanted,
            "ready": s.wanted && here,
            "working": s.working,
            "got": got,
            "size": PARTS.iter().map(|p| p.size).sum::<u64>(),
            "error": s.error,
        })
    }

    /// Get what is missing in the background, then call `done`. Goes on where it stopped before.
    pub fn get(self: &Arc<Self>, done: impl FnOnce() + Send + 'static) {
        let mut s = self.state.lock();
        s.wanted = true;
        if s.working || self.weights().is_file() {
            return;
        }
        s.working = true;
        s.error = None;
        drop(s);
        let me = self.clone();
        std::thread::spawn(move || {
            let end = loop {
                let got = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| me.fetch(FROM, &PARTS)))
                    .unwrap_or_else(|_| Err(Error::msg("Something went wrong while getting the search model.")));
                let mut s = me.state.lock();
                // Turned off, and maybe on again, while it was working.
                if s.wanted && matches!(got, Ok(false)) {
                    continue;
                }
                s.working = false;
                if !s.wanted {
                    let _ = std::fs::remove_dir_all(&me.dir);
                    break false;
                }
                s.error = got.as_ref().err().map(|e| e.to_string());
                break got.is_ok();
            };
            if end {
                done();
            }
        });
    }

    /// Stop using it and give its space back.
    pub fn remove(&self) {
        let mut s = self.state.lock();
        s.wanted = false;
        s.error = None;
        if !s.working {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn partial(&self, p: &Part) -> PathBuf {
        self.dir.join(format!("{}.part", p.name))
    }

    /// False when it was turned off on the way.
    fn fetch(&self, from: &str, parts: &[Part; 2]) -> Result<bool> {
        std::fs::create_dir_all(&self.dir)?;
        let [merges, weights] = parts;
        // The download, and then a copy half its size beside it.
        let need = weights.size * 3 / 2 + 200_000_000;
        let free = drives::usage(&self.dir).map_or(u64::MAX, |(total, used)| total - used);
        if free + size(&self.partial(weights)) < need {
            return Err(Error::msg(format!("Free up {:.1} GB on this computer first.", need as f64 / 1e9)));
        }
        for p in parts {
            if !self.download(from, p)? {
                return Ok(false);
            }
        }
        std::fs::rename(self.partial(merges), self.merges())?;
        let small = self.dir.join("half.part");
        clip::halve(&self.partial(weights), &small)?;
        std::fs::rename(small, self.weights())?;
        std::fs::remove_file(self.partial(weights))?;
        Ok(true)
    }

    fn download(&self, from: &str, p: &Part) -> Result<bool> {
        let to = self.partial(p);
        if size(&to) > p.size {
            std::fs::remove_file(&to)?;
        }
        for wait in [0, 1, 2, 5, 10] {
            if size(&to) == p.size {
                break;
            }
            if !self.nap(wait) || !self.more(&format!("{from}/{}", p.name), &to)? {
                return Ok(false);
            }
        }
        if size(&to) < p.size {
            return Err(Error::msg("The search model could not be downloaded. Check the internet connection. It will go on where it stopped."));
        }
        if size(&to) != p.size || hash::full_hash(&to)? != p.sha {
            std::fs::remove_file(&to)?;
            return Err(Error::msg("The search model arrived damaged. Try again."));
        }
        Ok(true)
    }

    /// Add what comes next to the file, as far as it gets. The bytes pass through here, so the
    /// download can't go on by itself after the app is gone. False when it was turned off.
    fn more(&self, url: &str, to: &Path) -> Result<bool> {
        let mut file = File::options().create(true).append(true).open(to)?;
        let mut curl = Command::new("/usr/bin/curl")
            .args(["-q", "-fsSL", "--proto-redir", "=https", "--connect-timeout", "20"])
            .args(["--speed-limit", "1000", "--speed-time", "60", "-C", &size(to).to_string(), url])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let mut bytes = curl.stdout.take().expect("piped");
        let saving = std::thread::spawn(move || std::io::copy(&mut bytes, &mut file));
        let mut wanted = true;
        while !saving.is_finished() && wanted {
            wanted = self.nap(0);
        }
        let _ = curl.kill();
        curl.wait()?;
        // A full disk is worth telling apart from a lost connection.
        saving.join().map_err(|_| Error::msg("The search model could not be saved."))??;
        Ok(wanted)
    }

    /// Wait a moment, or this many seconds. False when it was turned off.
    fn nap(&self, secs: u64) -> bool {
        (0..=secs * 10).all(|_| {
            std::thread::sleep(Duration::from_millis(100));
            self.state.lock().wanted
        })
    }
}

fn size(p: &Path) -> u64 {
    p.metadata().map_or(0, |m| m.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tiny stand-in, served from a folder.
    fn served(dir: &Path) -> (String, [Part; 2]) {
        let head = br#"{"t":{"dtype":"F32","shape":[2],"data_offsets":[0,8]}}"#;
        let mut weights = (head.len() as u64).to_le_bytes().to_vec();
        weights.extend_from_slice(head);
        weights.extend([1.5f32, -2.0].iter().flat_map(|v| v.to_le_bytes()));
        std::fs::create_dir_all(dir).unwrap();
        let part = |name: &'static str, bytes: &[u8]| {
            std::fs::write(dir.join(name), bytes).unwrap();
            let sha = hash::full_hash(&dir.join(name)).unwrap();
            Part { name, size: bytes.len() as u64, sha: Box::leak(sha.into_boxed_str()) }
        };
        (format!("file://{}", dir.display()), [part(MERGES, b"#version\na b\n"), part("big", &weights)])
    }

    #[test]
    fn a_download_goes_on_where_it_stopped_and_leaves_only_what_is_used() {
        let tmp = tempfile::tempdir().unwrap();
        let (from, parts) = served(&tmp.path().join("served"));
        let m = Model::new(tmp.path(), true);
        std::fs::create_dir_all(&m.dir).unwrap();
        let whole = std::fs::read(tmp.path().join("served/big")).unwrap();
        std::fs::write(m.partial(&parts[1]), &whole[..20]).unwrap();
        assert!(!m.ready());
        assert!(m.fetch(&from, &parts).unwrap());
        assert!(m.ready());
        let mut left: Vec<_> = std::fs::read_dir(&m.dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        left.sort();
        assert_eq!(left, [MERGES, WEIGHTS]);
        m.remove();
        assert!(!m.ready() && !m.dir.exists());
    }

    #[test]
    fn a_damaged_download_is_never_used() {
        let tmp = tempfile::tempdir().unwrap();
        let (from, parts) = served(&tmp.path().join("served"));
        let m = Model::new(tmp.path(), true);
        std::fs::create_dir_all(&m.dir).unwrap();
        std::fs::write(m.partial(&parts[1]), vec![7; parts[1].size as usize]).unwrap();
        assert!(m.fetch(&from, &parts).is_err());
        assert!(!m.ready());
        assert!(m.fetch(&from, &parts).unwrap(), "starts over");
    }

    #[test]
    fn turning_it_off_stops_the_download() {
        let tmp = tempfile::tempdir().unwrap();
        let (_, parts) = served(&tmp.path().join("served"));
        let m = Model::new(tmp.path(), false);
        // A pipe nobody writes to never ends.
        let pipe = tmp.path().join("slow").join(MERGES);
        std::fs::create_dir_all(pipe.parent().unwrap()).unwrap();
        assert!(Command::new("mkfifo").arg(&pipe).status().unwrap().success());
        let from = format!("file://{}", pipe.parent().unwrap().display());
        assert!(!m.fetch(&from, &parts).unwrap());
    }
}
