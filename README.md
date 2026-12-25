# Photo cleanup

A dashboard for clearing duplicates, screenshots and unwanted photos off any number of drives.
It runs only on your Mac. Nothing is uploaded, and it makes no outside requests.

## Start it

- **Try it safely first:** double-click `try-sample.command`. It makes two pretend drives of made-up photos.
- **Use your own photos:** double-click `start.command`, then add a drive or a folder.

It needs Python 3 and ffmpeg (`brew install ffmpeg`), and nothing else. Close the Terminal window to stop it.

Before pointing it at a real drive, copy a few photos to a folder and add that folder.

## How it works

1. **Scan.** Reads every HEIC, JPG, PNG, MOV and MP4. It never changes a file. You can pause, and a rescan
   reads only new or changed files. Unplugged drives stay in the list.
2. **Review.** Three piles: Duplicates, Screenshots, Everything else. In "One at a time", use ← delete,
   → keep, ↓ skip, Z undo and Space to play or pause. In the grid, select photos and press D or K. Shift-click selects a range.
3. **Move.** Marked files go to a `To Delete (Photo Cleanup)` folder on their own drive. You can restore them.
4. **Empty.** Deletes those files for good, and only when you confirm it.

The highest drive in the list keeps its copy of a duplicate, unless another copy has more parts, such as a
Live Photo video. You can choose a different copy for any photo.

## Safety rules

- Files are called identical only after both are read in full and match.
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
Set `PHOTO_CLEANUP_HOME` to use another folder.

| File | Job |
| --- | --- |
| `scanner.py` | Read-only scan of a drive |
| `library.py` | Grouping, duplicates, piles, decisions |
| `mover.py` | The only code that moves or deletes files |
| `server.py`, `web/` | Local server and the dashboard |
