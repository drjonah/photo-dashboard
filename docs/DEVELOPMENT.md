# Developing Lumen

## Run and build

| | |
| --- | --- |
| Look around with made-up photos | `LUMEN_SAMPLE=1 npm --prefix app run tauri dev` |
| Use your own photos | `npm --prefix app run tauri dev`, then add a folder on Drives |
| Build the app | `npm --prefix app run tauri build -- --bundles app` |

Run `npm --prefix app install` once first. The build ends up in `target/release/bundle/macos/Lumen.app`.

It needs Rust, Node 22.6 or later and the Xcode command-line tools. Pictures of videos also need `ffmpeg`, next to the app's program or on the `PATH`.

The sample library is drawn the first time and kept in `~/Library/Application Support/Lumen Sample`. Set `LUMEN_SAMPLE_DIR` to keep it somewhere else. It never reads your own library.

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

To see how far eyes are open in a folder of JPEGs, as macOS finds them:

```
LUMEN_EYES=<folder> cargo test --release -p lumen-core --test closeup_mac -- --nocapture
```

`cargo run --release -p lumen-core --example speed` times every page on a library of 100,000 made-up entries.

## More

- [Design notes](DESIGN.md)
- [Signing](SIGNING.md)
- [Roadmap: iPhone import and local AI](ROADMAP-iphone-and-local-ai.md)
