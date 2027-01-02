<div align="center">
  <img src="docs/images/logo.svg" width="96" alt="">
  <h1>Lumen</h1>
  <p>Find your photos and clear out the junk, across all your drives.<br>Runs on your Mac. Photos are never uploaded.</p>
</div>

![The Lumen library](docs/images/library.jpg)

## Features

- **Duplicates:** finds exact copies, on one drive or across several
- **Similar photos:** groups near-identical shots, picks the best one to keep, and compares faces side by side
- **Similar videos:** finds the same recording saved again, such as a smaller copy from a chat app
- **Live photos:** removes the clip and keeps the photo
- **Screenshots:** collects them in one place
- **Month by month:** goes through the rest, with a count of what is left
- **Search:** by place, date, camera, or what is in the picture
- **People:** groups photos by face (optional, 39 MB download)
- **Map and trips:** shows where photos were taken
- **Staging:** nothing is deleted until you review it and confirm

| | |
| --- | --- |
| ![Duplicates](docs/images/duplicates.jpg) | ![Similar photos](docs/images/similar.jpg) |
| ![Map](docs/images/map.jpg) | ![Staging](docs/images/staging.jpg) |

## Install

There is no ready-made download yet, so you build it yourself. You need a Mac with [Rust](https://rustup.rs), [Node](https://nodejs.org) 22.6 or later, and the Xcode command-line tools (`xcode-select --install`). Video thumbnails also need `ffmpeg`.

```
git clone https://github.com/drjonah/photo-dashboard.git
cd photo-dashboard
npm --prefix app install
npm --prefix app run tauri build -- --bundles app
open target/release/bundle/macos/Lumen.app
```

To try it with sample photos first:

```
LUMEN_SAMPLE=1 npm --prefix app run tauri dev
```

## Before you start

Lumen is new and has only been tested on sample photos. Deleting is permanent, so keep a backup and try it on a copied folder first. iPhone support is unfinished and turned off.

## More

- [Guide](docs/GUIDE.md): how cleaning up works, what keeps photos safe, shortcuts
- [Development](docs/DEVELOPMENT.md): code, tests, design notes
