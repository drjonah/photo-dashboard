//! Run the Python engine and the Rust engine on the same folders and compare.

use lumen_core::engine::Engine;
use std::fs;
use std::path::Path;
use std::process::Command;

fn put(path: &Path, data: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}

#[test]
fn rust_and_python_agree_on_duplicates_and_screenshots() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("A");
    let b = tmp.path().join("B");
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    put(&a.join("keep.jpg"), b"identical-bytes-for-parity");
    put(&b.join("copy.jpg"), b"identical-bytes-for-parity");
    put(&a.join("only.jpg"), b"unique");

    let py_home = tmp.path().join("py-home");
    let script = format!(
        r#"
import os, sys
sys.path.insert(0, {root:?})
os.environ['PHOTO_CLEANUP_HOME'] = {home:?}
from photocleanup.server import App
app = App({home:?})
for p in ({a:?}, {b:?}):
    sid = app.add_drive(p)['id']
    app.scan(sid)
    while sid in app.scanner.jobs:
        pass
rows = [dict(r) for r in app.db.all('SELECT name, copies, is_extra, shot FROM files WHERE parent IS NULL ORDER BY name, source')]
import json
print(json.dumps(rows))
"#,
        root = std::env::current_dir().unwrap().parent().and_then(|p| p.parent()).unwrap_or(Path::new(".")).join(""),
        home = py_home,
        a = a,
        b = b,
    );
    // The crate lives at crates/lumen-core; repo root is two levels up from CARGO_MANIFEST_DIR.
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let py_home = tmp.path().join("py-home");
    let out = Command::new("python3")
        .arg("-c")
        .arg(format!(
            r#"
import os, sys, json, time
sys.path.insert(0, {repo:?})
from photocleanup.server import App
app = App({home:?})
for p in ({a:?}, {b:?}):
    sid = app.add_drive(str(p))['id']
    app.scan(sid)
    while sid in app.scanner.jobs:
        time.sleep(0.01)
rows = [dict(name=r['name'], copies=r['copies'], is_extra=r['is_extra'], shot=r['shot']) for r in app.db.all('SELECT name, copies, is_extra, shot FROM files WHERE parent IS NULL ORDER BY name, source')]
print(json.dumps(rows))
"#,
            repo = repo,
            home = py_home,
            a = a,
            b = b,
        ))
        .output()
        .expect("python3");
    assert!(out.status.success(), "python failed: {}", String::from_utf8_lossy(&out.stderr));
    let py: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();

    let engine = Engine::open(tmp.path().join("rs-home")).unwrap();
    for p in [&a, &b] {
        let id = engine.add_drive(p, None).unwrap()["id"].as_i64().unwrap();
        engine.scan_blocking(id).unwrap();
    }
    let rs: Vec<serde_json::Value> = engine.db.with(|c| {
        let mut stmt = c.prepare("SELECT name, copies, is_extra, shot FROM files WHERE parent IS NULL ORDER BY name, source").unwrap();
        let rows = stmt
            .query_map([], |r| {
                Ok(serde_json::json!({
                    "name": r.get::<_, String>(0)?,
                    "copies": r.get::<_, i64>(1)?,
                    "is_extra": r.get::<_, i64>(2)?,
                    "shot": r.get::<_, i64>(3)?,
                }))
            })
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        Ok(rows)
    }).unwrap();
    assert_eq!(py, serde_json::Value::Array(rs));
    let _ = script;
}
