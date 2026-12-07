#!/usr/bin/env bash
# 편집기 화면(editor/)을 빌드한다 — 결과는 editor/dist/ 정적 파일이고 `video serve`가 그대로 낸다.
set -euo pipefail
cd "$(dirname "$0")/../editor"
pnpm install --frozen-lockfile
pnpm run build
echo "편집기 화면: $(pwd)/dist — 엔진을 다시 띄우면 http://127.0.0.1:<포트>/ 에서 열린다"
