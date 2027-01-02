# Photo cleanup

A dashboard for clearing duplicates, screenshots and unwanted photos off any number of drives.
It runs only on your Mac, and your photos are never uploaded. It makes no outside requests unless you turn on
streets on the map, or you turn on natural-language search.

## Start it

- **Try it safely first:** double-click `try-sample.command`. It makes two pretend drives of made-up photos.
- **Use your own photos:** double-click `start.command`, then add a drive or a folder.

It needs Python 3 and ffmpeg (`brew install ffmpeg`), and nothing else. Close the Terminal window to stop it.
Labels and text in photos also need the Swift compiler that comes with Xcode Command Line Tools (`xcode-select --install`).

Before pointing it at a real drive, copy a few photos to a folder and add that folder.

## How it works

1. **Scan.** Reads every HEIC, JPG, PNG, MOV and MP4. It never changes a file. You can pause, and a rescan
   reads only new or changed files. Drives you have scanned are checked for new photos when the app opens and when
   you plug them in. Unplugged drives stay in the list.
2. **Review.** Four piles: Duplicates, Similar, Screenshots, Everything else. Similar photos look alike
   (resized, re-saved or burst shots) but are not identical. Pick which to keep; moving another needs the same
   approval as a photo with no other copy. In "One at a time", use ← delete,
   → keep, ↓ skip, Z undo, Space to play or pause and Esc to go back. In the grid, select photos and press D or K. Shift-click selects a range.
3. **Move.** Marked files go to a `To Delete (Photo Cleanup)` folder on their own drive. You can restore them.
4. **Empty.** Deletes those files for good, and only when you confirm it.

Drag the drives to reorder them. The first drive keeps its copy of a duplicate, unless another copy has more parts, such as a
Live Photo video. You can choose a different copy for any photo.

## Finding photos

- **Library** shows every indexed photo and video on one timeline, grouped by year, month and day. The date
  list on the right jumps to a month. Capture date comes from the photo or video, or from the file date if
  there isn't one. Photos in the Similar pile still appear here, marked Similar, with the lookalikes listed
  in the viewer.
- **Search** matches the file name, folder, camera, place, city, country, dates such as
  `2024`, `june 2024` or `2023-07-04`, what's in the picture, and text in the photo. Filters still apply, including Similar.
  After a scan, the app reads labels and text with Apple Vision on this Mac, and turns GPS into place names from a
  bundled city list. Nothing from your photos is sent anywhere.
- **Unplugged drives** stay in the library. Thumbnails and details remain; each photo is marked unplugged.
  Open one and it asks you to plug the drive in to open the original. It becomes live when the drive is back.
- **Viewer.** Click a photo in the library. ←/→ move, scroll or pinch to zoom, drag to pan, Esc closes.
  Reveal in Finder, Copy to Desktop (a copy, never a move, and never overwriting) and Share are on the side.
  Press F or the heart to favorite a photo.
- **Events and trips.** Photos are grouped by time gaps and place. A trip is a run of photos away from
  your most common home area. An event is a dense cluster in a short window. Names look like
  "San Diego, Nov 2022". Unplugged drives still appear, using kept thumbnails.
- **Favorites and albums.** Hearts and albums live only in the index. They follow a photo by content
  hash, so a rescan or a move into To Delete and back keeps them. Search `fav` or `album:Name`, or type
  the album name.
- **On this day.** Photos from this calendar date in past years, grouped by year. On 28 February of a
  non-leap year, 29 February photos from leap years are included.
- **Drives** show free space and how much is photos, duplicates, screenshots and everything else.
- **Folders**, under Duplicates, lists folders that are mostly copies and compares them side by side.
- **Filters** narrow a pile by camera, place, type, size, date or folder.
- **Map** shows photos and videos that saved a location. "Show streets" loads map pictures from OpenStreetMap,
  which can then see which areas you look at, but never your photos. It stays off until you turn it on.
- **Natural-language search** is off until you turn it on. It then downloads a CLIP model and the packages
  it needs, about 920 MB in total, so you can type things like "kid on a beach at sunset". That download is the only
  extra network request, and it happens only after you confirm the size. The model and the photo fingerprints stay
  on this Mac. The rest of the app still needs only Python 3 and ffmpeg.

## Safety rules

- Files are called identical only after both are read in full and match. Photos that only look alike are never treated as copies.
- Before an extra copy moves, it and the kept copy are both read in full again. If the kept copy is missing,
  changed or unplugged, nothing moves.
- Photos with no other copy need a separate approval.
- Protected folders can't be marked or moved. Apple Photos libraries, hidden files and links are ignored.
- Nothing is ever overwritten. Live Photos, edits and their videos move together.
- Every move and delete is listed under History.

## For development

    python3 -m photocleanup --sample --no-open
    python3 -m unittest discover -s tests

The index and thumbnails (up to about 1 GB) live in `~/Library/Application Support/Photo Cleanup`.
Set `PHOTO_CLEANUP_HOME` to use another folder. Set `PHOTO_CLEANUP_THUMB_CAP` to change the thumbnail
cache size in bytes. Thumbnails of photos still in the index are kept ahead of unused pictures, so
unplugged drives stay browsable.

| File | Job |
| --- | --- |
| `scanner.py` | Read-only scan of a drive |
| `library.py` | Grouping, duplicates, similar photos, piles, decisions |
| `browse.py` | Library timeline, item lookup and On this day |
| `events.py` | Trips and events from time gaps, home area and place |
| `albums.py` | Favorites and albums, keyed by content hash |
| `search.py` | One search over names, folders, cameras, places, dates, labels, text and city names |
| `export.py` | Reveal in Finder and copy to the Desktop, never moving or overwriting |
| `mover.py` | The only code that moves or deletes files |
| `server.py`, `web/` | Local server and the dashboard |
| `vision.py`, `native/vision.swift` | On-device labels and text, compiled with `swiftc` on first run |
| `places.py`, `data/` | Offline city lookup from GeoNames |
| `indexer.py` | Background labels, places and optional CLIP fingerprints |
| `smartsearch.py` | One search across every source, with why each photo matched |
| `clipsearch.py` | Optional local CLIP model, downloaded only when turned on |

- [Roadmap: iPhone import and local AI](docs/ROADMAP-iphone-and-local-ai.md)
