//! Optional CLIP search. Off until the user confirms the download size.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub const MODEL_ID: &str = "clip-vit-base-patch32";
pub const DOWNLOAD_BYTES: u64 = 350_000_000;

pub fn model_dir(home: &Path) -> PathBuf {
    home.join("clip").join(MODEL_ID)
}

pub fn ready(home: &Path) -> bool {
    let d = model_dir(home);
    d.join("model.onnx").exists() || d.join("weights.npz").exists()
}

pub fn status(home: &Path, enabled: bool) -> Value {
    json!({
        "enabled": enabled,
        "ready": ready(home),
        "download_bytes": DOWNLOAD_BYTES,
        "download_label": format!("{} MB", DOWNLOAD_BYTES / 1_000_000),
        "model": MODEL_ID,
        "backend": if cfg!(target_os = "macos") { "coreml" } else if cfg!(windows) { "directml" } else { "cpu" },
    })
}

pub fn cosine(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let dot: f32 = a.iter().zip(b).map(|(x, y)| x * y).sum();
    let na = a.iter().map(|x| x * x).sum::<f32>().sqrt();
    let nb = b.iter().map(|x| x * x).sum::<f32>().sqrt();
    if na == 0.0 || nb == 0.0 { 0.0 } else { dot / (na * nb) }
}

pub fn pack(vec: &[f32]) -> Vec<u8> {
    vec.iter().flat_map(|f| f.to_le_bytes()).collect()
}

pub fn unpack(blob: &[u8]) -> Vec<f32> {
    blob.chunks_exact(4).map(|c| f32::from_le_bytes(c.try_into().unwrap())).collect()
}
