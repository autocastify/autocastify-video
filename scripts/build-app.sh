#!/usr/bin/env bash
# 하이브 앱 설치본을 만든다 — 엔진(release)과 편집기 화면. 필요 도구: cargo·node(pnpm)·ffmpeg.
# 끝나면 이 폴더 그대로 하이브 앱으로 설치한다(hivectl app install <폴더>).
set -euo pipefail
cd "$(dirname "$0")/.."
for t in cargo pnpm ffmpeg ffprobe; do command -v "$t" >/dev/null || { echo "필요한 도구가 없다: $t" >&2; exit 1; }; done
(cd engine && cargo build --release)
scripts/build-editor.sh
echo "설치본 준비됨: $(pwd) — hivectl app install $(pwd)"
