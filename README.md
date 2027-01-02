# Lumen

A desktop photo library for finding pictures and clearing duplicates, screenshots, and unwanted shots off any number of drives. It runs on this Mac. Photos are never uploaded.

The previous Python app remains in `photocleanup/` as the behavioral reference.

## Start it

- **Try sample drives:** from the repo root, `LUMEN_SAMPLE=1 npm --prefix app run tauri dev`
- **Use your own photos:** `npm --prefix app run tauri dev`, then add a folder on Drives.

A release build is `npm --prefix app run tauri build`. The app bundle is `Lumen.app`. Sample mode for a packaged build: `LUMEN_SAMPLE=1 LUMEN_ROOT="$PWD" ./target/release/bundle/macos/Lumen.app/Contents/MacOS/lumen`.

Needs the Xcode command-line tools. ffmpeg is used for video thumbnails; a copy next to the app binary is preferred, otherwise `ffmpeg` on `PATH`. To ship the sidecar, copy an LGPL `ffmpeg` and `ffprobe` into `Lumen.app/Contents/MacOS/`.

Before pointing Lumen at a real drive, copy a few photos to a folder and add that folder.

## How it works

1. **Scan.** Reads HEIC, JPG, PNG, MOV and MP4. Scanning never changes a file. Pause is allowed. A rescan reads only new or changed files. Unplugged drives stay in the list.
2. **Review.** Four piles: Duplicates, Similar, Screenshots, Everything else. Files are identical only after a full SHA-256 match. Similar photos look alike but are not identical, so moving one still needs last-copy approval.
3. **Move.** Marked files go to `To Delete (Photo Cleanup)` on their own drive. Restore puts them back. Nothing is overwritten.
4. **Empty.** Deletes those files for good, and only after you confirm.

The first drive in the list keeps its copy of a duplicate, unless another copy has more parts, such as a Live Photo video.

## Finding photos

- **Library** is a timeline by year, month, and day.
- **Search** matches file name, folder, camera, place, dates, labels, and text in the photo.
- **Unplugged drives** stay browsable from kept thumbnails.
- **Viewer.** Arrow keys move, F favorites, Esc closes. Reveal in Finder and Copy to Desktop never move or overwrite.
- **Events, favorites, albums, On this day, and the map** read the same index.
- **Vision and places** run on this Mac after a scan. CLIP stays off until you turn it on.

On first launch, Lumen imports an existing Photo Cleanup index from `~/Library/Application Support/Photo Cleanup` into `~/Library/Application Support/Lumen` when the Lumen index is empty.

## Safety

- Identical means a full hash match, not a quick hash alone.
- Last copies need a separate approval.
- Protected folders cannot be marked.
- Moves and restores never overwrite.
- Empty asks for confirmation.

## Tests

```
cargo test -p lumen-core
python3 -m unittest discover -s tests
```

- [Roadmap: iPhone import and local AI](docs/ROADMAP-iphone-and-local-ai.md)
