#!/bin/bash
# Double-click to try Photo cleanup on made-up photos. Your own photos are not touched.
cd "$(dirname "$0")" || exit 1
for tool in python3 ffmpeg ffprobe; do
  command -v "$tool" >/dev/null || PATH="/opt/homebrew/bin:/usr/local/bin:$PATH"
  command -v "$tool" >/dev/null || { echo "Photo cleanup needs $tool. Install it with: brew install ${tool/ffprobe/ffmpeg}"; read -r; exit 1; }
done
exec python3 -m photocleanup --sample --port 8766 "$@"
