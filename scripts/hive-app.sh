#!/usr/bin/env bash
# 하이브 앱 시작 스크립트 — 하이브가 주는 환경 값을 엔진의 일반 설정으로 잇고 stdio MCP + REST·편집기 화면을 한 프로세스로 띄운다.
# 엔진 코드는 하이브 이름을 모른다. 값이 없으면 엔진 기본값을 쓴다.
set -euo pipefail
cd "$(dirname "$0")/.."
[ -n "${HIVE_APP_DATA:-}" ] && export VIDEO_DATA_DIR="$HIVE_APP_DATA/video-engine"
[ -n "${HIVE_APP_PORT:-}" ] && export VIDEO_PORT="$HIVE_APP_PORT"
[ -n "${HIVE_APP_ORIGIN:-}" ] && export VIDEO_ALLOWED_ORIGINS="$HIVE_APP_ORIGIN"
[ -n "${HIVE_APP_API:-}" ] && export VIDEO_NOTIFY_URL="${HIVE_APP_API%/}/v1/notify"
[ -n "${HIVE_APP_TOKEN:-}" ] && export VIDEO_NOTIFY_TOKEN="$HIVE_APP_TOKEN"
# 릴리스 묶음은 bin/video, 폴더 설치(개발 모드)는 engine/target/release/video.
BIN=bin/video
[ -x "$BIN" ] || BIN=engine/target/release/video
exec "$BIN" mcp --with-http --base .
