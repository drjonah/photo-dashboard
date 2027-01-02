use lumen_core::albums;
use lumen_core::browse;
use lumen_core::clip;
use lumen_core::engine::Engine;
use lumen_core::events;
use lumen_core::export;
use lumen_core::library;
use lumen_core::mover;
use lumen_core::sample;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::Manager;
use tauri_plugin_dialog::DialogExt;

struct AppState {
    engine: Arc<Engine>,
}

fn err(e: impl ToString) -> String {
    e.to_string()
}

fn engine(state: &tauri::State<'_, AppState>) -> Arc<Engine> {
    state.engine.clone()
}

#[tauri::command]
async fn state(app: tauri::State<'_, AppState>) -> Result<Value, String> {
    engine(&app).state().map_err(err)
}

#[tauri::command]
async fn library_items(app: tauri::State<'_, AppState>, q: Option<String>, offset: Option<i64>, limit: Option<i64>, day: Option<String>) -> Result<Value, String> {
    browse::items(&engine(&app).db, q.as_deref().unwrap_or(""), offset.unwrap_or(0), limit.unwrap_or(120), day.as_deref()).map_err(err)
}

#[tauri::command]
async fn timeline(app: tauri::State<'_, AppState>, q: Option<String>) -> Result<Value, String> {
    browse::timeline(&engine(&app).db, q.as_deref().unwrap_or("")).map_err(err)
}

#[tauri::command]
async fn item(app: tauri::State<'_, AppState>, id: i64) -> Result<Value, String> {
    browse::item(&engine(&app).db, id).map_err(err)
}

#[tauri::command]
async fn on_this_day(app: tauri::State<'_, AppState>, today: Option<String>) -> Result<Value, String> {
    let day = today
        .as_deref()
        .and_then(|s| chrono_parse(s))
        .unwrap_or_else(|| chrono::Local::now().date_naive());
    browse::on_this_day(&engine(&app).db, day).map_err(err)
}

fn chrono_parse(s: &str) -> Option<chrono::NaiveDate> {
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()
}

#[tauri::command]
async fn pile_items(app: tauri::State<'_, AppState>, pile: String, filter: Option<Value>, sort: Option<String>, offset: Option<i64>, limit: Option<i64>) -> Result<Value, String> {
    library::items_filtered(
        &engine(&app).db,
        &pile,
        &filter.unwrap_or(json!({})),
        sort.as_deref().unwrap_or("big"),
        offset.unwrap_or(0),
        limit.unwrap_or(120),
    )
    .map_err(err)
}

#[tauri::command]
async fn pile_groups(app: tauri::State<'_, AppState>, pile: String, filter: Option<Value>, sort: Option<String>, offset: Option<i64>, limit: Option<i64>) -> Result<Value, String> {
    library::groups_filtered(
        &engine(&app).db,
        pile == "sim",
        &filter.unwrap_or(json!({})),
        sort.as_deref().unwrap_or("big"),
        offset.unwrap_or(0),
        limit.unwrap_or(40),
    )
    .map_err(err)
}

#[tauri::command]
async fn cameras(app: tauri::State<'_, AppState>, pile: String) -> Result<Value, String> {
    library::cameras(&engine(&app).db, &pile).map_err(err)
}

#[tauri::command]
async fn points(app: tauri::State<'_, AppState>, pile: String, filter: Option<Value>, cell: Option<f64>) -> Result<Value, String> {
    library::points(&engine(&app).db, &pile, &filter.unwrap_or(json!({})), cell.unwrap_or(1.0)).map_err(err)
}

#[tauri::command]
async fn extent(app: tauri::State<'_, AppState>, pile: String, filter: Option<Value>) -> Result<Value, String> {
    library::extent(&engine(&app).db, &pile, &filter.unwrap_or(json!({}))).map_err(err)
}

#[tauri::command]
async fn folder_detail(app: tauri::State<'_, AppState>, source: i64, dir: String, limit: Option<i64>) -> Result<Value, String> {
    library::folder_detail(&engine(&app).db, source, &dir, limit.unwrap_or(60)).map_err(err)
}

#[tauri::command]
async fn review(app: tauri::State<'_, AppState>) -> Result<Value, String> {
    mover::summary(&engine(&app).db).map_err(err)
}

#[tauri::command]
async fn trash(app: tauri::State<'_, AppState>) -> Result<Value, String> {
    mover::trash_list(&engine(&app).db).map_err(err)
}

