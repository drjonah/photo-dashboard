//! The window around the engine. Every command runs off the main thread, so the app never freezes
//! while a drive is slow to answer.

mod phone;

use lumen_core::engine::Engine;
use lumen_core::{albums, browse, closeup, default_home, events, export, library, mover, people, sample};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use tauri::{AppHandle, Builder, Manager, Runtime, State};
use tauri_plugin_dialog::DialogExt;

/// Filled in the background, so the window shows at once. Holds why, if the library can't open.
pub type Opened = Arc<OnceLock<Result<Engine, String>>>;
type Answer = Result<Value, String>;

fn open() -> Result<Engine, String> {
    let engine = if std::env::var("LUMEN_SAMPLE").is_ok_and(|v| v == "1") {
        let dir = std::env::var("LUMEN_SAMPLE_DIR").map(PathBuf::from).unwrap_or_else(|_| default_home().with_file_name("Lumen Sample"));
        sample::open_sample(&dir)
    } else {
        Engine::open_app(default_home())
    }?;
    phone::watch(&engine);
    engine.start()?;
    Ok(engine)
}

async fn go(app: State<'_, Opened>, f: impl FnOnce(&Engine) -> lumen_core::Result<Value> + Send + 'static) -> Answer {
    let app = app.inner().clone();
    tauri::async_runtime::spawn_blocking(move || match app.wait() {
        Ok(engine) => f(engine).map_err(|e| e.to_string()),
        Err(why) => Err(why.clone()),
    })
    .await
    .map_err(|_| "Something went wrong. Try again.".to_string())?
}

fn or_empty(filter: Option<Value>) -> Value {
    filter.unwrap_or_else(|| json!({}))
}

// ---- looking ----

#[tauri::command]
async fn pulse(app: State<'_, Opened>) -> Answer {
    go(app, |e| e.pulse()).await
}

#[tauri::command]
async fn state(app: State<'_, Opened>) -> Answer {
    go(app, |e| e.state()).await
}

#[tauri::command]
async fn grid(app: State<'_, Opened>, pile: String, filter: Option<Value>, sort: String) -> Answer {
    go(app, move |e| library::grid(&e.db, &pile, &or_empty(filter), &sort)).await
}

#[tauri::command]
async fn peek(app: State<'_, Opened>, pile: String, filter: Option<Value>, limit: i64) -> Answer {
    go(app, move |e| library::peek(&e.db, &pile, &or_empty(filter), limit)).await
}

/// What looks like the words in the filter, and isn't in the grid for them already. Best first.
#[tauri::command]
async fn looks_like(app: State<'_, Opened>, pile: String, filter: Option<Value>) -> Answer {
    go(app, move |e| e.looks_like(&pile, &or_empty(filter))).await
}

#[tauri::command]
async fn facets(app: State<'_, Opened>, pile: String, filter: Option<Value>) -> Answer {
    go(app, move |e| library::facets(&e.db, &pile, &or_empty(filter))).await
}

#[tauri::command]
async fn months(app: State<'_, Opened>, filter: Option<Value>) -> Answer {
    go(app, move |e| library::months(&e.db, &or_empty(filter))).await
}

#[tauri::command]
async fn item(app: State<'_, Opened>, id: i64) -> Answer {
    go(app, move |e| browse::item(&e.db, id)).await
}

#[tauri::command]
async fn groups(app: State<'_, Opened>, similar: bool, filter: Option<Value>, sort: String, offset: i64, limit: i64) -> Answer {
    go(app, move |e| library::groups_filtered(&e.db, similar, &or_empty(filter), &sort, offset, limit)).await
}

/// The faces in similar photos, lined up so that each row is one person.
#[tauri::command]
async fn closeups(app: State<'_, Opened>, ids: Vec<i64>) -> Answer {
    go(app, move |e| closeup::compare(&e.db, &e.thumbs, &ids)).await
}

#[tauri::command]
async fn folders(app: State<'_, Opened>) -> Answer {
    go(app, |e| Ok(json!(library::folder_matches(&e.db)?))).await
}

#[tauri::command]
async fn folder_detail(app: State<'_, Opened>, source: i64, dir: String, limit: i64) -> Answer {
    go(app, move |e| library::folder_detail(&e.db, source, &dir, limit)).await
}

#[tauri::command]
async fn points(app: State<'_, Opened>, filter: Option<Value>, cell: f64) -> Answer {
    go(app, move |e| library::points(&e.db, "library", &or_empty(filter), cell)).await
}

#[tauri::command]
async fn extent(app: State<'_, Opened>, filter: Option<Value>) -> Answer {
    go(app, move |e| library::extent(&e.db, "library", &or_empty(filter))).await
}

