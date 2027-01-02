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
2. **Review.** Go through Duplicates, Similar, Screenshots, Suggested and Everything else, and stage what should go.
3. **Staging.** Staged photos wait together. Nothing has changed on the drives yet, and any of them can be taken back.
4. **Delete.** One button deletes everything in Staging for good, after saying how many photos exist nowhere else.

The highest drive in the list keeps its copy of a duplicate, unless another copy has more parts, such as the video of a live photo.

The library shows one of each photo, however many copies there are. Unplugged drives stay in it, with the small pictures that were kept.

## What keeps photos safe

All changes to files on drives are in [`mover.rs`](crates/lumen-core/src/mover.rs).

- Two files are duplicates only when their whole contents match (SHA-256). Similar photos are never treated as copies.
- Before a duplicate is deleted, it and the copy being kept are both read in full again. A copy on an unplugged drive doesn't count.
- Photos with no other copy are counted apart, and can be left out with one click when the rest is deleted.
- Protected folders can't be staged. Nothing is ever overwritten.
- A file moves to `To Delete (Photo Cleanup)` on its own drive just before it is deleted, and that is written down first. If a crash or a pulled cable cuts a deletion short, what was left there shows up in Staging and can be put back.
- Every move, restore and deletion is listed under Activity.

## iPhone

A plugged-in iPhone shows up under Drives: look through it, copy photos to a drive or folder, and delete the ones that have a copy. It goes over the cable, without iCloud.

- Deleting over the cable is permanent, so a photo goes only when every part of it has a copy that was just read in full and matched. This includes the clip of a live photo.
- With iCloud Photos on, the iPhone refuses to be cleared over the cable.
- It needs a Mac.

**This was never tried on a real iPhone.** The sample library has a pretend one. To look for a real one, start the app with `LUMEN_PHONE=1`.

## Finding photos

Of similar photos, Lumen picks the one to keep by picture quality, clear faces and sharpness, as measured by macOS 15 or later. Suggested holds photos that look weak or only practical. It never stages anything by itself, and it leaves out favorites, album photos and photos where it sees people. Each suggestion says what it is based on.

Search understands file names, folders, cameras, places, dates, what is in the picture, and text in it: `beach`, `tokyo april 2024`, `receipt`. Filters, the map, trips, favorites, albums and On this day use the same index.

Search by description finds `a dog on the beach` by what photos look like. It is off until you turn it on in Settings. It then downloads a 606 MB model from Hugging Face once ([CLIP ViT-B/32 by LAION](https://huggingface.co/laion/CLIP-ViT-B-32-DataComp.XL-s13B-b90K), MIT license) and keeps 300 MB of it. Nothing about your photos is sent. With it on, Suggested also learns from what you keep and delete, once there are at least 200 choices and it has proved right on them. To keep learning from photos that are gone, it keeps a list of 512 numbers for each, never the picture.

People groups photos by face, and you say who it is. Giving two groups the same name joins them. It is off until you turn it on, under People or in Settings, which downloads a 39 MB model once ([SFace from OpenCV](https://huggingface.co/opencv/face_recognition_sface), Apache 2.0 license). A name works in any search, such as `anna beach`. Faces and names stay in the index on this computer. Turning it off forgets all of them. Needs macOS.

The map is drawn on this computer. Its optional street view loads tiles from openfreemap.org, and is off until you turn it on.

| Key | |
| --- | --- |
| `/` | search |
| arrows, `Enter` | move, open |
| `D`, `K` | stage for deletion, keep |
| `F` | favorite |
| `X`, `⌘A` | select, select all |
| `I` | details, in the viewer |
| `Z`, `⌘Z` | undo the last choice |
| `Esc` | back |
| `⌘,` | settings |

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

To go through the real window with made-up photos, give it a new folder whose name ends in `-window-test`. It deletes files there.

```
npm --prefix app run build
cargo run -p lumen --example window --features tauri/custom-protocol -- /tmp/lumen-window-test
```

The model itself is tested when you point to a copy of it and a folder of JPEGs. The first search has to find something.

```
LUMEN_MODEL=<folder> LUMEN_PICS=<folder> LUMEN_SEARCH="a dog|a red car" cargo test --release -p lumen-core --test meaning -- --nocapture
```

To test People with the real model, point to a copy of it. It has to tell apart the four made-up people in the sample library.

```
LUMEN_FACES=<face_recognition_sface_2021dec.onnx> cargo test --release -p lumen-core --test people_mac -- --nocapture
```

`cargo run --release -p lumen-core --example speed` times every page on a library of 100,000 made-up entries.

## More

- [Design notes](docs/DESIGN.md)
- [Signing](docs/SIGNING.md)
- [Roadmap: iPhone import and local AI](docs/ROADMAP-iphone-and-local-ai.md)
