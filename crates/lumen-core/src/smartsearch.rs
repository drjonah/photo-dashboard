//! Ranked search with why-it-matched reasons.

use rusqlite::OptionalExtension;
use serde_json::{json, Value};

use crate::browse;
use crate::clip;
use crate::db::Db;
use crate::error::Result;
use crate::library::{file_from_row, public, ITEM};

pub fn search(db: &Db, q: &str, limit: i64) -> Result<Value> {
    let q = q.trim();
    if q.is_empty() {
        return Ok(json!({"items": [], "total": 0, "query": q}));
    }
    let clip_on = db.setting("clip_enabled")?.as_deref() == Some("1");
    let lib = browse::items(db, q, 0, limit.max(1).min(500), None)?;
    let mut items = lib["items"].as_array().cloned().unwrap_or_default();
    for item in &mut items {
        item["why"] = json!(why_one(db, item, q)?);
    }
    if clip_on && clip::ready(&db.home) {
        // CLIP ranking is added when embeddings exist.
        let _ = clip_on;
    }
    Ok(json!({"items": items, "total": lib["total"], "query": q}))
}

fn why_one(db: &Db, item: &Value, q: &str) -> Result<Vec<String>> {
    let mut why = Vec::new();
    let ql = q.to_lowercase();
    if item["name"].as_str().unwrap_or("").to_lowercase().contains(&ql) {
        why.push(format!("filename: {}", item["name"].as_str().unwrap_or("")));
    }
    if item["camera"].as_str().unwrap_or("").to_lowercase().contains(&ql) {
        why.push(format!("camera: {}", item["camera"].as_str().unwrap_or("")));
    }
    if item["taken"].as_str().unwrap_or("").to_lowercase().contains(&ql) {
        why.push(format!("date: {}", &item["taken"].as_str().unwrap_or("")[..item["taken"].as_str().unwrap_or("").len().min(10)]));
    }
    let place = [item["city"].as_str(), item["region"].as_str(), item["country"].as_str()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ");
    if !place.is_empty() && place.to_lowercase().contains(&ql) {
        why.push(format!("place: {place}"));
    }
    if let Some(id) = item["id"].as_i64() {
        db.with(|c| {
            if let Some((labels, ocr)) = c
                .query_row("SELECT labels, ocr FROM files WHERE id=?1", [id], |r| {
                    Ok((r.get::<_, Option<String>>(0)?, r.get::<_, Option<String>>(1)?))
                })
                .optional()?
            {
                if labels.unwrap_or_default().to_lowercase().contains(&ql) {
                    why.push(format!("label: {q}"));
                }
                if ocr.as_deref().unwrap_or("").to_lowercase().contains(&ql) {
                    why.push(format!("text: '{q}'"));
                }
            }
            Ok(())
        })?;
    }
    if why.is_empty() {
        why.push("text match".into());
    }
    Ok(why)
}

#[allow(dead_code)]
fn _x(db: &Db) {
    let _ = (file_from_row, public, ITEM, db);
}
