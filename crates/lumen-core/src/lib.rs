//! Lumen core: scan, index, search, and safe file moves.
//! The Python app in `photocleanup/` remains the behavioral reference.

pub mod albums;
mod awake;
pub mod browse;
pub mod clip;
pub mod closeup;
pub mod dates;
pub mod db;
pub mod decode;
pub mod drives;
pub mod engine;
pub mod error;
pub mod events;
pub mod exif;
pub mod export;
pub mod facenet;
pub mod films;
pub mod hash;
pub mod import;
pub mod indexer;
pub mod library;
pub mod meaning;
pub mod media;
pub mod model;
pub mod mover;
pub mod mp4;
pub mod people;
pub mod phash;
pub mod phone;
pub mod places;
pub mod recommend;
pub mod sample;
pub mod scanner;
pub mod search;
pub mod settings;
pub mod taste;
pub mod thumbs;
pub mod vision;

pub use db::{default_home, python_home, Db};
pub use engine::Engine;
pub use error::{Error, Result};