#[tauri::command]
async fn staging(app: State<'_, Opened>) -> Answer {
    go(app, |e| mover::staging(&e.db)).await
}

#[tauri::command]
async fn log(app: State<'_, Opened>) -> Answer {
    go(app, |e| e.log(2000)).await
}

#[tauri::command]
async fn trips(app: State<'_, Opened>) -> Answer {
    go(app, |e| Ok(json!(events::listing(&e.db)?))).await
}

/// Where the file is, and permission for the window to play this one file.
#[tauri::command]
async fn original<R: Runtime>(handle: AppHandle<R>, app: State<'_, Opened>, id: i64) -> Answer {
    go(app, move |e| {
        let (r, path) = browse::original_path(&e.db, id)?;
        handle.asset_protocol_scope().allow_file(&path).map_err(|e| lumen_core::Error::msg(e.to_string()))?;
        Ok(json!({"path": path, "kind": r.kind}))
    })
    .await
}

// ---- deciding ----

#[tauri::command]
async fn decide(app: State<'_, Opened>, ids: Vec<i64>, decision: Option<String>, all_copies: bool) -> Answer {
    go(app, move |e| Ok(json!(library::decide(&e.db, &ids, decision.as_deref(), all_copies)?))).await
}

#[tauri::command]
async fn undo(app: State<'_, Opened>) -> Answer {
    go(app, |e| Ok(json!(library::undo(&e.db)?))).await
}

#[tauri::command]
async fn keeper(app: State<'_, Opened>, id: i64, similar: bool) -> Answer {
    go(app, move |e| {
        if similar { library::set_similar_keep(&e.db, id)? } else { library::set_keeper(&e.db, id)? }
        Ok(Value::Null)
    })
    .await
}

#[tauri::command]
async fn mark_extras(app: State<'_, Opened>, keys: Vec<String>) -> Answer {
    go(app, move |e| Ok(json!(library::mark_extras(&e.db, &keys)?))).await
}

#[tauri::command]
async fn mark_similar(app: State<'_, Opened>, key: String) -> Answer {
    go(app, move |e| Ok(json!(library::mark_similar_others(&e.db, &key)?))).await
}

#[tauri::command]
async fn keep_all(app: State<'_, Opened>, key: String) -> Answer {
    go(app, move |e| Ok(json!(e.keep_all(&key)?))).await
}

#[tauri::command]
async fn mark_folder(app: State<'_, Opened>, source: i64, dir: String) -> Answer {
    go(app, move |e| Ok(json!(library::mark_folder(&e.db, source, &dir)?))).await
}

// ---- files ----

#[tauri::command]
async fn restore(app: State<'_, Opened>, ids: Option<Vec<i64>>) -> Answer {
    go(app, move |e| e.restore(ids.as_deref())).await
}

#[tauri::command]
async fn delete_staged(app: State<'_, Opened>, copies: i64, last: Option<i64>) -> Answer {
    go(app, move |e| e.delete_staged(copies, last)).await
}

#[tauri::command]
async fn stop_job(app: State<'_, Opened>) -> Answer {
    go(app, |e| {
        e.stop_job();
        Ok(Value::Null)
    })
    .await
}

#[tauri::command]
async fn reveal(app: State<'_, Opened>, id: i64) -> Answer {
    go(app, move |e| {
        export::reveal(&browse::original_path(&e.db, id)?.1)?;
        Ok(Value::Null)
    })
    .await
}

/// Copy photos to a folder the person picks. Null when they cancel.
#[tauri::command]
async fn copy_out<R: Runtime>(handle: AppHandle<R>, app: State<'_, Opened>, ids: Vec<i64>) -> Answer {
    go(app, move |e| {
        let Some(folder) = handle.dialog().file().set_title("Copy to").blocking_pick_folder() else { return Ok(Value::Null) };
        let folder = folder.into_path().map_err(|e| lumen_core::Error::msg(e.to_string()))?;
        export::copy_out(&e.db, &ids, Some(&folder))
    })
    .await
}

// ---- drives ----

#[tauri::command]
async fn volumes(app: State<'_, Opened>) -> Answer {
    go(app, |e| Ok(json!(e.volumes()?))).await
}

#[tauri::command]
async fn tree(app: State<'_, Opened>, source: i64, dir: String) -> Answer {
    go(app, move |e| e.tree(source, &dir)).await
}