#[tauri::command]
async fn log(app: tauri::State<'_, AppState>) -> Result<Value, String> {
    engine(&app).log().map_err(err)
}

#[tauri::command]
async fn search(app: tauri::State<'_, AppState>, q: String, limit: Option<i64>) -> Result<Value, String> {
    engine(&app).search(&q, limit.unwrap_or(120)).map_err(err)
}

#[tauri::command]
async fn events_list(app: tauri::State<'_, AppState>) -> Result<Value, String> {
    Ok(json!({
        "trips": events::listing(&engine(&app).db, Some("trip")).map_err(err)?,
        "events": events::listing(&engine(&app).db, Some("event")).map_err(err)?,
    }))
}

#[tauri::command]
async fn event_one(app: tauri::State<'_, AppState>, id: i64) -> Result<Value, String> {
    let mut one = events::one(&engine(&app).db, id).map_err(err)?;
    let ids = one["ids"].as_array().cloned().unwrap_or_default();
    let mut items = Vec::new();
    for fid in ids {
        if let Some(n) = fid.as_i64() {
            if let Ok(v) = browse::item(&engine(&app).db, n) {
                items.push(v);
            }
        }
    }
    one["items"] = json!(items);
    Ok(one)
}

#[tauri::command]
async fn albums_list(app: tauri::State<'_, AppState>) -> Result<Value, String> {
    Ok(json!({"albums": albums::list_albums(&engine(&app).db).map_err(err)?}))
}

#[tauri::command]
async fn album_items(app: tauri::State<'_, AppState>, id: i64) -> Result<Value, String> {
    let ids = albums::album_ids(&engine(&app).db, id).map_err(err)?;
    let mut items = Vec::new();
    for fid in ids {
        if let Ok(v) = browse::item(&engine(&app).db, fid) {
            items.push(v);
        }
    }
    Ok(json!({"items": items, "total": items.len()}))
}

#[tauri::command]
async fn favorite_items(app: tauri::State<'_, AppState>) -> Result<Value, String> {
    let ids = albums::favorite_ids(&engine(&app).db).map_err(err)?;
    let mut items = Vec::new();
    for fid in ids {
        if let Ok(v) = browse::item(&engine(&app).db, fid) {
            items.push(v);
        }
    }
    Ok(json!({"items": items, "total": items.len()}))
}

#[tauri::command]
async fn volumes(app: tauri::State<'_, AppState>) -> Result<Value, String> {
    Ok(json!(engine(&app).volumes().map_err(err)?))
}

#[tauri::command]
async fn tree(app: tauri::State<'_, AppState>, source: i64, dir: Option<String>) -> Result<Value, String> {
    engine(&app).tree(source, dir.as_deref().unwrap_or("")).map_err(err)
}

#[tauri::command]
async fn thumb_path(app: tauri::State<'_, AppState>, id: i64, px: Option<u32>) -> Result<Option<String>, String> {
    Ok(engine(&app)
        .thumb_path(id, px.unwrap_or(480))
        .map_err(err)?
        .map(|p| p.to_string_lossy().into()))
}

#[tauri::command]
async fn original_path(app: tauri::State<'_, AppState>, id: i64) -> Result<Value, String> {
    engine(&app).original_path(id).map_err(err)
}

#[tauri::command]
async fn decide(app: tauri::State<'_, AppState>, ids: Vec<i64>, decision: Option<String>, all_copies: Option<bool>) -> Result<Value, String> {
    let n = library::decide(&engine(&app).db, &ids, decision.as_deref(), all_copies.unwrap_or(false)).map_err(err)?;
    Ok(json!({"changed": n}))
}

#[tauri::command]
async fn undo(app: tauri::State<'_, AppState>) -> Result<Value, String> {
    Ok(json!({"changed": library::undo(&engine(&app).db).map_err(err)?}))
}

#[tauri::command]
async fn keeper(app: tauri::State<'_, AppState>, id: i64, similar: Option<bool>) -> Result<Value, String> {
    if similar.unwrap_or(false) {
        library::set_similar_keep(&engine(&app).db, id).map_err(err)?;
    } else {
        library::set_keeper(&engine(&app).db, id).map_err(err)?;
    }
    Ok(json!({"ok": true}))
}

#[tauri::command]
async fn mark_extras(app: tauri::State<'_, AppState>, keys: Vec<String>) -> Result<Value, String> {
    Ok(json!({"changed": library::mark_extras(&engine(&app).db, &keys).map_err(err)?}))
}

