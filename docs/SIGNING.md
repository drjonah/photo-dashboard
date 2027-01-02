# Signing and notarizing Lumen

Lumen is a Tauri 2 app. Unsigned local builds are enough for development.

## macOS

1. Join the Apple Developer Program and create a Developer ID Application certificate.
2. Set the signing identity:

```
export APPLE_SIGNING_IDENTITY="Developer ID Application: Your Name (TEAMID)"
```

3. Build:

```
npm --prefix app run tauri build
```

4. Notarize the `.app` or `.dmg` with `notarytool`, then staple.

Hardened runtime is required for notarization. If Gatekeeper blocks an unsigned build, right-click the app and choose Open.

## Windows

Sign `Lumen.exe` and the installer with an Authenticode certificate (`signtool sign`). SmartScreen reputation builds over time.

## ffmpeg sidecar

Video thumbnails look for `ffmpeg` next to the app binary, then on `PATH`. If you bundle ffmpeg, ship the LGPL build and its license text beside the binary. Do not ship a GPL ffmpeg build inside the app bundle.

## What this repo does not store

No Apple ID, certificate, or notarization password belongs in git.
