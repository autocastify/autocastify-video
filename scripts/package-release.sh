#!/usr/bin/env bash
# 릴리스 묶음을 만든다 — 이 PC의 OS·아키텍처용 `dist/autocastify-video-engine-<os>-<arch>.tar.gz` + `.sha256`.
# 엔진(release)·편집기 화면을 빌드해 bin/video·editor/dist/·assets/fonts/를 담는다. 필요 도구: cargo·pnpm.
set -euo pipefail
cd "$(dirname "$0")/.."
for t in cargo pnpm; do command -v "$t" >/dev/null || { echo "필요한 도구가 없다: $t" >&2; exit 1; }; done

case "$(uname -s)" in
  Darwin) os=darwin ;;
  Linux) os=linux ;;
  *) echo "지원하지 않는 OS: $(uname -s)" >&2; exit 1 ;;
esac
case "$(uname -m)" in
  arm64|aarch64) arch=arm64 ;;
  x86_64|amd64) arch=amd64 ;;
  *) echo "지원하지 않는 아키텍처: $(uname -m)" >&2; exit 1 ;;
esac

name="autocastify-video-engine-$os-$arch"
stage="dist/stage/$name"

(cd engine && cargo build --release)
scripts/build-editor.sh

rm -rf dist/stage "dist/$name.tar.gz" "dist/$name.tar.gz.sha256"
mkdir -p "$stage/bin" "$stage/editor" "$stage/assets"
cp engine/target/release/video "$stage/bin/video"
cp -R editor/dist "$stage/editor/dist"
cp -R assets/fonts "$stage/assets/fonts"
chmod 755 "$stage/bin/video"

COPYFILE_DISABLE=1 tar -czf "dist/$name.tar.gz" -C "$stage" bin editor assets
(cd dist && { sha256sum "$name.tar.gz" 2>/dev/null || shasum -a 256 "$name.tar.gz"; } > "$name.tar.gz.sha256")
rm -rf dist/stage
echo "묶음: $(pwd)/dist/$name.tar.gz"
cat "dist/$name.tar.gz.sha256"