#[tauri::command]
async fn mark_similar(app: tauri::State<'_, AppState>, key: String) -> Result<Value, String> {
    Ok(json!({"changed": library::mark_similar_others(&engine(&app).db, &key).map_err(err)?}))
}

#[tauri::command]
async fn keep_all(app: tauri::State<'_, AppState>, key: String) -> Result<Value, String> {
    Ok(json!({"changed": engine(&app).keep_all(&key).map_err(err)?}))
}

#[tauri::command]
async fn mark_folder(app: tauri::State<'_, AppState>, source: i64, dir: String) -> Result<Value, String> {
    Ok(json!({"changed": library::mark_folder(&engine(&app).db, source, &dir).map_err(err)?}))
}

#[tauri::command]
async fn drives_add(app: tauri::State<'_, AppState>, path: String, name: Option<String>) -> Result<Value, String> {
    engine(&app).add_drive(PathBuf::from(path).as_path(), name.as_deref()).map_err(err)
}

#[tauri::command]
async fn drives_remove(app: tauri::State<'_, AppState>, id: i64) -> Result<Value, String> {
    engine(&app).remove_drive(id).map_err(err)?;
    Ok(json!({"ok": true}))
}

#[tauri::command]
async fn drives_order(app: tauri::State<'_, AppState>, ids: Vec<i64>) -> Result<Value, String> {
    engine(&app).reorder(&ids).map_err(err)?;
    Ok(json!({"ok": true}))
}

#[tauri::command]
async fn drives_rename(app: tauri::State<'_, AppState>, id: i64, name: String) -> Result<Value, String> {
    engine(&app).rename_drive(id, &name).map_err(err)?;
    Ok(json!({"ok": true}))
}

#[tauri::command]
async fn drives_pick(app: tauri::AppHandle) -> Result<Value, String> {
    let folder = app.dialog().file().blocking_pick_folder();
    Ok(json!({"path": folder.map(|p| p.to_string())}))
}

#[tauri::command]
async fn set_rule(app: tauri::State<'_, AppState>, source: i64, dir: String, rule: Option<String>) -> Result<Value, String> {
    engine(&app).set_rule(source, &dir, rule.as_deref()).map_err(err)
}

#[tauri::command]
async fn scan(app: tauri::State<'_, AppState>, id: i64) -> Result<Value, String> {
    engine(&app).scan(id).map_err(err)?;
    Ok(json!({"ok": true}))
}

#[tauri::command]
async fn pause(app: tauri::State<'_, AppState>, id: i64) -> Result<Value, String> {
    engine(&app).pause(id);
    Ok(json!({"ok": true}))
}

#[tauri::command]
async fn move_marked(app: tauri::State<'_, AppState>, expected: i64, allow_last: Option<bool>, allow_shots: Option<bool>) -> Result<Value, String> {
    let eng = engine(&app);
    if eng.scanning() {
        return Err("Still reading a drive. Wait for it to finish, or pause it.".into());
    }
    mover::move_marked(&eng.db, expected, allow_last.unwrap_or(false), allow_shots.unwrap_or(false)).map_err(err)
}

#[tauri::command]
async fn restore(app: tauri::State<'_, AppState>, ids: Option<Vec<i64>>) -> Result<Value, String> {
    let eng = engine(&app);
    if eng.scanning() {
        return Err("Still reading a drive. Wait for it to finish, or pause it.".into());
    }
    mover::restore(&eng.db, ids.as_deref()).map_err(err)
}

#[tauri::command]
async fn empty_trash(app: tauri::State<'_, AppState>, expected: i64, allow_last: Option<bool>) -> Result<Value, String> {
    let eng = engine(&app);
    if eng.scanning() {
        return Err("Still reading a drive. Wait for it to finish, or pause it.".into());
    }
    mover::empty(&eng.db, expected, allow_last.unwrap_or(false)).map_err(err)
}

#[tauri::command]
async fn reveal(app: tauri::State<'_, AppState>, id: i64) -> Result<Value, String> {
    let path = browse::original_path(&engine(&app).db, id).map_err(err)?.1;
    export::reveal(&path).map_err(err)
}

#[tauri::command]
async fn copy_out(app: tauri::State<'_, AppState>, id: i64, dest: Option<String>) -> Result<Value, String> {
    export::copy_out(&engine(&app).db, id, dest.as_deref().map(std::path::Path::new)).map_err(err)
}

