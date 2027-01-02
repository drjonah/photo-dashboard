# Lumen roadmap: iPhone import and local AI

Status: the iPhone part works with a pretend iPhone in the sample library, and was never tried on a real one. The parts of local AI that are built replace what this page planned for them. Both are described in the [README](../README.md). The rest is a plan.
Target: the first releases after the Tauri + Rust + React rewrite ships.
Written January 1, 2027.

## Ground rules

- Lumen deletes from a phone only after each file has a copy on a drive that was just re-read and matched. Cable deletion is permanent.
- A photo counts as "safe" only when a byte-identical copy is confirmed on one of the user's drives (SHA-256 match, as in the drive index).
- Everything runs on the device. No photo, thumbnail or prompt leaves the computer.
- Same features on Mac and Windows.

## Part 1: Plugged-in iPhone (v1.x, first)

Why this comes before backups: when iCloud Photos is on, which is true for most people, Finder and iTunes backups usually don't contain the photo library at all. A plugged-in phone always exposes what's actually on it.

How: Apple's ImageCaptureCore over USB, in `crates/lumen-phone`. It is Mac only. It is used instead of the `idevice` crate because it supports deletion. With iCloud Photos on, the phone blocks deletion over the cable.

What the user sees:
- The phone appears under **Drives** in the sidebar.
- How many photos are only on the phone, how many are on a drive, and how many have a version on a drive that isn't identical.
- **Copy to** a drive (into `From iPhone`) or any folder, keeping originals (HEIC, ProRAW, Live Photo pairs, videos) intact. Copies on a drive join the library.
- **Delete** removes chosen photos from the phone, after each copy was read again and matched.
- Not built: a warning when **Optimize iPhone Storage** is on: some files on the phone are reduced stand-ins and the originals live in iCloud. Those are never counted as safe originals.

Acceptance:
- Phone shows up within a few seconds of trust being granted, and disappears cleanly when unplugged mid-scan without corrupting the index.
- Safe/not-safe counts match a manual hash comparison on a test library.
- Import is resumable and never overwrites an existing file.
- Nothing is deleted from the phone unless every part of the photo has a checked copy (`remove::remove_copied`, with tests).

## Part 2: iPhone backups (later, best-effort)

- Reads Finder/iTunes backups, including encrypted ones when the user provides the backup password (never stored).
- Write an in-house Rust reader for the backup manifest. Do not use `crabapple`, which is GPL.
- On Mac, use a folder picker for the backup folder instead of asking for Full Disk Access.
- Useful for an old phone's backup. Lumen tells the user up front when a backup contains few or no photos because of iCloud Photos.

## Part 3: Local AI (opt-in download)

Engine: llama.cpp through the `llama-cpp-2` crate, with **Qwen3-1.7B** (about 1.28 GB, Apache-2.0) as an opt-in download. Everything sits behind one Rust `Llm` trait so the engine can be swapped. Apple Foundation Models can come later as an optional Mac fast path (it needs a macOS 26 deployment target). Don't depend on Windows Phi Silica, which Microsoft is replacing.

First features:
- **L1 Plain-English search.** "Beach photos from summer 2023 with the dog" becomes visible filter chips (place, date range, object) the user can remove. Target about one second per query. If the model isn't downloaded, the regular search still works.
- **L2 Trip titles.** Better names for auto-detected trips.
- **L3 Cleanup explanations.** A short plain-language reason for each cleanup suggestion ("blurry duplicate of a sharper shot taken 2 seconds later").
- **L6 Best shot.** Pick the best photo among near-duplicates with a small image-aesthetics model, not the chat model.

Later:
- **L4** "Make an album of last summer."
- **L5** Written captions for every photo, with a small vision model (Qwen3-VL-2B or SmolVLM2).
- **L7** Faces. Needs care: the popular InsightFace models are non-commercial only, and face data falls under privacy laws if Lumen is sold.

Sketch of the trait:

```rust
pub trait Llm: Send + Sync {
    fn is_ready(&self) -> bool;
    fn complete(&self, prompt: &str, opts: &GenOptions) -> Result<String, LlmError>;
    /// Constrained to a JSON schema, used by L1 to produce filters.
    fn complete_json(&self, prompt: &str, schema: &serde_json::Value, opts: &GenOptions)
        -> Result<serde_json::Value, LlmError>;
}
```

Acceptance for L1: on a fixed set of test queries, the produced filters match the expected filters, and a malformed model reply falls back to plain keyword search instead of erroring.