/// Add a drive and start reading it. Without a path, the person picks a folder; null if they cancel.
#[tauri::command]
async fn drives_add<R: Runtime>(handle: AppHandle<R>, app: State<'_, Opened>, path: Option<String>) -> Answer {
    go(app, move |e| {
        let path = match path {
            Some(p) => PathBuf::from(p),
            None => {
                let Some(p) = handle.dialog().file().set_title("Choose a drive or folder").blocking_pick_folder() else { return Ok(Value::Null) };
                p.into_path().map_err(|e| lumen_core::Error::msg(e.to_string()))?
            }
        };
        let added = e.add_drive(&path, None)?;
        e.scan(added["id"].as_i64().unwrap_or(0))?;
        Ok(added)
    })
    .await
}

#[tauri::command]
async fn drives_remove(app: State<'_, Opened>, id: i64) -> Answer {
    go(app, move |e| Ok(json!(e.remove_drive(id)?))).await
}

#[tauri::command]
async fn drives_order(app: State<'_, Opened>, ids: Vec<i64>) -> Answer {
    go(app, move |e| Ok(json!(e.reorder(&ids)?))).await
}

#[tauri::command]
async fn drives_rename(app: State<'_, Opened>, id: i64, name: String) -> Answer {
    go(app, move |e| Ok(json!(e.rename_drive(id, &name)?))).await
}

#[tauri::command]
async fn set_rule(app: State<'_, Opened>, source: i64, dir: String, rule: Option<String>) -> Answer {
    go(app, move |e| e.set_rule(source, &dir, rule.as_deref())).await
}

#[tauri::command]
async fn scan(app: State<'_, Opened>, id: i64) -> Answer {
    go(app, move |e| Ok(json!(e.scan(id)?))).await
}

#[tauri::command]
async fn pause(app: State<'_, Opened>, id: i64) -> Answer {
    go(app, move |e| Ok(json!(e.pause(id)))).await
}

#[tauri::command]
async fn index_pause(app: State<'_, Opened>, on: bool) -> Answer {
    go(app, move |e| Ok(json!(e.pause_index(on)?))).await
}

#[tauri::command]
async fn use_meaning(app: State<'_, Opened>, on: bool) -> Answer {
    go(app, move |e| Ok(json!(e.use_meaning(on)?))).await
}

// ---- settings ----

#[tauri::command]
async fn settings<R: Runtime>(handle: AppHandle<R>, app: State<'_, Opened>) -> Answer {
    go(app, move |e| {
        let mut all = e.settings()?;
        all["version"] = json!(handle.package_info().version.to_string());
        Ok(all)
    })
    .await
}

#[tauri::command]
async fn change_settings(app: State<'_, Opened>, change: Value) -> Answer {
    go(app, move |e| Ok(json!(e.change_settings(&change)?))).await
}

#[tauri::command]
async fn clear_previews(app: State<'_, Opened>) -> Answer {
    go(app, |e| Ok(json!(e.clear_previews()))).await
}

/// Show the folder with the index and the small pictures.
#[tauri::command]
async fn reveal_home(app: State<'_, Opened>) -> Answer {
    go(app, |e| Ok(json!(export::reveal(&e.db.home)?))).await
}

// ---- favorites and albums ----

#[tauri::command]
async fn fav(app: State<'_, Opened>, ids: Vec<i64>, on: bool) -> Answer {
    go(app, move |e| albums::set_fav(&e.db, &ids, on)).await
}

#[tauri::command]
async fn albums_create(app: State<'_, Opened>, name: String, ids: Vec<i64>) -> Answer {
    go(app, move |e| {
        let album = albums::create_album(&e.db, &name)?;
        albums::add_to_album(&e.db, album["id"].as_i64().unwrap_or(0), &ids)?;
        Ok(album)
    })
    .await
}

#[tauri::command]
async fn albums_rename(app: State<'_, Opened>, id: i64, name: String) -> Answer {
    go(app, move |e| albums::rename_album(&e.db, id, &name)).await
}

#[tauri::command]
async fn albums_delete(app: State<'_, Opened>, id: i64) -> Answer {
    go(app, move |e| albums::delete_album(&e.db, id)).await
}

#[tauri::command]
async fn albums_add(app: State<'_, Opened>, id: i64, ids: Vec<i64>) -> Answer {
    go(app, move |e| albums::add_to_album(&e.db, id, &ids)).await
}

#[tauri::command]
async fn albums_remove(app: State<'_, Opened>, id: i64, ids: Vec<i64>) -> Answer {
    go(app, move |e| albums::remove_from_album(&e.db, id, &ids)).await
}

// ---- people ----

#[tauri::command]
async fn use_people(app: State<'_, Opened>, on: bool) -> Answer {
    go(app, move |e| Ok(json!(e.use_people(on)?))).await
}

#[tauri::command]
async fn people_list(app: State<'_, Opened>) -> Answer {
    go(app, |e| Ok(json!(people::list(&e.db)?))).await
}

