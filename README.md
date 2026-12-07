# autocastify-video

JSON 장면 문서 하나에서 게임 소개 영상 수준의 MP4를 화면 없이 직접 그리는 네이티브 합성 엔진(Rust). autocastify와 HTTP로 연동하며 Remotion과 병행하다가 새 엔진이 다 맡으면 Remotion을 대체한다.

- 설계: [docs/design.md](docs/design.md) — 표면 표는 §6, Remotion과의 차이는 §6.1, 설정·타임라인·판은 §11
- 기준 영상 기법 표(완료 기준): [docs/reference-techniques.md](docs/reference-techniques.md)
- 작업 계획: [docs/tasks/README.md](docs/tasks/README.md)
- 문서 스키마: [schema/videodoc.v1.schema.json](schema/videodoc.v1.schema.json) · 예시 [examples/intro-first.json](examples/intro-first.json) · 도형·이미지·전환 [examples/game-intro-elements.json](examples/game-intro-elements.json)

## 빌드

```bash
. ~/.cargo/env
cd engine && cargo build --release      # engine/target/release/video
cargo test --release                    # 단위 + CLI 통합 + HTTP·MCP 통합(ffmpeg·ffprobe 필요)
```

## 하이브 앱으로 설치

설명 파일은 `hive-app.json`(run: `video app`). 클론한 폴더에서 설치본을 만들고 설치한다 — 필요 도구: cargo·node(pnpm)·ffmpeg(ffprobe 포함).

```bash
scripts/build-app.sh                 # 엔진 release + 편집기 화면 빌드
hivectl app install "$(pwd)"         # 로컬 폴더 설치
```

`video app`은 한 프로세스로 stdio MCP(하이브가 쥔다, stdout은 MCP만·로그는 stderr)와 REST·편집기 화면(`HIVE_APP_PORT`, 없으면 3500)을 띄운다. 데이터·캐시는 `HIVE_APP_DATA/video-engine` 아래에만 쓴다. `HIVE_APP_API`가 있으면 렌더 완료·실패를 `POST /v1/notify`로 알린다(없으면 아무 일도 없다). 쓰기 동작은 `actions_write`에 적었다.

## 편집기 화면

`video serve`가 편집기 화면도 낸다(`http://127.0.0.1:3500/`). 화면 빌드는 `scripts/build-editor.sh`, 모델 호출 상대·환경 값은 `docs/editor.md`.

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
cd autocastify-video
engine/target/release/video serve            # [--port 3500] [--mcp-port 3510 | --no-mcp] [--base 폴더] [--data 폴더]

# 헬스 확인
curl -s http://127.0.0.1:3500/video/apis/health

# 내리기: 띄운 프로세스에 SIGTERM (예: hivectl proc kill <pid> --match "video serve")
```

| 환경 변수 | 뜻 | 기본 |
|---|---|---|
| `VIDEO_DATA_DIR` | 등록 문서·렌더 작업·프레임 PNG를 두는 폴더(`--data`가 우선) | `~/.local/share/video-engine` |
| `VIDEO_RENDER_CONCURRENCY` | 동시에 도는 렌더 수 | 1 |
| `AUTOCAST_STORAGE_URL` | 결과 업로드할 autocastify 파일 저장소 | `http://127.0.0.1:3340` |
| `AUTOCAST_INTEGRATION_URL` | 예고편 찾기·구간 내려받기를 부르는 연동 API | `http://127.0.0.1:3360` |

pm2 등록·자동 기동은 하지 않는다(운영 반영은 사람이 정한다). 표준입출력 MCP는 `video mcp`.

### HTTP로 렌더하기

```bash
# 제출(202 + 작업 id) → 상태 조회 → 영상
curl -s -X POST http://127.0.0.1:3500/video/apis/renders -H 'content-type: application/json' \
  -d '{"document": <VideoDoc JSON>, "quality": "standard", "upload": {"bucket": "<있는 버킷>", "objectKey": "경로/out.mp4"}}'
curl -s http://127.0.0.1:3500/video/apis/renders/<id>               # status·progress·result.file
curl -s -o out.mp4 http://127.0.0.1:3500/video/apis/renders/<id>/video
```

`document` 대신 `documentId`(+`version`)로 등록한 문서의 판을 가리킬 수 있다. 전체 경로·MCP 도구 목록은 설계 §6.
