#!/usr/bin/env bash
# 릴리스 묶음을 만든다 — 이 PC의 OS·아키텍처용 `dist/autocastify-video-<GOOS>-<GOARCH>.zip` + `.sha256`.
# 엔진(release)·편집기 화면을 빌드해 스테이징 폴더에 놓고 zip으로 묶는다(실행 비트 유지, 심링크 없음).
# 필요 도구: cargo·pnpm·python3. 실행 때는 ffmpeg·ffprobe가 따로 있어야 한다(hive-app.json `requires`).
set -euo pipefail
cd "$(dirname "$0")/.."
for t in cargo pnpm python3; do command -v "$t" >/dev/null || { echo "필요한 도구가 없다: $t" >&2; exit 1; }; done

case "$(uname -s)" in
  Darwin) GOOS=darwin ;;
  Linux) GOOS=linux ;;
  *) echo "지원하지 않는 OS: $(uname -s) (윈도우 묶음은 없다 — 시작 스크립트가 bash)" >&2; exit 1 ;;
esac
case "$(uname -m)" in
  arm64|aarch64) GOARCH=arm64 ;;
  x86_64|amd64) GOARCH=amd64 ;;
  *) echo "지원하지 않는 아키텍처: $(uname -m)" >&2; exit 1 ;;
esac

ID=$(python3 -c 'import json;print(json.load(open("hive-app.json"))["id"])')
NAME="$ID-$GOOS-$GOARCH"
OUT=dist
STAGE="$OUT/stage/$NAME"

(cd engine && cargo build --release)
scripts/build-editor.sh

rm -rf "$OUT/stage" "$OUT/$NAME.zip" "$OUT/$NAME.zip.sha256"
mkdir -p "$STAGE/scripts" "$STAGE/bin" "$STAGE/editor" "$STAGE/assets"
cp hive-app.json "$STAGE/"
cp scripts/hive-app.sh "$STAGE/scripts/"
cp engine/target/release/video "$STAGE/bin/video"
cp -R editor/dist "$STAGE/editor/dist"
cp -R assets/fonts "$STAGE/assets/fonts"
chmod 755 "$STAGE/scripts/hive-app.sh" "$STAGE/bin/video"

python3 -I - "$STAGE" "$OUT/$NAME.zip" <<'PY'
import os, sys, zipfile
stage, out = sys.argv[1], sys.argv[2]
entries = []
for root, dirs, files in os.walk(stage):
    dirs.sort()
    for f in sorted(files):
        p = os.path.join(root, f)
        if os.path.islink(p):
            sys.exit("심링크는 묶음에 넣지 않는다: " + p)
        entries.append((os.path.relpath(p, stage).replace(os.sep, "/"), p))
# hive-app.json이 맨 위, 실행물이 그다음.
first = ["hive-app.json", "scripts/hive-app.sh", "bin/video"]
entries.sort(key=lambda e: (first.index(e[0]) if e[0] in first else len(first), e[0]))
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
    for arc, p in entries:
        zi = zipfile.ZipInfo(arc, date_time=(2020, 1, 1, 0, 0, 0))
        zi.create_system = 3
        zi.external_attr = (os.stat(p).st_mode & 0o777) << 16
        zi.compress_type = zipfile.ZIP_DEFLATED
        with open(p, "rb") as fh:
            z.writestr(zi, fh.read())
PY

(cd "$OUT" && { sha256sum "$NAME.zip" 2>/dev/null || shasum -a 256 "$NAME.zip"; } > "$NAME.zip.sha256")
rm -rf "$OUT/stage"
echo "묶음: $(pwd)/$OUT/$NAME.zip"
cat "$OUT/$NAME.zip.sha256"
