# autocastify-video

JSON 장면 문서 하나에서 MP4를 화면 없이 직접 그리는 네이티브 영상 합성 엔진(Rust). CPU만으로 끝까지 돌고, 제어 표면은 CLI·HTTP·MCP이며, 말 한 줄로 AI에게 영상을 만들고 고치게 하는 편집기 화면이 함께 들어 있다.

- 설계: [docs/design.md](docs/design.md) · 편집기: [docs/editor.md](docs/editor.md) · 기준 영상 기법 표: [docs/reference-techniques.md](docs/reference-techniques.md)
- 문서 스키마: [schema/videodoc.v1.schema.json](schema/videodoc.v1.schema.json) · 예시 [examples/intro-first.json](examples/intro-first.json)
- 기여 규칙: [AGENTS.md](AGENTS.md)

## 빌드

필요 도구: cargo(Rust), ffmpeg·ffprobe, 편집기 화면은 node·pnpm.

```bash
cd engine && cargo build --release      # engine/target/release/video
cargo test --release                    # 단위 + CLI 통합 + HTTP·MCP 통합(ffmpeg·ffprobe 필요)
scripts/build-editor.sh                 # 편집기 화면(editor/dist)
```

## 하이브 앱으로 설치

설명 파일은 `hive-app.json`, 시작 스크립트는 `scripts/hive-app.sh`다. 스크립트가 하이브가 주는 환경 값(`HIVE_APP_*`)을 엔진의 일반 설정(`VIDEO_DATA_DIR`·`VIDEO_PORT`·`VIDEO_ALLOWED_ORIGINS`·`VIDEO_NOTIFY_URL`·`VIDEO_NOTIFY_TOKEN`)으로 잇고 `video mcp --with-http`를 띄운다(stdio MCP + REST·편집기 화면, 한 프로세스).

설치 방식은 둘이다.

- **릴리스 묶음** — 태그(`v*`)를 밀면 `.github/workflows/release-app.yml`이 OS별 묶음 `autocastify-video-<GOOS>-<GOARCH>.zip`과 `.sha256`을 그 태그의 릴리스에 올린다. 사용자 PC에서 빌드하지 않는다. 묶음에는 `hive-app.json`·`scripts/hive-app.sh`·`bin/video`·`editor/dist/`·`assets/fonts/`가 든다.
- **폴더 설치(개발 모드)** — 소스 폴더를 그대로 설치한다. 시작 스크립트는 `bin/video`가 없으면 `engine/target/release/video`를 쓴다.

```bash
scripts/package-app.sh                  # 이 PC용 묶음 → dist/autocastify-video-<GOOS>-<GOARCH>.zip(+.sha256)
scripts/build-app.sh                    # 개발 모드: 엔진 release + 편집기 화면 빌드
hivectl app install "$(pwd)"            # 로컬 폴더 설치
```

대상은 darwin-arm64·linux-amd64다. 윈도우 묶음은 없다 — 시작 스크립트가 bash라 그대로 돌지 않는다. 바깥 프로그램 `ffmpeg`(`ffprobe` 포함)가 PATH에 있어야 한다(`hive-app.json`의 `requires`).

## 편집기 화면

`video serve`가 편집기 화면도 낸다(`http://127.0.0.1:3500/`). 모델 호출 상대·환경 값은 `docs/editor.md`.

## 명령줄

```bash
video validate <문서>                    # 문제는 JSON 목록 + 종료 코드 2
video frame <문서> --at 1.5 -o f.png     # 프레임 한 장 + 그 시각의 요소 위치
video render <문서> -o out.mp4 [--quality preview|standard|high] [--crf N] [--x264-preset P]
video inspect out.mp4 · video beats <소재> · video timeline <문서> · video settings <문서> · video formats
```

## 서버 구동 (HTTP 3500 · MCP 3510, 127.0.0.1에만)

```bash
# 띄우기 — 문서 안 상대 경로(서체·소재)는 --base(기본: 띄운 폴더) 기준이라 저장소 루트에서 띄운다
engine/target/release/video serve            # [--port 3500] [--mcp-port 3510 | --no-mcp] [--base 폴더] [--data 폴더]

# 헬스 확인
curl -s http://127.0.0.1:3500/video/apis/health

# 내리기: 띄운 프로세스에 SIGTERM
```

| 환경 변수 | 뜻 | 기본 |
|---|---|---|
| `VIDEO_DATA_DIR` | 등록 문서·렌더 작업·프레임 PNG를 두는 폴더(`--data`가 우선) | `~/.local/share/video-engine` |
| `VIDEO_RENDER_CONCURRENCY` | 동시에 도는 렌더 수 | 1 |
| `VIDEO_PORT` | REST 포트(`--port`가 우선) | 3500 |
| `VIDEO_ALLOWED_ORIGINS` | 브라우저가 부를 수 있는 출처(쉼표로 여럿) | 없음 |
| `VIDEO_NOTIFY_URL`·`VIDEO_NOTIFY_TOKEN` | 주면 렌더 완료·실패를 그 주소로 `POST {title, body, level}`(토큰은 Bearer) | 없음 |
| `AUTOCAST_STORAGE_URL` | 결과 업로드할 autocastify 파일 저장소 | `http://127.0.0.1:3340` |
| `AUTOCAST_INTEGRATION_URL` | 예고편 찾기·구간 내려받기를 부르는 연동 API | `http://127.0.0.1:3360` |

pm2 등록·자동 기동은 하지 않는다(운영 반영은 사람이 정한다). 표준입출력 MCP는 `video mcp`.

### HTTP로 렌더하기

```bash
# 제출(202 + 작업 id) → 상태 조회 → 영상
curl -s -X POST http://127.0.0.1:3500/video/apis/renders -H 'content-type: application/json' \
  -d '{"document": <VideoDoc JSON>, "quality": "standard", "upload": {"bucket": "<있는 버킷>", "objectKey": "경로/out.mp4"}}'
curl -s http://127.0.0.1:3500/video/apis/renders/<id>               # status·progress·result.file(끝나면 path = 이 PC의 MP4 절대 경로, bytes)
curl -s -o out.mp4 http://127.0.0.1:3500/video/apis/renders/<id>/video
```

`document` 대신 `documentId`(+`version`)로 등록한 문서의 판을 가리킬 수 있다. 전체 경로·MCP 도구 목록은 설계 §6.

## 영상 만드는 순서와 템플릿

영상은 요청마다 새로 짠다 — 시안(장면 구성+장면마다 `render_still`) → 사람 허락 → 그 시안대로 템플릿(`template_save`) → 자료를 넣어 영상(`template_render`). `authoring_guide`의 `usageExamples`는 요소·효과 쓰임 예시일 뿐 고르거나 채워 쓰는 틀이 아니다. 템플릿 문법(`{{이름}}`·`repeatScene`·`{{_index}}`)은 설계 §17.
