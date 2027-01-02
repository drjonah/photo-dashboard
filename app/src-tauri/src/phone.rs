//! An iPhone on a cable. See `lumen_core::phone` for what happens behind these.

use crate::{go, Answer, Opened};
use lumen_core::engine::Engine;
use serde_json::{json, Value};
use std::path::PathBuf;
use tauri::{AppHandle, Manager, Runtime, State};
use tauri_plugin_dialog::DialogExt;

/// Real phones are off until this was tried on one: start the app with LUMEN_PHONE=1. The sample
/// library brings its own pretend phone and never looks at the cable.
pub fn watch(engine: &Engine) {
    #[cfg(target_os = "macos")]
    if std::env::var("LUMEN_PHONE").is_ok_and(|v| v == "1") && std::env::var_os("LUMEN_SAMPLE").is_none() {
        let engine = engine.clone();
        std::thread::spawn(move || engine.watch_phones());
    }
    let _ = engine;
}

#[tauri::command]
pub async fn phone_open(app: State<'_, Opened>) -> Answer {
    go(app, |e| Ok(json!(e.phone_open()?))).await
}

#[tauri::command]
pub async fn phone_grid(app: State<'_, Opened>, show: String, kind: String, sort: String) -> Answer {
    go(app, move |e| e.phone_grid(&show, &kind, &sort)).await
}

#[tauri::command]
pub async fn phone_item(app: State<'_, Opened>, id: i64) -> Answer {
    go(app, move |e| e.phone_item(id)).await
}

/// Fetch a video so that the window can play it, and allow the window this one file.
#[tauri::command]
pub async fn phone_clip<R: Runtime>(handle: AppHandle<R>, app: State<'_, Opened>, id: i64) -> Answer {
    go(app, move |e| {
        let path = e.phone_clip(id)?;
        handle.asset_protocol_scope().allow_file(&path).map_err(|e| lumen_core::Error::msg(e.to_string()))?;
        Ok(json!(path))
    })
    .await
}

/// Copy to a drive in the list, or to a folder the person picks. Null when they cancel.
#[tauri::command]
pub async fn phone_copy<R: Runtime>(handle: AppHandle<R>, app: State<'_, Opened>, ids: Vec<i64>, source: Option<i64>) -> Answer {
    go(app, move |e| {
        let dest: PathBuf = match source {
            Some(id) => e.phone_folder(id)?,
            None => {
                let Some(p) = handle.dialog().file().set_title("Copy to").blocking_pick_folder() else { return Ok(Value::Null) };
                p.into_path().map_err(|e| lumen_core::Error::msg(e.to_string()))?
            }
        };
        e.phone_copy(&ids, &dest)
    })
    .await
}

/// `expected` is the number that was shown when the person agreed.
#[tauri::command]
pub async fn phone_delete(app: State<'_, Opened>, ids: Vec<i64>, expected: usize) -> Answer {
    go(app, move |e| e.phone_delete(&ids, expected)).await
}
