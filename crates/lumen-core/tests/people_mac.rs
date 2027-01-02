//! Finds and tells apart real pictures of made-up people, with Apple's face detection and the real
//! model: LUMEN_FACES=<the model file>
#![cfg(target_os = "macos")]

use lumen_core::facenet::Faces;
use lumen_core::{people, vision, Engine};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

fn pictures() -> PathBuf {
    // Another folder can be tried, with files named after who is in them, like `anna-1.jpg`.
    std::env::var("LUMEN_PEOPLE").map(PathBuf::from).unwrap_or_else(|_| Path::new(env!("CARGO_MANIFEST_DIR")).join("data/people"))
}

#[test]
fn everyone_is_found_once() {
    let Ok(model) = std::env::var("LUMEN_FACES") else {
        eprintln!("skipped: no model");
        return;
    };
    let tmp = tempfile::tempdir().unwrap();
    let (home, drive) = (tmp.path().join("home"), tmp.path().join("A"));
    std::fs::create_dir_all(home.join("faces")).unwrap();
    std::fs::create_dir_all(&drive).unwrap();
    std::os::unix::fs::symlink(&model, home.join("faces/sface.onnx")).unwrap();
    let net = Faces::load(Path::new(&model)).unwrap();
    let mut seen: Vec<(String, Vec<f32>)> = vec![];
    let mut files: Vec<PathBuf> = std::fs::read_dir(pictures()).unwrap().map(|f| f.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "jpg")).collect();
    files.sort();
    for f in &files {
        let name = f.file_stem().unwrap().to_string_lossy().to_string();
        std::fs::copy(f, drive.join(f.file_name().unwrap())).unwrap();
        let (looked, found) = (std::time::Instant::now(), vision::faces(f).unwrap());
        let Some((img, found)) = found else {
            println!("{name}: nobody found");
            continue;
        };
        let (looked, read) = (looked.elapsed(), std::time::Instant::now());
        for face in &found {
            seen.push((name.clone(), net.read(&img, &face.points).unwrap().to_vec()));
        }
        println!("{name}: {} found in {looked:.1?}, read in {:.1?}, clear {:.2}", found.len(), read.elapsed(), found[0].clear);
    }
    let who = |name: &str| name.split('-').next().unwrap().to_string();
    let (mut same, mut others) = (vec![], vec![]);
    for (i, (a, v)) in seen.iter().enumerate() {
        for (b, w) in &seen[..i] {
            let alike: f32 = v.iter().zip(w).map(|(a, b)| a * b).sum();
            if who(a) == who(b) { &mut same } else { &mut others }.push(alike);
        }
    }
    let about = |v: &mut Vec<f32>| {
        v.sort_by(f32::total_cmp);
        format!("{:.2} on average, {:.2} to {:.2}", v.iter().sum::<f32>() / v.len() as f32, v[0], v[v.len() - 1])
    };
    println!("same person: {}\nother people: {}", about(&mut same), about(&mut others));

    let e = Engine::open(&home).unwrap();
    e.use_people(true).unwrap();
    let id = e.add_drive(&drive, None).unwrap()["id"].as_i64().unwrap();
    e.scan_blocking(id).unwrap();
    assert_eq!(e.state().unwrap()["analysis_left"], 0);
    let mut groups: HashMap<i64, Vec<String>> = HashMap::new();
    e.db.with(|c| {
        let mut stmt = c.prepare("SELECT b.person, files.name FROM faces f JOIN bunches b ON b.id=f.bunch JOIN files ON files.quick=f.quick")?;
        for r in stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
            let (person, name) = r?;
            groups.entry(person).or_default().push(name);
        }
        Ok(())
    })
    .unwrap();
    for g in groups.values() {
        println!("{g:?}");
    }
    let everyone: std::collections::HashSet<String> = files.iter().map(|f| who(&f.file_stem().unwrap().to_string_lossy())).collect();
    assert!(groups.values().all(|g| g.iter().all(|n| who(n) == who(&g[0]))), "two people were mixed up");
    assert_eq!(people::list(&e.db).unwrap().len(), everyone.len());
}
