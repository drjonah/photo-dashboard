# Lumen

A desktop photo library for finding pictures and clearing out duplicates, screenshots and unwanted shots on any number of drives. Everything runs on this computer, and photos are never uploaded.

## Start it

| | |
| --- | --- |
| Look around with made-up photos | `LUMEN_SAMPLE=1 npm --prefix app run tauri dev` |
| Use your own photos | `npm --prefix app run tauri dev`, then add a folder on Drives |
| Build the app | `npm --prefix app run tauri build -- --bundles app` |

Run `npm --prefix app install` once first. The build ends up in `target/release/bundle/macos/Lumen.app`.

It needs Rust, Node 22.6 or later and the Xcode command-line tools. Pictures of videos also need `ffmpeg`, next to the app's program or on the `PATH`.

The sample library is drawn the first time and kept in `~/Library/Application Support/Lumen Sample`. Set `LUMEN_SAMPLE_DIR` to keep it somewhere else. It never reads your own library.

Before pointing Lumen at a real drive, copy a few photos to a folder and try that.

## How it works

1. **Scan.** Reads the photos and videos in the folders you add. Scanning never changes a file. A later scan reads only what is new or changed.
2. **Review.** Duplicates, Similar, Screenshots, and Everything else. Mark what should go.
3. **Move.** Marked files move to `To Delete (Photo Cleanup)` on their own drive, and can be put back from there.
4. **Delete.** Only what is in To Delete can be deleted for good, and only after you confirm the total.

The highest drive in the list keeps its copy of a duplicate, unless another copy has more parts, such as the video of a live photo.

The library shows one of each photo, however many copies there are. Unplugged drives stay in it, with the small pictures that were kept.

## What keeps photos safe

All changes to files on drives are in [`mover.rs`](crates/lumen-core/src/mover.rs).

- Two files are duplicates only when their whole contents match (SHA-256). Similar photos are never treated as copies.
- Before a duplicate moves, it and the copy being kept are both read in full again. Before it is deleted for good, the surviving copy is read once more. A copy on an unplugged drive doesn't count.
- A photo with no other copy has to be approved separately, both to move and to delete.
- Protected folders can't be marked. Nothing is ever overwritten.
- A move is written down before it happens, so a crash or a pulled cable can't lose track of a file.
- Every move, restore and deletion is listed under Activity.

## iPhone

A plugged-in iPhone shows up under Drives: look through it, copy photos to a drive or folder, and delete the ones that have a copy. It goes over the cable, without iCloud.

- Deleting over the cable is permanent, so a photo goes only when every part of it has a copy that was just read in full and matched. This includes the clip of a live photo.
- With iCloud Photos on, the iPhone refuses to be cleared over the cable.
- It needs a Mac.

**This was never tried on a real iPhone.** The sample library has a pretend one. To look for a real one, start the app with `LUMEN_PHONE=1`.

## Finding photos

Search understands file names, folders, cameras, places, dates, what is in the picture, and text in it: `beach`, `tokyo april 2024`, `receipt`. Filters, the map, trips, favorites, albums and On this day use the same index.

The map is drawn on this computer. Its optional street view loads tiles from openfreemap.org, and is off until you turn it on.

| Key | |
| --- | --- |
| `/` | search |
| arrows, `Enter` | move, open |
| `D`, `K` | mark for deletion, keep |
| `F` | favorite |
| `X`, `⌘A` | select, select all |
| `I` | details, in the viewer |
| `Z`, `⌘Z` | undo the last mark |
| `Esc` | back |

## Code

| | |
| --- | --- |
| `crates/lumen-core` | The engine: scanning, comparing, searching, moving |
| `crates/lumen-phone` | Talks to an iPhone: listing, copying, deleting |
| `app/src-tauri` | The window, and the commands the interface can call |
| `app/src` | The interface (React) |
| `photocleanup/` | The Python app Lumen replaces, kept for comparison |

The first time it opens, Lumen brings over the index of the Python app if there is one.

## Tests

```
cargo test -p lumen-core -p lumen-phone
npm --prefix app test
npm --prefix app run lint
python3 -m unittest discover -s tests
```

To go through the real window with made-up photos, give it a new folder whose name ends in `-window-test`. It moves files there and puts them back.

```
npm --prefix app run build
cargo run -p lumen --example window --features tauri/custom-protocol -- /tmp/lumen-window-test
```

`cargo run --release -p lumen-core --example speed` times every page on a library of 100,000 made-up entries.

## More

- [Design notes](docs/DESIGN.md)
- [Signing](docs/SIGNING.md)
- [Roadmap: iPhone import and local AI](docs/ROADMAP-iphone-and-local-ai.md)