#[tauri::command]
async fn index_start(app: tauri::State<'_, AppState>) -> Result<Value, String> {
    engine(&app).start_index().map_err(err)
}

#[tauri::command]
async fn clip_enable(app: tauri::State<'_, AppState>) -> Result<Value, String> {
    let eng = engine(&app);
    if !clip::ready(&eng.db.home) {
        return Err(format!(
            "Natural-language search downloads a {} model. Confirm the download in Settings after the model files are in place.",
            clip::status(&eng.db.home, false)["download_label"].as_str().unwrap_or("CLIP")
        ));
    }
    eng.db.set_setting("clip_enabled", "1").map_err(err)?;
    Ok(clip::status(&eng.db.home, true))
}

#[tauri::command]
async fn clip_disable(app: tauri::State<'_, AppState>) -> Result<Value, String> {
    let eng = engine(&app);
    eng.db.set_setting("clip_enabled", "0").map_err(err)?;
    Ok(clip::status(&eng.db.home, false))
}

#[tauri::command]
async fn fav(app: tauri::State<'_, AppState>, ids: Option<Vec<i64>>, id: Option<i64>, on: Option<bool>, toggle: Option<bool>) -> Result<Value, String> {
    let ids = ids.unwrap_or_else(|| id.into_iter().collect());
    if toggle.unwrap_or(false) && ids.len() == 1 {
        return albums::toggle_fav(&engine(&app).db, ids[0]).map_err(err);
    }
    albums::set_fav(&engine(&app).db, &ids, on.unwrap_or(true)).map_err(err)
}

#[tauri::command]
async fn albums_create(app: tauri::State<'_, AppState>, name: String) -> Result<Value, String> {
    albums::create_album(&engine(&app).db, &name).map_err(err)
}

#[tauri::command]
async fn albums_rename(app: tauri::State<'_, AppState>, id: i64, name: String) -> Result<Value, String> {
    albums::rename_album(&engine(&app).db, id, &name).map_err(err)
}

#[tauri::command]
async fn albums_delete(app: tauri::State<'_, AppState>, id: i64) -> Result<Value, String> {
    albums::delete_album(&engine(&app).db, id).map_err(err)
}

#[tauri::command]
async fn albums_add(app: tauri::State<'_, AppState>, id: i64, ids: Vec<i64>) -> Result<Value, String> {
    albums::add_to_album(&engine(&app).db, id, &ids).map_err(err)
}

#[tauri::command]
async fn albums_remove(app: tauri::State<'_, AppState>, id: i64, ids: Vec<i64>) -> Result<Value, String> {
    albums::remove_from_album(&engine(&app).db, id, &ids).map_err(err)
}

fn repo_root() -> PathBuf {
    if let Ok(p) = std::env::var("LUMEN_ROOT") {
        return PathBuf::from(p);
    }
    let mut starts = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        starts.push(cwd);
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            starts.push(dir.to_path_buf());
        }
    }
    for start in starts {
        let mut cur = start;
        for _ in 0..8 {
            if cur.join("photocleanup").is_dir() || cur.join("lumen-sample").is_dir() || (cur.join("Cargo.toml").is_file() && cur.join("app").is_dir()) {
                return cur;
            }
            if !cur.pop() {
                break;
            }
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn open_engine() -> Engine {
    if std::env::var("LUMEN_SAMPLE").ok().as_deref() == Some("1") {
        return sample::open_sample(&repo_root()).expect("sample library");
    }
    Engine::open(lumen_core::default_home()).expect("open Lumen index")
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            app.manage(AppState { engine: Arc::new(open_engine()) });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            state, library_items, timeline, item, on_this_day, pile_items, pile_groups, cameras, points, extent,
            folder_detail, review, trash, log, search, events_list, event_one, albums_list, album_items, favorite_items,
            volumes, tree, thumb_path, original_path, decide, undo, keeper, mark_extras, mark_similar, keep_all,
            mark_folder, drives_add, drives_remove, drives_order, drives_rename, drives_pick, set_rule, scan, pause,
            move_marked, restore, empty_trash, reveal, copy_out, index_start, clip_enable, clip_disable, fav,
            albums_create, albums_rename, albums_delete, albums_add, albums_remove
        ])
        .run(tauri::generate_context!())
        .expect("error while running Lumen");
}