#[tauri::command]
async fn people_name(app: State<'_, Opened>, id: i64, name: String) -> Answer {
    go(app, move |e| Ok(json!(people::name(&e.db, id, &name)?))).await
}

#[tauri::command]
async fn people_name_face(app: State<'_, Opened>, face: i64, name: String) -> Answer {
    go(app, move |e| Ok(json!(people::name_face(&e.db, face, &name)?))).await
}

#[tauri::command]
async fn people_not(app: State<'_, Opened>, id: i64, ids: Vec<i64>) -> Answer {
    go(app, move |e| Ok(json!(people::not(&e.db, id, &ids)?))).await
}

#[tauri::command]
async fn people_possible(app: State<'_, Opened>, id: i64) -> Answer {
    go(app, move |e| Ok(json!(people::possible(&e.db, id)?))).await
}

#[tauri::command]
async fn people_yes(app: State<'_, Opened>, id: i64, face: i64) -> Answer {
    go(app, move |e| Ok(json!(people::yes(&e.db, id, face)?))).await
}

#[tauri::command]
async fn people_no(app: State<'_, Opened>, id: i64, faces: Vec<i64>) -> Answer {
    go(app, move |e| Ok(json!(people::no(&e.db, id, &faces)?))).await
}

#[tauri::command]
async fn people_hide(app: State<'_, Opened>, id: i64, on: bool) -> Answer {
    go(app, move |e| Ok(json!(people::hide(&e.db, id, on)?))).await
}

// ---- pictures ----

/// `/<photo>/<size>`, `/face/<face>` or `/close/<photo>-<face>` as a JPEG. Pictures of unplugged drives come from the ones kept earlier.
pub fn picture(app: &Opened, path: &str) -> Option<Vec<u8>> {
    let mut parts = path.trim_start_matches('/').split('/');
    let (what, which) = (parts.next()?, parts.next()?);
    let engine = app.wait().as_ref().ok()?;
    let file = if what == "face" {
        engine.face_path(which.parse().ok()?)
    } else if what == "close" {
        let (id, n) = which.split_once('-')?;
        closeup::path(&engine.db, &engine.thumbs, id.parse().ok()?, n.parse().ok()?)
    } else {
        let id = what.parse().ok()?;
        let px: u32 = which.parse().ok().filter(|px| [480, 2048, 4096].contains(px))?;
        // Photos on a phone have numbers below zero.
        if id < 0 { engine.phone_picture(id, px) } else { engine.thumb_path(id, px) }
    }
    .ok()??;
    std::fs::read(file).ok()
}

/// Everything but the window itself, so that the tests can run the same app without one.
pub fn setup<R: Runtime>(builder: Builder<R>, opened: Opened) -> Builder<R> {
    let pictures = opened.clone();
    let opening = opened.clone();
    std::thread::spawn(move || {
        let _ = opening.set(std::panic::catch_unwind(open).unwrap_or_else(|_| Err("Lumen couldn't open its library.".into())));
    });
    builder
        .manage(opened)
        .plugin(tauri_plugin_dialog::init())
        .register_asynchronous_uri_scheme_protocol("lumen", move |_ctx, request, responder| {
            let app = pictures.clone();
            tauri::async_runtime::spawn_blocking(move || {
                let path = request.uri().path().replace("%2F", "/");
                let (status, body) = match picture(&app, &path) {
                    Some(jpeg) => (200, jpeg),
                    None => (404, Vec::new()),
                };
                let response = tauri::http::Response::builder()
                    .status(status)
                    .header("Content-Type", "image/jpeg")
                    .header("Cache-Control", if status == 200 { "max-age=600" } else { "no-store" })
                    .body(body);
                if let Ok(response) = response {
                    responder.respond(response);
                }
            });
        })
        .invoke_handler(tauri::generate_handler![
            pulse, state, grid, peek, looks_like, facets, months, item, groups, closeups, folders, folder_detail, points, extent, staging, log, trips, original,
            decide, undo, keeper, mark_extras, mark_similar, keep_all, mark_folder, restore, delete_staged, stop_job,
            reveal, copy_out, volumes, tree, drives_add, drives_remove, drives_order, drives_rename, set_rule, scan, pause,
            index_pause, use_meaning, settings, change_settings, clear_previews, reveal_home, fav, albums_create, albums_rename, albums_delete, albums_add, albums_remove,
            use_people, people_list, people_name, people_name_face, people_not, people_possible, people_yes, people_no, people_hide,
            phone::phone_open, phone::phone_grid, phone::phone_item, phone::phone_clip, phone::phone_copy, phone::phone_delete
        ])
}

pub fn run() {
    setup(Builder::default(), Opened::default())
        .run(tauri::generate_context!())
        .expect("Lumen couldn't start");
}
