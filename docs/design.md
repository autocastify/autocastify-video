# 설계 — autocastify-video (네이티브 영상 합성 엔진)

> 상태: 설계 1판(2026-12-06). 언어·라이브러리 선택은 **시험 구현 뒤 확정**이다(§5). 이 문서는 현행 설계만 담고 할 일은 쓰는 쪽의 작업 기록이 소유한다.

## 1. 목적과 원칙

JSON 장면 문서 하나에서 방송·쇼츠 수준의 MP4(상품·서비스 소개, 설명, 시세·수치, 게임 소개 등 어떤 영상이든)를 **화면 없이** 직접 그리는 네이티브 합성기. Remotion(브라우저 화면 녹화 방식)보다 화질·제어·속도를 높이고, AI가 문서를 정밀하게 다루게 한다. autocastify와 연동하며 Remotion과 병행하다가 새 엔진이 다 맡으면 Remotion을 버린다.

| 원칙 | 근거 |
|---|---|
| **엔진이 그릴 수 있는 것이 곧 스키마다.** JSON에 코드·식을 넣지 않는다 | AI가 문서를 짓고 검증할 수 있어야 한다(autocastify `design-declarative-composition.md` §2와 같다) |
| **렌더 전에 거절한다.** 검증 단계가 렌더 실패의 대부분을 막는다 | 긴 렌더 뒤에 실패하면 비용이 크다 |
| **CPU만으로 끝까지 돈다.** GPU는 켜고 끄는 뒷단 | GPU 카드가 아직 연결되지 않았다. 기다리며 멈추지 않는다 |
| **같은 문서 + 같은 소재 = 같은 프레임.** 프레임 정확·결정적 | 병행 기간에 Remotion과 프레임 단위로 비교하고, 재현으로 결함을 가른다 |
| **사람용 편집 화면은 만들지 않는다.** | 제어 대상은 AI다 |
| **새 표현은 새 엔진에만 더한다.** Remotion 쪽은 유지만 | 병행 기간 동안 두 벌을 키우지 않는다 |

## 2. 한계 — 엔진만으로 안 나오는 것

영상의 수준은 ① 엔진 표현 ② 편집 판단(어디를 어디서 자르나 — 문서를 짓는 AI 쪽) ③ 원본 소재 화질 ④ 소리(음악·박자)의 곱이다. 합성 엔진은 ①만 맡는다. 새 CG·실사 연출은 못 만든다 — 닿는 곳은 「있는 소재(이미지·영상·글자·수치)를 잘 편집한 영상」이다. 영상 종류는 문서가 정하고 엔진은 종류를 모른다(게임 소개는 그중 한 종류일 뿐 — 영상은 요청마다 시안대로 새로 짠다, §17). 소리는 2판에 원본 영상 소리 트랙·박자 맞춤 컷까지(§9).

## 3. 입력 — 장면 문서 `VideoDoc` (JSON, v1)

autocastify `DeclarativeVideo`(요소 ref·box·motion·프레임)를 출발점으로, 영상 소재(컷·속도·줌)와 효과를 넓힌 꼴. 필드는 시험 구현 때 확정하며 아래는 첫 판 어휘다.

```jsonc
{
  "version": 1,
  "fps": 30, "width": 1080, "height": 1920,          // 가로(1920x1080)도 허용
  "theme": { "color": { "accent": "#ffd23f" }, "font": { "display": "Pretendard-Bold" } },
  "sources": { "game": { "kind": "video", "path": "assets/game.mp4" } },
  "scenes": [{
    "id": "s1", "seconds": 3.0,
    "transition": { "kind": "fade", "seconds": 0.4 },           // cut | fade | flash | dip | wipe | slide | zoom (§12)
    "background": {
      "clip": { "source": "game", "in": 12.0, "out": 15.0, "speed": 1.0,
                "fit": "cover", "focus": { "x": 0.5, "y": 0.5 },
                "zoom": { "from": 1.0, "to": 1.08 } },          // 느린 줌
      "grade": { "contrast": 1.1, "saturation": 1.15, "vignette": 0.25 }
    },
    "effects": [{ "kind": "shake", "atSeconds": 1.2, "frames": 4, "amplitude": 8 }],
    "elements": [{
      "id": "title", "kind": "text", "value": "새로운 모험이 시작된다",
      "box": { "x": 60, "y": 1200, "w": 960, "h": 240 },
      "style": { "font": "display", "size": 96, "weight": 700, "color": "$accent",
                 "align": "center", "stroke": { "color": "#000", "width": 6 },
                 "shadow": { "dx": 0, "dy": 6, "blur": 12, "color": "#0008" } },
      "motion": { "preset": "scale-in", "delay": 0.3, "duration": 0.6, "stagger": "char" },
      "visible": { "fromSeconds": 0.3 }
    }]
  }]
}
```

- 구조 검사용 JSON Schema: `schema/videodoc.v1.schema.json`, 예시 문서: `examples/intro-first.json`(ajv로 통과·잘못된 프리셋 거절 확인함). 스키마는 언어와 무관한 계약이며 의미 검사(소재 존재·글리프·박스 범위)는 엔진이 한다.
- v1 엔진 의미: 전환은 **장면 시작부**에서 앞 장면의 마지막 프레임과 섞는다(fade) 또는 흰 화면에서 걷힌다(flash) — 장면 길이 안에서 일어난다. `slide-left`는 오른쪽에서 들어와 왼쪽으로 멈추는 움직임. 서체는 `theme.font` 키마다 파일 하나(굵기 값은 아직 안 쓴다). 줌은 디코드한 프레임을 키우는 방식이라 큰 배율에서 화질이 떨어진다.
- 좌표 단위는 문서 해상도의 픽셀, 시간은 초(검증 시 프레임으로 바꿔 반올림 규칙을 고정한다).
- 요소 종류: `text`·`shape`·`image`(3판에서 shape·image를 그린다, §12). 효과 첫 판: `shake`·`flash`·`grade`·`zoom`. 목록은 `docs/reference-techniques.md`가 소유한다.
- 검증(렌더 전): JSON 스키마 · 소재 파일 존재·길이(`in/out` 범위) · 서체에 글리프가 있는지(한글) · 박스가 화면 안인지 · 장면 길이 합 = 전체 길이.

## 4. 엔진 구조

```mermaid
flowchart LR
  doc["VideoDoc JSON"] --> validate["검증"]
  validate --> plan["프레임 계획<br>(프레임 n → 어느 소재 t·무슨 요소)"]
  plan --> decode["디코드<br>(ffmpeg 파이프, 프레임 정확)"]
  decode --> comp["합성기<br>(클립·그레이드·글자·모션·효과)"]
  comp --> enc["인코드<br>(ffmpeg 파이프 → MP4)"]
  comp -. PNG .-> png["프레임 PNG"]
  comp --- backend{{"그리기 뒷단<br>cpu(기본) · gpu(선택)"}}
```

그림의 디코드부터 인코드까지가 「코어」다. 한 프로세스로 돌 때는 검증과 같은 프로세스에 있고, 나눠 돌 때는 다른 프로세스·다른 PC에 있다(§19).

- **디코드·인코드는 ffmpeg 프로세스와 rawvideo 파이프**로 한다(코덱 구현을 만들지 않는다). 디코드는 소재마다 `-ss`+프레임 정확 구간 요청, 인코드는 `libx264`(CPU)다. GPU(`h264_nvenc`) 인코드의 설계는 §18.
- 합성기는 프레임 하나를 RGBA 버퍼에 그린다. 순서: 배경 클립(fit·줌·흔들림) → 색 보정 → 요소(레이어 순) → 전환(앞뒤 장면 혼합) → 플래시.
- 모션은 프레임 번호 → 값의 순수 함수(프리셋 곡선). 같은 프레임은 언제나 같은 값이다.
- 글자 조판: 한글 포함 서체 파일을 엔진이 직접 읽어 글리프를 윤곽선으로 그린다(시스템 폰트에 기대지 않는다 — 서체 파일은 문서의 `theme.font`나 저장소 `assets/fonts/`).
- **그리기 뒷단은 `Backend` 하나로 추상화**하고 첫 판은 CPU만 구현한다. GPU는 같은 장면 문서가 같은 결과를 내는지 프레임 비교로 확인한 뒤 켠다(카드 연결 뒤 논의 세션이 확인).

## 5. 언어·라이브러리 — Rust 확정(2026-12-06 시험 구현)

| 후보 | 장점 | 단점 |
|---|---|---|
| **Rust** + `tiny-skia`(CPU 2D) + `ab_glyph`/`cosmic-text`(조판) + ffmpeg 파이프 | 단일 바이너리, 빠른 CPU 합성, GPU(wgpu) 뒷단 확장 쉬움. 논의 세션 추천 | 이 기계에 툴체인이 없다(§7) |
| Node + `@napi-rs/canvas`(Skia) + ffmpeg 파이프 | autocastify와 같은 스택, 설치 쉬움 | 프레임당 JS 오버헤드, GPU 뒷단이 어렵다 |

판정 기준(시험 구현에서 잰다): ① 한글 한 줄·두 줄 조판이 깨지지 않는다 ② 1080x1920 30fps 프레임 합성 속도(영상 길이 대비 렌더 시간) ③ 같은 입력의 프레임 해시가 재현된다. **시험 구현 결과**(`spike/`, Rust + tiny-skia 0.11 + ab_glyph 0.2 + ffmpeg 7.0.2 파이프, 24코어 CPU):

| 기준 | 결과 |
|---|---|
| ① 한글 조판 | 한 줄·두 줄(한글+숫자+기호) 윤곽선 글리프 + 외곽선이 깨지지 않음. 시험 서체 wqy-zenhei는 자간이 좁다 — OFL 서체(Pretendard 등)를 `assets/fonts/`에 넣어 교체해야 한다 |
| ② 속도 | 1080x1920 30fps 5초(150프레임, 그라디언트 배경+글자 2줄+libx264 veryfast) 렌더 3.94초 = 실시간 1.27배. 배경이 영상 디코드로 바뀌면 느려진다 — 첫 판 소재로 다시 잰다 |
| ③ 재현 | 같은 프레임을 다시 그려 해시 동일 |

→ **Rust 채택.** 글리프는 `ab_glyph` 윤곽선 → `tiny-skia` 경로로 직접 그린다(시스템 폰트 미사용). GPU 뒷단(wgpu)은 `Backend` 추상화 뒤에 둔다.

## 6. AI 제어 표면 (HTTP·CLI·MCP — autocastify `docs/design.md` 「AI 운영 가능 표면」과 같은 규약)

구현: `engine/src/server.rs`(HTTP, 표준 라이브러리만) · `mcp.rs`(JSON-RPC) · `ops.rs`(세 표면이 같이 쓰는 동작). 외부 크레이트를 더하지 않았다(소켓 서버·클라이언트를 직접 짠다 — 로컬 127.0.0.1 전용이라 TLS·동시 수천 연결이 필요 없다).

| 동작 | CLI | HTTP (`/video/apis` 아래) | MCP 도구 |
|---|---|---|---|
| 문서 검증 | `video validate <doc>` | `POST /validations` | `declarative_validate` |
| 프레임 PNG + 요소 위치 | `video frame <doc> --at <초> -o x.png` | `POST /frames` → JSON(`png`·`url`·`elements`), `GET /files/frames/<이름>.png` | `render_still`(이미지 동봉) |
| 렌더 제출 | `video render <doc> -o out.mp4 [--quality …]` | `POST /renders` → 202 | `render_submit` |
| 상태·목록·취소 | — | `GET /renders/:id`·`GET /renders?status=`·`DELETE /renders/:id` | `render_status`·`job_status`·`render_list`·`render_cancel` |
| 결과 영상 | — | `GET /renders/:id/video`(Range 지원) | (`videoUrl`) · 로컬 파일은 `render_status`의 `result.file.path` |
| 결과 검사 | `video inspect <mp4>` | `GET /renders/:id/inspection` | `inspect_result` |
| 스키마·어휘·예시 | — | `GET /describe` | `describe_schema` |
| 작성 안내(시안 → 허락 → 템플릿 → 영상)·쓰임 예시 문서 | — | `GET /authoring-guide` | `authoring_guide` |
| 템플릿 저장·목록·읽기·채우기·렌더 | — | `POST·GET /templates`·`GET /templates/:name`·`POST /templates/:name/fills`·`POST /templates/:name/renders` | `template_save`·`template_list`·`template_get`·`template_fill`·`template_render` |
| 타임라인 요약 | `video timeline <doc>` | `POST /timelines`·`GET /documents/:id/timeline` | `get_timeline` |
| 설정 전부 | `video settings <doc>`·`video formats` | `POST /settings`·`GET /documents/:id/settings`·`GET /formats` | `get_settings` |
| 박자 뽑기 | `video beats <소재>` | `POST /beats` | `extract_beats` |
| 소재 찾기·받기 | (autocastify 쪽 시험 스크립트) | `POST /trailers/lookup`·`POST /clips` | `find_trailer`·`fetch_clip` |
| 문서 등록·판 | — | `POST/GET /documents`·`GET /documents/:id[?version=]`·`POST /documents/:id/versions`·`POST /documents/:id/revert` | `create_document`·`get_document`·`list_documents`·`add_version`·`revert_version` |
| 전·후 프레임 | — | `POST /documents/:id/comparisons` | `compare_frames` |

- 서버: `video serve`(REST 127.0.0.1:**3500**, MCP `POST http://127.0.0.1:**3510**/mcp`, 둘 다 127.0.0.1에만 묶는다). `video mcp`는 표준입출력 MCP(같은 도구). autocastify 포트 표(33xx·34xx)와 겹치지 않는다(2026-12-06 AGENTS.md 「포트」 대조).
- 오류 응답은 공통 에러 페이로드 `{error:{code,message,timestamp,details?}}`. 문서 검증 실패는 `POST /renders`에서 400 `VALIDATION_FAILED`(`details[]`가 `{path,message}`), `POST /validations`에서는 문서 문제가 요청 오류가 아니므로 200 `{ok:false,problems}`. 예상 못 한 내부 실패만 500(고정 문구, 원인은 서버 로그).
- 문서는 요청에 직접 싣거나(`document`) 등록한 문서의 판을 가리킨다(`documentId`·`version`). 문서 안 상대 경로(서체·소재)는 서버의 `--base`(기본: 서버를 띄운 폴더) 기준이다. 소재가 http 주소면 `~/.cache/video-engine/`에 한 번 받는다.
- 렌더는 큐에 올라 작업자 스레드(기본 1, `VIDEO_RENDER_CONCURRENCY`)가 하나씩 돈다 — 같은 기계에서 autocastify 운영이 돌아 CPU·메모리를 몰아 쓰지 않으려는 것이다. 작업 상태는 `<데이터>/renders/<id>.json`에도 남아 서버를 다시 띄워도 읽힌다(돌던 작업은 FAILED로 마감). 데이터 폴더: `--data`·`VIDEO_DATA_DIR`·기본 `~/.local/share/video-engine`.
- 삭제는 CLI·MCP에 노출하지 않는다 — `DELETE /renders/:id`와 `render_cancel`은 대기·진행 중 작업의 취소뿐이고 끝난 작업은 409다.
- 결과 파일의 로컬 경로: 렌더가 끝나(`COMPLETED`) `render_status`·`GET /renders/:id`를 보면 `result.file{path, bytes}` — `path`는 이 PC의 **절대 경로**(`<데이터>/renders/<작업 id>.mp4`를 정규화한 것), `bytes`는 그 파일 크기다. `inspect_result`·`GET /renders/:id/video`가 여는 파일과 같다. 로컬 파일을 받는 다른 도구(영상 올리기 등)에 `path`를 그대로 넘기려는 것이다. `upload`로 올렸다면 같은 `file` 안에 `id`·`contentUrl`·`url`이 함께 있다(`path`·`bytes`는 업로드 여부와 무관하게 있다). 보일 때마다 파일을 다시 확인해 합치므로, 데이터 폴더를 옮겼거나 파일이 사라졌으면 `path`·`bytes`를 내지 않는다(없는 경로를 알리지 않는다). `template_render`·`render_submit`의 첫 응답은 제출 직후라 경로가 없고, 끝난 뒤 `render_status`로 받는다. 엔진 코드는 쓰는 쪽을 모른다 — 경로는 엔진 데이터 폴더(`--data`·`VIDEO_DATA_DIR`) 아래 것뿐이다.
- 공통 작업 조회: `job_status{job_id}`(MCP, 읽기)는 같은 렌더 작업을 여러 도구가 함께 쓰는 꼴 `{job_id, state, progress, error?{cause,message}, result?}`로 낸다. `state`는 `QUEUED`→`queued`, `RENDERING`→`running`, `COMPLETED`→`done`, `FAILED`→`failed`, `CANCELLED`→`cancelled`이고 `result`는 `render_status`의 것과 같다. `render_submit`·`template_render`의 답에 `job_id`가 있어, 부르는 쪽이 작업이 끝날 때까지 따라갈 수 있다.
- 결과 파일을 두는 기간(지우는 규칙): **엔진은 끝난 결과 MP4를 스스로 지우지 않는다.** 경로를 내주고 바로 지우면 그 경로를 받아 간 도구(올리기·후처리)가 못 여니, 끝난 작업의 파일은 데이터 폴더의 `renders/`에 계속 둔다. 지우는 경우는 둘뿐이다: ① 렌더 도중 취소한 작업의 미완성 파일(엔진이 지운다) ② 사람·쓰는 쪽이 데이터 폴더를 직접 정리할 때(엔진 밖). 끝난 작업의 `DELETE`·삭제 도구는 노출하지 않는다(위). 그래서 렌더가 쌓이면 디스크가 는다 — 정리는 쓰는 쪽이 데이터 폴더를 관리하는 일이고, 엔진이 알아서 오래된 것을 지우는 규칙은 두지 않는다(받아 간 경로가 사라지는 일을 막으려는 것). 정리해 파일이 없어진 작업은 상태 레코드(`<데이터>/renders/<id>.json`)만 남고 `path`가 빠진다.
- 결과 파일 올리기: `POST /renders`의 `upload: {bucket, objectKey}` — 끝난 MP4를 `POST <저장소>/file-storage/apis/buckets/<버킷>/files`(multipart `file` + `objectKey`)로 올려 `result.file{id, contentUrl, url}`을 싣는다. 저장소 주소는 `AUTOCAST_STORAGE_URL`(기본 `http://127.0.0.1:3340`). 버킷은 미리 있어야 한다 — 엔진은 만들지 않고, 없으면 제출 때 저장소의 오류(404 `Bucket not found`)를 그대로 돌려준다(렌더 전에 막는다).
- 소재 찾기·받기는 autocastify 연동 API(`AUTOCAST_INTEGRATION_URL`, 기본 `http://127.0.0.1:3360`)를 부른다: `POST /integration/apis/trailers/lookup`, `POST /integration/apis/youtube/clips`. 연동 API가 없으면 502 `INTEGRATION_UNREACHABLE`.

### 6.1 Remotion 표면(autocast-remotion)과의 차이

나중에 파이프라인이 둘을 바꿔 끼울 수 있게 렌더 작업의 모양(상태 이름·`progress`·`error`·`sourceRunId`·`sourceStep`·`timeline.scenes[].startFrame`)과 MCP 도구 이름(`render_submit`·`render_status`·`render_list`·`render_cancel`·`render_still`·`declarative_validate`)을 맞췄다. 다른 점:

| 항목 | Remotion (`/remotion/apis`, 3320, MCP 3416) | 이 엔진 (`/video/apis`, 3500, MCP 3510) | 까닭 |
|---|---|---|---|
| 입력 | `compositionId` + `inputProps`(React 컴포지션 props) | `document`(VideoDoc JSON) 또는 `documentId`+`version` | 엔진이 그릴 수 있는 것이 곧 스키마다. 컴포지션 개념이 없다 |
| 컴포지션 목록·패턴·제작 재료 | `compositions`·`composition_list`·`declarative_patterns`… | `GET /describe`·`describe_schema`(스키마·어휘·예시 한 번에) | 컴포지션이 없고 어휘가 하나다 |
| 렌더 응답 필드 | `compositionId`·`inputProps` | `documentId`·`version`·`quality`·`frames`·`fps`·`result`(렌더 시간·박자·업로드 파일) | 입력이 다르다. `inputProps` 자리의 문서는 응답에 되풀이하지 않는다 |
| 결과 받기 | `GET /renders/{id}/video` | 같다(+ Range) · 끝나면 이 PC의 MP4 절대 경로 `result.file.path`, 선택으로 `upload`한 파일 저장소 주소(`result.file`의 `contentUrl`·`url`) | 파이프라인 다음 단계가 로컬 경로나 파일 저장소 주소로 받게 한다 |
| 끝난 작업 `DELETE` | 결과 파일·레코드를 삭제(204) | 409 `RENDER_NOT_CANCELLABLE`(삭제 없음) | 삭제를 노출하지 않는 원칙 |
| 취소 응답 | 204 본문 없음 | 200 + 작업(`status: CANCELLED`) | 새 상태를 바로 보이려고 |
| 오류 본문 | Nest 기본 형식 / zod flatten | 공통 에러 페이로드 `{error:{code,message,timestamp,details?}}` | 지침 `error-payload.md` |
| 자동검사 | `POST /renders/{id}/inspect`(SteamGameShowcase 전용 점검 항목) | `GET /renders/{id}/inspection`(코덱·해상도·fps·프레임 수 일치·소리 스트림) | 컴포지션별 점검 항목이 없다. 검은 프레임·멈춘 구간 탐지는 `anomalies`로 한다(§11) |
| 구간 재렌더(`parentRenderId`)·`edits` | 있음 | 없음 | 장면 문서를 통째로 고쳐 새 판으로 렌더한다 — 판 이력이 그 몫이다 |
| 큐 | DB 큐 + 동시 렌더 | 프로세스 안 큐, 작업자 1(기본) | 로컬 단일 기계 |
| `render_still` | 파일 경로(`outDir`)에 PNG | PNG 파일 + 이미지 동봉 + 그 시각의 요소 위치·크기 | 편집기 화면이 요소를 눌러 고른다 |

## 7. 개발 환경 현황 (2026-12-06 실측)

| 항목 | 상태 |
|---|---|
| Rust 툴체인 | 있음 — rustup stable 1.100.1(`~/.cargo/bin`, 셸에 안 잡히면 `. ~/.cargo/env`) |
| ffmpeg·ffprobe | 있음 — 7.0.2 정적 빌드(`~/.local/bin`) |
| Node 22 · pnpm | 있음 |
| 한글 서체 | 시스템에 한글 전용 서체 없음(wqy-zenhei만) — OFL 서체(Pretendard 등)를 `assets/fonts/`에 넣는다 |
| GPU | RTX 4080, WSL NVML 초기화 실패 — 미연결(2026-12-29에도 같다, §18). CPU로 완주 |

## 8. autocastify 연동

- autocastify 앱은 서로 HTTP로만 닿는다. 파이프라인 렌더 단계(`apps/autocast-pipeline-api/src/nodes/render.node.ts`, 지금은 autocast-remotion `POST /renders`)가 엔진을 고르고 새 엔진 `POST /video/apis/renders`를 부른다.
- autocastify 저장소(`autocastify`)의 변경은 그 경로의 할일로 따로 낸다. 새 엔진의 렌더 API가 서야 연동 할일의 완료 기준을 잴 수 있다.
- 옛 Remotion 영상 코드 19개는 React 코드라 새 엔진에서 못 돈다. Remotion 제거는 새 엔진이 다 맡은 뒤의 끝 단계다(날짜를 박지 않는다).

## 9. 소리와 박자 (2판)

문서 확장(`schema/videodoc.v1.schema.json`, 엔진 `doc.rs`·`resolve.rs`·`beat.rs`):

| 항목 | 뜻 |
|---|---|
| `sources.*.kind: "audio"` | 소리 파일 소재. `video` 소재의 원음도 소리 트랙에 쓴다 |
| `audio[]` | 트랙 `{source, in, out, at, volume, fadeIn, fadeOut}` — 소재 구간을 타임라인 `at`초에 놓는다. 섞기·인코드는 ffmpeg(`amix`·`afade`·`adelay`, aac 192k) |
| `beats` | `{track, mode: auto\|grid\|onset, minConfidence, times}` — `track`번 트랙에서 박자 시각을 뽑는다. `times`는 못 뽑을 때 직접 적는 길 |
| `scene.untilBeat` | `seconds` 대신 「박자 n번에서 끝난다」. 컷은 그 박자에서 가장 가까운 프레임에 놓인다(오차 ≤ 반 프레임) |
| `motion.onBeat`·`visible.fromBeat`·`effect.atBeat` | 글자 등장·효과를 박자에 맞춘다(`delay`·`fromSeconds`·`atSeconds`와 함께 쓸 수 없다) |
| `clip.sync` | `in`에 장면 시작 시각을 더한다 — 컷이 박자로 밀려도 소재 원음과 영상이 어긋나지 않는다 |

**박자 뽑기는 자체 구현**(외부 라이브러리 없음): ffmpeg로 모노 22.05kHz 디코드 → 로그 스펙트럼 flux(onset 곡선) → (a) 격자: 70~180bpm의 주기·위상 탐색 → (b) onset: 곡선의 센 국소 최대(0.3초 이상 간격, 초당 3개 이하). `auto`는 격자를 먼저 시도하되 **「강한 타격점의 45% 이상이 격자 위에 놓이는가」**로 받아들이고, 아니면 onset으로 떨어진다. 평균 flux가 바닥(0.1) 아래인 무음·지속음은 박자 없음이다.
- 까닭: 처음엔 격자 점수의 z값으로 받아들였으나, 실제 예고편 두 편에서 격자가 소리의 타격점과 맞지 않았다(독립 점검: 센 타격점 20개 중 격자 ±40ms 적중 5%·20%, 무작위 기대 13%). 예고편은 일정한 박자보다 타격(쿵·스팅어)이 중심이라 격자 승인을 「타격점 적중률」로 바꾸고 onset 방식을 기본 대체로 둔다. 외부 라이브러리(aubio 등)는 새로 내려받아야 해서 쓰지 않았다.
- 못 뽑으면(둘 다 실패) 오류가 아니다: `beats.times`가 있으면 그 시각을 쓰고(`source: manual`), 박자 참조를 쓰는 문서에 시각도 없으면 검증이 「`video beats <소재>`로 보고 `beats.times`에 적는다」고 알린다.
- 한계: onset은 센 소리 변화를 잡을 뿐 음악적 박자가 아니다. 두 예고편의 독립 점검(출력 오디오의 에너지 상승, 박자 시각 ±30ms vs 무작위 시각 500회) z = 1.3(Silksong)·3.1(Hades II) — 한 편은 약하다. 음악 파일이 오면 격자 방식을 다시 잰다.
- CLI: `video beats <소재> [--start --dur --mode --min-confidence]`. `video validate|render` 출력의 `beats`에 방식·박자 시각·컷별 차이(`diffMs`)가 실린다.

## 10. 비교 검증 (첫 판 중간 점검)

같은 내용을 Remotion으로도 그려 같은 시점 프레임을 나란히 놓고 두 MP4를 사람에게 보인다. 시험 영상은 로컬 확인용이다 — 유튜브·사이트에 올리지 않는다(autocastify AGENTS.md 「쇼츠 중단」).

## 11. 영상 설정·타임라인·문서 판

| 항목 | 내용 |
|---|---|
| 화질 | 렌더 요청의 `quality`(CLI `--quality`·`--crf`·`--x264-preset`) — 이름 `preview`(ultrafast·crf 28)·`standard`(veryfast·crf 16, **기본 = 첫 판부터의 값**)·`high`(slow·crf 12) 또는 `{name, x264Preset, crf}`. 직접 값이 이름을 덮으면 `name: custom` |
| 규격 묶음 | `shorts-vertical` 1080x1920 30fps · `landscape` 1920x1080 30fps · `square` 1080x1080 30fps. 문서 등록·새 판 때 `format`을 주면 문서에 **없는** width·height·fps만 채운다. 해상도는 문서의 일부(박스 좌표가 해상도 기준)라 렌더 때 바꾸지 않는다 |
| 알림 정보 | 문서 최상위 `meta: {title, description, tags}`(스키마 `meta`). 렌더에는 안 쓰이고 판과 함께 저장된다. 발행 단계가 읽는다 |
| 설정 조회 | `get_settings`·`GET /documents/:id/settings`·`video settings <doc>`: 해상도·fps·규격 이름·길이·장면·소리 트랙 수·`meta`·기본 화질 + 고를 수 있는 화질·규격 목록 |
| 타임라인 | `get_timeline`: 줄 `scenes`·`elements/<n>`(장면 안 n번째 요소)·`effects`·`audio/<n>`별 항목(요소 id·종류·시작·끝 초·글자·박스·모션)과 박자 시각 |
| 요소 주소 | `<장면 id>/<요소 id>` — 문서의 id에서 오므로 순서·시각·글자를 고쳐도 안 바뀐다. 장면 안 요소 id 중복은 검증이 거절한다 |
| 시각별 요소 | 프레임 응답의 `elements[]`: 그 시각에 보이는 요소의 `x·y·w·h`(문서 해상도 픽셀) = **그 시각에 실제 그려진 자리**. 모션 프리셋의 이동·배율, 글자 요소의 실제 폭·높이(글리프 칸의 합 — 줄바꿈·정렬 반영, 줄 높이는 ascent+descent), 테두리 두께, `wipe-in`의 열린 폭을 반영한다. 렌더와 같은 계산(`render.rs`의 `text_layout`·`glyph_tf`·`box_motion` → `Renderer::element_rect`)을 쓰므로 두 벌이 아니다. 문서의 원래 박스는 `box: {x,y,w,h}`로 따로 남는다. 아직 아무것도 안 나온 요소(모션 시작 전)는 `drawn: false`이고 `x…h`는 `box`와 같다. 그림자·글로우의 번짐은 넣지 않는다(4판의 도형 그림자도 같다 — `x…h`는 도형 자체의 자리, 그림자는 그 밖으로 번질 수 있다) |
| 결과 검사의 이상 구간 | `GET /renders/:id/inspection`·`inspect_result`의 `anomalies: {black[], frozen[], suspicious, criteria}`. 구간마다 `start·end·seconds`(초)·`scene`(구간 가운데가 든 장면 id)·`intended`·`reason`. 수단: ffmpeg `blackdetect`(0.3초 이상, 화소 98%가 밝기 10% 이하)·`freezedetect`(0.7초 이상, 프레임 변화 -60dB 이하), 화면을 1/4로 줄여 읽는다 |
| 의도와 이상의 구분 | 렌더를 제출할 때 장면마다 의도 정보를 정해 작업 기록(`timeline.scenes[].intent`)에 남긴다: **소재 클립이 없는 장면**은 배경색·요소뿐이라 멈춰 있는 것이 설계(`still`)이고, 그중 배경이 검정(밝기 합 ≤ 78)이면 검은 것도 의도(`blackOk`)다. 검정을 거치는 `dip`(색 생략·검정)은 그 장면 앞 전환 시간 안의 검은 구간이 의도다. 이 셋에 들면 `intended: true`, 소재 클립이 있는 장면에서 생긴 검은·멈춘 구간은 `intended: false`(소재가 검거나 멈춘 것일 수 있다)로 `suspicious`에 센다. **문서가 적은 정지 프레임**(`clip.speeds`의 `speed: 0`, §12)은 장면 의도 `freezes`(장면 안 `[from, to)`초)로 남아, 그 구간(±0.1초)에 가운데가 드는 멈춘 구간은 `intended: true`(이유 「문서가 적은 정지 프레임」)다. 한계: 문서에 안 적은 채 소재 자체가 멈춘 컷은 여전히 의심으로 나온다. 이 기능 이전 작업은 `intent`가 없어 구간이 전부 의심으로 나온다. CLI `video inspect`는 문서가 없어 `anomalies`를 내지 않는다 |
| 판 | 등록한 문서에 판(1판·2판…)을 쌓는다. 되돌리기는 앞 판 내용을 새 판으로 한 번 더 쌓는다(이력은 지워지지 않는다). `revert`의 기본 대상은 최신 바로 앞 판 — 연달아 부르면 두 판 사이를 오간다 |

## 12. 요소(도형·이미지)·전환·효과 확장 (3판)

**고른 근거(2026-12-06 실물 계수):** 예고편 네 편(Silksong·Hades II·Sea of Stars·Hi-Fi RUSH, 각 앞 53초, 연동 API로 받음)의 프레임 통계(장면 점수·평균 밝기, 30fps로 줄여 잼)로 전환을 세고 2.5초 간격 접촉 시트를 눈으로 훑어 화면 위 요소를 셌다. 계수는 **거친 추정**이다(액션 장면의 큰 움직임이 「완만한 전환」으로 섞여 잡힌다):

| 실물에서 센 것 | 횟수(네 편 합) | 이번 판 어휘 |
|---|---|---|
| 하드 컷 | 약 105 | 됨(1판) |
| 완만한 전환(디졸브·와이프·밀기·줌 구분 불가) | 약 45(과대 추정) | `fade`(됨) + `wipe`·`slide`·`zoom` |
| 검정으로 떨어졌다 나오는 전환 | 8 | `dip`(색 선택) |
| 번쩍임(밝기 급등) | 7 | `flash` 전환·효과의 `color`·`intensity` |
| 로고·등급 마크·타이틀 카드(이미지·큰 글자, 네 편 모두 첫·끝 장면) | 네 편 모두 | `image` 요소(투명 PNG·원격 주소) |
| 대화창·자막 띠 같은 패널, 강조 띠 | Sea of Stars·Hi-Fi RUSH·Hades II | `shape` 요소(사각·둥근 사각·선·그라데이션) |
| 글자가 가림막으로 열리며 등장 | 타이틀 카드 | `motion.preset: wipe-in`(글자·도형·이미지) |
| 느린 재생·정지 구간 | 프레임 통계로 못 잼 | 3판에서는 안 함 → **4판에서 함**(아래 §12 4판) |

문서 변경(스키마 `schema/videodoc.v1.schema.json`, 코드 `doc.rs`·`validate.rs`·`render.rs`):

| 항목 | 뜻 |
|---|---|
| `element.kind: "shape"` + `shape` | `{type: rect\|rrect\|ellipse\|line, radius, fill, gradient: {from, to, angle}}`. 테두리는 `style.stroke`, 투명도 `style.opacity`. `line`은 박스 왼위→오른아래 대각선을 `style.stroke`로 그린다. 그라데이션 각도는 도(0=왼→오른쪽, 90=위→아래), `fill`보다 우선. 색은 `#rrggbbaa`(알파)·`$테마색` 가능 |
| `element.kind: "text"` + `count` | `{from(기본 0), seconds(기본 1), delay}` — `value` 안 첫 숫자가 `from`에서 `value`의 숫자까지 올라간다(`ease_out`). 끝값·소수 자릿수·천 단위 쉼표·앞뒤 기호는 `value` 모양을 따른다(`rich.rs`). 숫자 자리는 끝값 첫 글자의 색·굵기. 보이기 시작한 뒤부터 센다 |
| `element.kind: "text"` + `spans` | `[{text, color, weight}]` — `text`와 같은 글자 구간이 `value`에 나타나는 모든 자리를 다른 색·굵기로(뒤 항목이 덮는다). 굵기마다 서체를 따로 만들고 줄바꿈·폭도 글자별 굵기로 잰다. 가변 서체 전제(고정 굵기 서체는 굵기가 안 바뀐다) |
| `element.kind: "chart"` + `chart` | `{type: line\|bar, values[], min, max, color, seconds(기본 0.8), delay}`. line: `width`·`fill`(선 아래 위→아래 투명 그라데이션)·`dot`, 선 길이를 따라 왼쪽부터 그어진다. bar: `colors[]`·`gap`·`radius`, 0 기준선에서 막대마다 시차를 두고 자란다. 범위 기본은 값의 최소·최대(bar는 0 포함). 박스 안쪽 전체가 그림 영역 — 값 라벨·축은 글자·도형 요소로 얹는다 |
| `background.ambient` | `{kind: drift, from, to, angle, swing, period, glow, glowOpacity}` — 그라데이션 각도가 `swing`도만큼 `period`초 주기로 흔들리고 빛무리 둘이 떠다닌다. 시각은 영상 전체 기준이라 장면이 이어져도 끊기지 않는다. 소재 클립 아래(배경 색 자리)에 그린다 |
| `element.kind: "image"` + `source` + `fit` | `sources.<이름>.kind: "image"`(PNG·JPG·WebP, 로컬 또는 http(s) 주소). `fit: contain`(기본)\|`cover`(박스 밖은 잘림). 원격·비PNG는 `~/.cache/video-engine/`에 PNG로 풀어 쓴다. **정적 ffmpeg가 https 주소를 받다 죽어(실측: segfault) 원격 이미지는 curl로 받고 ffmpeg는 변환만 한다.** 이미지는 PNG 디코드 후 박스에 이중 3차 보간으로 그린다 |
| 도형·이미지 모션 | `motion.preset`: `fade`·`fade-up`·`scale-in`·`slide-left`·`slide-right`(투명도·이동·배율), `wipe-in`. `stagger`는 글자 전용 |
| `motion.preset: wipe-in` | 요소를 한 장에 그려 두고 왼쪽에서 오른쪽으로 열리는 가림판으로 합성한다(글자·도형·이미지 공통) |
| `transition.kind: dip` | 앞 장면이 `color`(기본 검정)로 잦아들었다가 새 장면이 그 색에서 나온다(전환 시간의 앞 절반·뒤 절반) |
| `transition.kind: wipe`·`slide` + `direction` | `left`(기본)·`right`·`up`·`down` — 새 장면이 들어오는 움직임의 방향. wipe는 경계선이 쓸고 지나가며 새 장면이 드러나고, slide는 앞 장면을 밀어낸다. 이징은 ease-in-out |
| `transition.kind: zoom` | 앞 장면은 1→1.6배로 확대되며 사라지고, 새 장면은 1.6배에서 제자리로 줄어들며 나타난다 |
| `transition.kind: flash` + `color`·`intensity` | 새 장면 위에 색(기본 흰색)이 `intensity`(0~1, 기본 1)에서 걷힌다. `effects[].kind: flash`도 `color`·`intensity`(기본 0.9)를 받는다 |
| 전환 공통 | 앞 장면의 **마지막 프레임**(고정)과 섞는다 — 앞 장면 소재는 전환 구간에서 계속 흐르지 않는다(1판부터의 규칙) |

고친 기존 버그: `motion.onBeat`와 `visible.fromBeat`를 함께 쓰면(예고편 시험 문서가 그렇게 썼다) 모션 지연이 **두 번** 더해져 글자가 박자보다 늦게 나타났다. `motion.delay`는 요소가 보이기 시작한 시각(`visible.from`) 기준이므로, `onBeat`가 풀리는 장면 시작 기준 시각에서 `visible` 시작을 빼도록 했다(`resolve.rs`). 이 고침 전에 렌더한 예고편 시험 영상 두 편(2판)은 글자 등장이 그만큼 늦다.

테스트(`engine/tests/cli.rs`): 새 전환 7종·flash 색·세기, 도형(사각·둥근 사각·그라데이션·선)·이미지(반투명 PNG·cover)·flash 효과·가림막 글자를 **같은 프레임 두 번이 바이트로 같은지**(해시 재현)와 **정해진 픽셀 색**으로 확인한다. 거절 문서·onBeat 지연도 확인한다. 한계(3판 시점): 가림판 가장자리는 직선이고 도형에는 그림자가 없었다 → 4판에서 해결(아래).


## 13. 작성 안내, 게임 이름만으로 예고편 찾기 (2026-12-06)

실측 동기(콘솔 편집기 e2e): 채팅 AI가 만든 1판이 가로 예고편을 세로 화면 가운데에 작게 얹고(`fit: contain`) 3판의 전환·도형·이미지·가림막 글자를 하나도 쓰지 않았다. 원인 하나는 `describe_schema`의 어휘가 **낡았던 것**이다 — `elementKinds`가 `["text"]`, `transitions`가 `cut·fade·flash`뿐이라 "v1 엔진은 text만 그린다"고 AI에게 말하고 있었다. 어휘를 실제(`validate.rs`)에 맞췄다.

- **작성 안내는 새 도구 한 개로 낸다**: `authoring_guide`(HTTP `GET /authoring-guide`). `describe_schema`는 "무엇이 있나"(어휘·스키마), 안내는 "어떻게 쓰나"로 갈라 같은 글이 두 군데 생기지 않게 했다. 정본은 `engine/guide/authoring-guide.md`(영상 종류와 무관한 쓰는 법 — 화면 채우기·장면 길이·박자·전환·도형·숫자·그래프·글자 안전 영역)와 쓰임 예시 문서 `general.example.json`(소재 없이 글자·숫자·그래프)·`product-intro.example.json`(이미지 5장+글자)·`game-intro.example.json`(영상 클립+로고·스크린샷, 소재 순서는 `game-footage.md`)이고 콘솔·연동 앱에 복사하지 않는다. 응답은 `guide`·`usageExamples[{name, shows, note, document}]`다(§17에서 `examples`·`fill`·기본 `example`을 없앴다 — 예시는 고르는 틀이 아니다).
- 서버 `instructions`·`describe_schema`·`create_document` 도구 설명에 "먼저 authoring_guide를 읽는다"를 넣었다. `describe_schema` 응답 `vocabulary.authoring`도 같은 말을 한다.
- **find_trailer**: 연동 API의 기본 조회(`makerNames`·`channelIds` 없음)는 넷플릭스 코리아 채널 한정 규칙이라 게임 제목은 NOT_FOUND다(실측). 연동 API는 건드리지 않고, 엔진이 `makerNames`를 채운다 — 호출이 주면 그것, 없으면 주요 제작·유통사 기본 목록(`DEFAULT_MAKERS`, 10개). 호출이 `channelIds`를 줄 수도 있다. 연동 API는 같은 키의 NOT_FOUND를 7일 캐시하므로 키 해시에 `makerNames`·`channelIds`를 넣어, 찾는 범위를 바꾸면 다시 찾는다. 한계: 기본 목록에 없는 제작사 게임(인디 등)은 `makerNames`를 줘야 한다(실측: Supergiant Games 지정 없이는 Hades를 못 찾음, Team Cherry 지정 시 Hollow Knight 찾음).
- 시험: `engine/tests/http.rs::authoring_guide_example_validates_and_renders` — 안내가 돌려준 예시 문서가 자리표시를 바꾸면 validate 통과·렌더 완료되는지 본다(엔진과 안내가 어긋나지 않게 하는 회귀 시험이다).


### 4판 — 구간별 재생 속도·정지 프레임, 부드러운 가장자리, 도형 그림자 (2026-12-06)

요구 「실제 게임 소개 영상 수준」 중 3판이 못 한 것. 스키마 `clip.speeds`·`transition.softness`·`motion.softness`·도형 `style.shadow`, 코드 `doc.rs`·`validate.rs`·`render.rs`(`clip_segments`·`ClipPlayer`)·`jobs.rs`·`ops.rs`.

| 항목 | 뜻 |
|---|---|
| `clip.speeds: [{from, speed}]` | **장면 안 초**(`from`, 오름차순) 시각부터 `speed`배로 흐른다. 첫 `from` 앞은 `clip.speed`(기본 1). `speed: 0` = 그 시각의 소재 프레임을 멈춰 잡는 **정지 프레임**(위에 글자를 얹는다). 0~8, 구간은 장면 길이 안 |
| 구현 | `clip_segments`가 `speed`·`speeds`를 프레임 구간(`Seg`: 시작·끝 프레임, 소재 시작 초, 속도)으로 풀고 `ClipPlayer`가 구간마다 ffmpeg 디코더를 새로 연다(구간 안은 기존처럼 `setpts=PTS/speed,fps`). 정지 구간은 한 프레임만 디코드해 붙든다. 무작위 접근(`frame`)은 그 프레임이 든 구간만 연다. `speeds`가 없으면 구간 하나라 1~3판과 같은 결과다 |
| 검증 | 속도 구간이 쓰는 소재 길이(속도 적분)가 소재 길이를 넘으면 거절한다(`speeds`가 있으면 `out`은 쓰이지 않는다). `from` 오름차순·장면 안, 속도 0~8 |
| **소리** | 정함: 소리는 `audio[]` 트랙이 따로 가지므로 **속도의 영향을 받지 않는다** — 원음 유지(1배, 끊기·음높이 변화 없음). 까닭: 예고편은 음악·타격음이 박자의 기준이라 소리가 늘어나면 박자 맞춤이 깨진다. 슬로모에서 소리도 느려지길 원하면 소리 트랙을 `at`·`in`·`out`으로 나눠 놓는다 |
| **박자 맞춤과의 관계** | `speeds`는 **장면 안 시각**으로 적고 장면 길이는 `untilBeat`가 정하므로 속도는 컷 시각을 바꾸지 않는다(테스트: 정지·슬로모 장면에서도 컷 오차 ≤ 반 프레임, 프레임 수 불변). `clip.sync`는 `in`에 장면 시작을 더하므로 같이 써도 소재 시작은 어긋나지 않는다 — 다만 슬로모·정지로 소재를 덜 쓰면 장면 끝의 소재 시각은 소리 시각보다 뒤처진다(슬로모의 뜻). 글자 등장은 `onBeat`·`fromBeat` 그대로 |
| 결과 검사 | 정지 프레임 구간은 `intended: true`(§11). 슬로모는 계속 움직여 이상으로 안 잡힌다 |
| `transition.softness` (wipe) | 0~1(기본 0 = 직선), 이동 축 길이에 대한 가장자리 띠 폭 비율. 축을 0~1로 정규화해 띠 안에서 알파가 smoothstep으로 오른다(`front = e·(1+softness)`라 끝에서 띠가 화면을 벗어난다). 0이면 3판과 같은 직선 경로 |
| `motion.softness` (wipe-in) | 같은 뜻 — 열리는 길이(박스 폭+양쪽 여백)에 대한 띠 폭 비율. `element_rect`의 열린 폭은 띠 끝까지(`×(1+softness)`)로 잰다 |
| 도형 `style.shadow` | `{dx, dy, blur, color}` — 글자와 같은 형식. `rect`·`rrect`·`ellipse`(채움+테두리 실루엣)에 쓴다. `line`·`image`에는 못 쓴다(검증이 거절). 실루엣을 번짐 여백을 둔 레이어에 그려 상자 흐림(반지름 blur/2, 가로·세로 한 번씩)을 먹이고 (dx, dy)만큼 옮겨 도형 아래에 합성한다. 모션의 이동·배율·투명도를 따른다 |
| 요소 위치와 그림자 | `element_rect`는 그림자를 넣지 않는다(글자 그림자와 같은 규칙) — 도형의 `x…h`는 도형 자체의 자리다 |

시험 영상(4판 어휘 반영: pace 장면 0.4~1.5초 0.35배, zoomin 장면 1.0~1.8초 정지, action 전환 wipe `softness 0.35`, 가림막 글자 `softness 0.4`, 패널·칩 그림자): 18.9초 1080x1920, 소리 포함, 렌더 39.1초(영상 1초에 약 2.07초). 정지 구간의 프레임 반복을 접촉 시트로 눈으로도 확인했다. 시험 스크립트·재료는 쓰는 쪽 저장소(autocastify)로 옮겼다.

테스트(`engine/tests/cli.rs`·`http.rs`): 느린 재생·정지의 소재 시각을 **프레임 바이트 비교**(장면 1.0초 = 소재 0.5초, 정지 구간 네 시각이 같은 프레임, 풀린 뒤 이어짐)와 렌더된 MP4의 프레임 차이(정지 구간 안 < 풀린 뒤)로 확인, 속도 검증 거절, 속도 구간+박자 컷·프레임 수, 부드러운 wipe·wipe-in의 가장자리 색 띠(직선은 순수색만), 도형 그림자의 위치·번짐·그림자 없음 대조, 그림자 거절 규칙, 정지 프레임 의도 판정.
한계: 슬로모는 프레임을 복제할 뿐 중간 프레임을 만들지 않는다(30fps 소재의 0.35배는 약간 끊겨 보인다). 속도는 즉시 바뀐다(이징 없음). 이미지·선 그림자, 글로우는 없다. 속도 구간마다 ffmpeg를 다시 여는 비용이 있다.


## 14. 게임 로고·스크린샷 소재, 소개 영상 본보기 개선 (2026-12-06)

**소재 찾기 `find_game_assets`** — 연동 앱의 `POST /integration/apis/game-assets/lookup`(autocastify `a4a4c5f93`, 스팀 공개 상점 → 파일 저장소 `game-assets` 버킷, 결과 캐시 찾음 30일·못 찾음 7일)을 부르는 얇은 도구. `find_trailer`·`fetch_clip`과 같은 꼴(`ops::find_game_assets`)이고, 응답은 가공 없이 그대로 전한다.

| 표면 | 이름 |
|---|---|
| MCP | `find_game_assets {appid \| name, screenshotLimit?, refresh?}` |
| HTTP | `POST /video/apis/game-assets/lookup` |
| CLI | `video mcp`(표준입출력 MCP)로 같은 도구. 스크립트용 한 번 호출: `scripts/game-assets.py <appid\|이름> [수]`(임시 엔진을 띄워 MCP `tools/call`만 쓰고 내린다) |

- 요청 계약: `appid`(숫자, 우선) 또는 `name`(스팀 상점 이름과 **같은 것만** — 콘솔 전용 게임은 `NOT_FOUND`, 번역된 이름은 `appid`) 중 하나, `screenshotLimit`(0~20, 기본 6), `refresh`. 엔진은 둘 다 없으면 연동 앱에 가기 전에 거절한다.
- 응답: `status(FOUND|NOT_FOUND)`·`logo`(배경 투명 PNG)·`banner`·`hero`·`screenshots[]`(각 `url`·`width`·`height`·`hasAlpha`·`sourceUrl`)·`colors`·`missing[{kind, reason}]`·`cached`·`notice`. `url`은 파일 저장소 주소라 문서 `sources.<이름>: {kind: image, path: url}`에 그대로 쓴다(엔진이 PNG로 받아 캐시한다).
- 실측(2026-12-06, Hades II appid 1145350): 로고 640x360 `hasAlpha: true`, 배너 460x215, 히어로 1920x620, 스크린샷 1920x1080, `missing` 없음. 저작권은 판정하지 않는다(`notice`) — 시험 영상은 로컬 확인용이다.
- 연동 앱의 실행 중 인스턴스(3360)에는 아직 이 엔드포인트가 올라 있지 않았다(pm2가 옛 빌드). 시험은 새로 빌드한 연동 API를 **다른 포트(3361)**로 따로 띄워 `AUTOCAST_INTEGRATION_URL=http://127.0.0.1:3361`로 불렀다(3360은 건드리지 않았다). 배포는 autocastify 쪽 일이다.

**본보기 문서·작성 안내 개선**(3판 영상 판정, `engine/guide/game-intro.example.json`·`authoring-guide.md`·본보기 문서): ① 로고 자리에 네모 배너를 붙이던 것을 **배경 없는 로고**로 바꾸고(없을 때만 배너, 가장자리를 녹임) ② 「죽음을 넘어서」 판을 글자에 맞췄다(높이 400→240, 글자 88→130) ③ 번쩍임은 효과 3프레임·세기 0.5, 전환 0.2초·세기 0.6으로 줄이고 칩은 그림이 보이는 장면으로 옮겼다 ④ 글자를 110~150으로 키우고 글자 꼴을 둘(흰+검정 테두리, 강조색)로 통일 ⑤ `dip` 0.3→0.2초. ⑥ 소리는 손대지 않았다(측정상 조정 불필요, 장면 전환과 소리의 맞음은 사람 귀 판정이 남는다). 새 장면: hook에 로고 등장, `shots` 장면에 스크린샷 두 장 넘기기(액자·그림자·이름 칩), outro에 로고. `pace` 장면은 `shots`로 바뀌고 느린 재생은 `action`으로 옮겼다. 빠뜨림 하나: 3.5~3.8초의 검은 화면 0.3초는 `dip`이 아니라 **소재 예고편 자체가 검게 넘어가는 구간**이다(결과 검사 `blackdetect`가 dip 구간 밖에서 잡음) — 소재를 바꾸거나 `clip.in` 위치를 옮겨야 한다.

시험 영상: 18.9초 1080x1920, 소리 포함(스크립트·산출물은 쓰는 쪽 저장소로 옮겼다). 테스트(`engine/tests/http.rs`): 가짜 연동 앱으로 MCP `find_game_assets` → 요청 본문이 계약대로 가는지 → 돌아온 주소(로고·스크린샷)로 본보기 문서를 채워 validate·렌더 완료, NOT_FOUND 전달, 연동 앱이 닫혔을 때 `INTEGRATION_UNREACHABLE`, 인자 없음 거절. 한계: 스팀 소재만 된다(콘솔 전용 게임·인디 중 스팀에 없는 것은 NOT_FOUND). 본보기의 `speeds`는 장면이 1초 이상이라는 가정이다(`from`이 장면 길이를 넘으면 검증이 거절한다) — 박자가 촘촘하면 `from`을 줄인다.

## 15. 예고편 구간 고르기 `scout_trailer` (2026-12-06)

**문제** — 모델이 예고편 내용을 못 보고 `fetch_clip in:0`으로 받으면 제작사 로고·검은 도입만 담긴다(콘솔 편집기 실측: 엘든 링 소개 12초가 전부 반다이남코·프롬소프트웨어 로고와 검은 화면). 그래서 `fetch_clip` 앞에 "영상을 훑어 쓸 곳과 건너뛸 곳을 잰 값으로 알려 주는" 단계를 둔다.

**표면** — MCP `scout_trailer {videoId | source, length?=5, max?=5, maxHeight?=360, scanSeconds?=300, sheet?}` · HTTP `POST /video/apis/trailers/scout` · CLI `video scout <소재> [--length] [--max] [--sheet out.png]`. 구현은 `engine/src/scout.rs`(분석·시트)와 `ops::scout_trailer`(받기·응답).

**받기** — `videoId`면 연동 앱 `youtube/clips`로 **360p 사본 한 편**만 받는다(objectKey `video-engine-scout/<id>-360p.mp4` 고정 → 같은 영상은 다시 받지 않는다, 연동 앱 한도·캐시를 그대로 따른다). 엔진은 그 주소를 ffmpeg로 직접 읽고 고화질은 받지 않는다. 소재를 직접 줄 때(`source`)는 연동 앱이 필요 없다.

**재는 법** — 4fps 96×54 회색 프레임 + 8kHz 소리. 표본마다 밝기(mean)·평탄도(중앙 밝기 ±10 안 픽셀 비율)·움직임(앞 표본과의 평균 절대 차)·소리 세기(RMS).
- 표본 종류: **검정**(밝기<14·평탄>0.95) · **카드**(평탄≥0.75·움직임<12 — 한 색 배경 위 로고·글자, 나타나고 사라지는 중 포함) · **어둠**(밝기<30·움직임<2.5) · **정지**(움직임<4·평탄≥0.6, 연속 1초 이상일 때만 카드) · 그 밖은 장면.
- 건너뛸 구간: 비(非)장면 표본을 이어 붙인다(사이 0.5초 이하 장면은 무시). 도입·끝이 아닌 1초 미만은 컷 사이 숨이라 뺀다. `kind`는 card·black·dark, `reason`에 위치·길이·까닭.
- 후보: 길이 `length` 창을 0.5초씩 밀며 장면 표본 ≥90%·움직임 평균 ≥8인 창만 점수화 — 0.4×움직임 + 0.2×컷 밀도(움직임>22 표본/초, 1.5/초에서 포화) + 0.2×소리(상위 5% 대비) + 0.2×밝기(110 근처가 최고). 겹치지 않게 상위 `max`개.
- 응답: `skip[]`, `candidates[]{rank,start,duration,score,measures{brightness,motion,cutsPerSecond,loudness},reason}`, `contactSheet{url,png,rows}`, `fetched`. MCP는 시트 PNG를 이미지 콘텐츠로도 싣는다(콘솔 편집기 AI가 보는 쪽).
- **접촉 시트** — 후보마다 한 줄(구간을 4등분한 지점 프레임 240×135, 왼쪽 위 흰 네모 개수 = 순위), 마지막 줄은 건너뛸 구간 대표 프레임(빨간 테두리).

**검증(실측, 360p 사본)** — 엘든 링 예고편 155초: 도입 0~23.3초(검은 도입·반다이남코·프롬소프트웨어 로고·안개 속 도입)를 건너뛸 구간으로, 후보 1~5위는 전부 게임 장면. 발라더스 게이트 3 105초: 도입 0~7.3초(라리안 로고·검은 화면)·끝 카드·끝 검정을 건너뛰고 후보는 게임 장면. 테스트: `cargo test --release scout`(분류·구간 묶기 단위, 합성 영상 MCP 통합).

**한계** — 휴리스틱이다: 어두운 게임 장면이 길게 정지하면 카드로 잘못 건너뛸 수 있고(앞 시트 건너뛸 줄의 네 번째 칸), 움직임이 적은 끝 카드(불꽃이 이는 로고 등)는 일부만 잡힌다. 후보가 건너뛸 구간에 걸치지 않는 것을 보장하는 도구이지 "좋은 장면"을 판정하지는 않는다 — 시트를 보고 고른다. 박자·컷 맞춤은 `extract_beats`가 이어 맡는다.

**안내 반영** — `authoring_guide`(순서에 scout_trailer 추가, in:0 금지), `find_trailer`·`fetch_clip` 도구 설명, 본보기 문서(`game`·`game2`·`game3` 세 구간을 장면마다 나눠 깐다. 소리·박자는 `game`).

## 16. 편집기 화면·채팅을 엔진이 낸다 (2026-12-07)

`video serve`가 편집기 웹 화면(`editor/dist`)과 채팅 반복(대화 저장·프레임 그림 첨부·모델 호출)까지 스스로 낸다 — 오토캐스티파이 없이 돈다. 구성·모델 호출 상대·환경 값은 `docs/editor.md`가 정본이다.

## 17. 시안 → 허락 → 템플릿 → 영상, 템플릿 (2026-12-22)

**원칙(사람 12-22)**: 영상은 AI가 요청마다 시안을 새로 만들고, 사람이 허락하면 그 시안대로 영상을 찍어 내는 템플릿을 새로 만든다. 예시 문서를 골라 값만 바꾸는 것이 아니다 — 칫솔 소개는 칫솔용으로 새로 짠다. 그전 안내(「본보기를 골라 `fill`대로 채운다」)는 이 원칙과 어긋나 없앴다: `authoring_guide`의 `examples`·`fill`·`example`·`exampleName`·`exampleFill`을 지우고 요소·효과 쓰임을 보이는 `usageExamples`(각 항목에 「고르거나 채워 쓰는 틀이 아니다」 `note`)만 남겼다. 순서는 ① 시안(장면 구성+장면마다 `render_still`) ② 사람 허락 ③ `template_save` ④ 자료를 넣어 `template_render`.

**템플릿 문법**(`engine/src/template.rs`, 코드·식 없이 이름 바꿔치기와 장면 복제뿐):
- 자료 자리: 문서 글자 값 어디든 `{{이름}}`. 값 전체가 `"{{이름}}"` 하나면 자료의 JSON 형(숫자·참거짓)이 그대로 들어간다.
- 반복 장면: 템플릿의 `repeatScene`(장면 id) 하나를 `rows` 행마다 복제한다(장면·요소 id에 `-1`, `-2`… 가 붙는다). 그 장면 안에서 행 값과 `{{_index}}`(1부터)를 쓴다. 다른 장면·`meta`·`theme`은 공통 `data`로 채운다.
- 행마다 다른 소재: `sources` 이름에 `{{_index}}`가 든 항목(`"img{{_index}}"`)은 행마다 하나씩 만들어진다. 요소의 `source`도 `"img{{_index}}"`로 쓴다.
- 자료가 모자라면 `MISSING_DATA`(빠진 이름 목록), `repeatScene`이 있는데 `rows`가 없으면 `MISSING_ROWS`.

**동작**: `template_save{name, document, repeatScene?, sample{data, rows}, description?, format?}`(견본으로 채운 문서가 검증을 통과해야 저장, 같은 이름은 덮어쓴다, 저장 위치 `<데이터>/templates/<name>.json`) · `template_list` · `template_get` · `template_fill{template, data, rows}`(채워 검증만) · `template_render{template, data, rows, quality?, upload?}`(문서를 등록하고 렌더 제출, 응답 `job_id` = 렌더 작업 id → `render_status`·`inspect_result`; 자동화 흐름의 app_call로 부르는 긴 일 꼴).

시험: `engine/src/template.rs` 단위 2건, `engine/tests/http.rs::template_saves_fills_and_renders_rows`(상품 5행 → 저장 → 모자란 자료 거절 → 채워 검증 6장면 → 렌더 COMPLETED·`frameCountMatches`).

## 18. GPU 인코딩 — 되는 기계에서만 쓰고 결과에 적는다 (2026-12-28 설계, 12-29 구현 — GPU 인코드는 실측 전)

**원칙**: 같은 문서는 GPU가 있든 없든 끝까지 렌더된다. 엔진이 뜬 기계에서 GPU가 실제로 되는지 스스로 재서 쓰고, 무엇으로 돌았는지 결과에 적는다. 사람이 켜고 끄는 칸(화면·HTTP·MCP·문서 필드)은 만들지 않는다.

**범위**: 첫 판은 인코드만(`h264_nvenc`). 그리기를 GPU로 옮길지는 단계별 시간을 잰 뒤 따로 정한다. WSL에는 NVIDIA Vulkan 드라이버 파일이 없을 수 있어 `wgpu`가 GPU를 잡는다고 가정하지 않는다.

**되는지 재기**
- 장치 파일·라이브러리·인코더 목록에 있다는 것은 되는 증거가 아니다. 검은 화면이 아닌 1080x1920 프레임 몇 장을 `h264_nvenc`로 실제 인코드해 종료 코드 0과 프레임 수가 맞을 때만 「된다」다. 제한 시간을 두고, 넘으면 「안 된다」다.
- 프로세스마다 한 번 재고 기억한다. `serve`·`mcp`는 뜰 때 뒤에서 재고, CLI는 첫 렌더 때 잰다. 재는 일이 실패해도 렌더는 실패하지 않는다.
- `core --job`은 렌더마다 새 프로세스라 매번 다시 재게 된다(CPU뿐인 기계에서도 첫 프레임 전 약 0.3초). 환경 값 `VIDEO_DEVICE_FILE`에 파일 경로를 주면 잰 결과를 거기 남기고 다음 프로세스가 읽는다. 값이 없으면 지금처럼 프로세스마다 잰다.
  - 남기는 것은 재 본 후보 `ffmpeg`들의 실제 경로·크기·고친 때와 고른 장치다. 후보가 하나라도 달라졌거나, 24시간이 지났거나, 파일이 없거나 읽히지 않으면 다시 잰다. 24시간은 드라이버가 나중에 살아난 기계를 다시 알아보려는 값이다.
  - 남긴 결과로 GPU를 골랐는데 인코드가 도중에 죽으면 파일을 지운다. 그 렌더는 아래 「도중 실패」대로 CPU로 끝난다.
  - 쓰기는 임시 파일 뒤 이름 바꾸기로 한다. 읽기·쓰기가 실패해도 렌더는 실패하지 않는다. `VIDEO_FORCE_CPU=1`이면 읽지도 쓰지도 않는다.
- 인코드에 쓸 ffmpeg는 `PATH`에 있는 `ffmpeg`들을 순서대로, 그다음 `/usr/bin/ffmpeg`를 재서 처음 되는 것이다. 먼저 잡히는 것이 NVENC 없는 정적 빌드인 기계가 있다. 디코드·검사·CPU 인코드는 지금처럼 `PATH`의 첫 `ffmpeg`를 쓴다.

**화질**: `quality`의 이름과 값(`x264Preset`·`crf`)은 바꾸지 않는다. GPU에서는 엔진이 NVENC의 단계(`ultrafast`·`superfast` → p1, `veryfast`~`fast` → p4, `medium` → p5, `slow` → p6, 그보다 느리면 p7)와 `cq`(= `crf`, 0은 1)로 옮긴다. 🔴 이 값은 SSIM으로 맞춰 본 것이 아니다 — 옮긴 값은 같은 원본 프레임에 견준 SSIM이 CPU 결과보다 0.005 넘게 낮지 않아야 하고, GPU가 되는 기계에서 처음 잴 때 확인해 고친다.

**도중 실패**: GPU 인코드가 도중에 죽으면 처음부터 CPU로 한 번 다시 렌더한다. 진행률은 0부터 다시 센다. 취소는 실패가 아니므로 다시 하지 않는다. 입력 오류처럼 CPU에서도 나는 실패는 CPU 쪽 오류로 끝난다.

**결과에 남는 것** — CLI `render` 출력과 렌더 작업 `result`에 같은 꼴로 싣는다. 이미 있는 필드는 그대로다.

```jsonc
"encode": { "device": "gpu", "encoder": "h264_nvenc", "fallbackReason": null },   // CPU면 "cpu"·"libx264", 되돌아왔으면 까닭 한 줄
"timings": { "decodeSeconds": 0, "drawSeconds": 0, "encodeSeconds": 0 }
```

- 디코드·그리기·인코드는 파이프로 겹쳐 돈다. `timings`는 렌더 순환이 각 단계에서 **기다린** 시간이다(디코드 = 프레임 읽기, 그리기 = 합성·전환, 인코드 = 파이프 쓰기 + 마지막 마감). 합이 `renderSeconds`에 가깝다.
- 편집기 화면은 미리보기 렌더가 끝나면 상단 칩 줄에 「GPU 12초」·「CPU 31초」처럼 보인다.

**시험·계측용 고정**: 환경 값 `VIDEO_FORCE_CPU=1`이면 재지 않고 CPU로 돈다. 같은 기계에서 두 결과를 견주려는 것이고 화면·API에는 내지 않는다.

**기본값**: 같은 문서로 재서 GPU가 빠르지 않은 화질 단계는 CPU를 기본으로 두고, 잰 수치를 이 절에 적는다. 아직 GPU 수치가 없어 단계별 CPU 고정은 두지 않았다(GPU가 되면 세 단계 모두 GPU).

**실측 (2026-12-29, WSL2 + NVIDIA)**
- GPU 인코드가 되지 않았다: `h264_nvenc`가 `cuInit(0) failed` 뒤 세그폴트(종료 139), `nvidia-smi`도 `Failed to initialize NVML`. 엔진은 「안 된다」로 보고 CPU로 끝까지 돈다. 재기가 죽는 기계에서는 프로세스마다 한 번 그 ffmpeg의 크래시가 생긴다.
- CPU 단계별 시간 — 20초(600프레임) 1080x1920, 영상 클립 + 글자, 세 번의 중간값. 다른 작업이 함께 돌아(부하 14~32, 24코어) 절대값은 흔들린다.

| 화질 | 전체 | 디코드 | 그리기 | 인코드 |
|---|---|---|---|---|
| preview | 16.6초 | 4.1 | 5.2 | 7.2 |
| standard | 21.3초 | 5.0 | 6.1 | 10.1 |
| high | 18.3초 | 4.3 | 5.5 | 8.3 |

인코드 기다림이 가장 크지만 절반이 안 된다. `standard`와 `high`의 순서가 뒤집힌 것은 부하 때문으로 보고 비교에 쓰지 않는다.

## 19. 콘솔과 코어 — 두 프로세스로 돌기 (2026-12-28 설계, 12-29 구현)

**원칙**: 문서·화면을 갖는 쪽(콘솔)과 소재를 풀어 그리는 쪽(코어)을 다른 프로세스, 다른 PC로 나눌 수 있다. 나누지 않으면 지금과 똑같이 한 프로세스로 돈다. 엔진은 코어가 어디서 어떻게 뜨는지 모른다 — 띄우는 명령 하나만 안다.

```mermaid
flowchart LR
  ui["편집기·HTTP·MCP"] --> con["콘솔<br>문서·템플릿·렌더 기록·결과 원본"]
  con -->|"설정 없음"| inproc["같은 프로세스의 엔진"]
  con <-->|"VIDEO_CORE_COMMAND<br>표준 입출력, JSON 한 줄씩"| pipe["video core<br>또는 다른 PC로 잇는 연결 프로그램"]
```

### 19.1 누가 무엇을 하나

기준은 하나다: **소재를 처음부터 끝까지 풀거나 프레임을 그리는 일은 코어, 나머지는 콘솔.**

| 쪽 | 하는 일 |
|---|---|
| 콘솔 | 문서·판·템플릿·대화, 렌더 줄과 기록, 결과 MP4·프레임 PNG의 보관, 문서 검증, 타임라인·요소 위치, 원격 소재 내려받기, 연동 API·파일 저장소 호출, 알림 |
| 코어 | `render` · `frame` · `beats`(박자) · `scout`(구간 고르기와 접촉 시트) · `inspect`(결과 검사) |

- 문서 검증은 콘솔이 `ffprobe`로 길이·소리 유무만 읽는다. 검증이 박자를 써야 하면 그 몫만 코어의 `beats`에 맡긴다. 그래서 `resolve::prepare`는 박자 뽑는 함수를 밖에서 받는다.
- 코어는 연동 주소·저장소 주소·http 소재를 모른다. 콘솔이 먼저 파일로 받아 두고 파일만 넘긴다.
- 한 프로세스일 때와 두 프로세스일 때 같은 함수가 일을 한다. 갈리는 곳은 `ops`·`jobs`가 엔진을 부르는 자리 하나다.

### 19.2 켜는 법

| 이름 | 뜻 |
|---|---|
| `VIDEO_CORE_COMMAND` | 코어를 띄우는 명령. 글자 배열 JSON(`["/path/video","core"]`)이고 셸을 거치지 않는다. 없으면 한 프로세스로 돈다. 꼴이 틀리면 서버가 뜨지 않고 까닭을 낸다 |
| `video core` | 표준 입출력으로 일을 받는 코어. 화면·HTTP·MCP를 열지 않는다 |
| `video core --job <폴더>` | 렌더 하나만 하고 끝나는 코어(§19.5) |
| `VIDEO_CORE_WORK` | 코어의 일 폴더. 콘솔이 같은 PC에 띄울 때는 `<데이터>/core-work`를 준다(콘솔 환경에 이미 있으면 그 값). 없으면 임시 폴더 |
| `VIDEO_CORE_IDLE_SECONDS` | 콘솔이 쉬는 코어를 내리기까지의 초. 시험이 짧은 값을 주려고 둔다. 없으면 1800(30분) |

- 렌더 요청(HTTP·MCP)에 선택 필드 `target`(영문·숫자·`._-`, 64자까지)을 더한다. 어느 PC의 코어로 보낼지 적는 이름이고, 콘솔은 뜻을 모른 채 줄에 실어 보낸다. `VIDEO_CORE_COMMAND`가 없는데 `target`을 주면 400 `CORE_TARGET_UNAVAILABLE`이다. `video core`는 `target`이 든 일을 `TARGET_UNKNOWN`으로 실패시킨다(몰래 제가 그리지 않는다).
- 미리보기·박자·구간·검사는 `target` 없이 간다. 기본 코어가 한다.
- 콘솔은 떠 있는 코어를 이어 쓰고, 마지막 일이 끝난 지 30분이 지나면 표준 입력을 닫는다. 60초였을 때는 다시 띄우는 시간이 쉰 뒤의 첫 미리보기에 얹혀 한 프로세스일 때보다 94ms(10회 가운데값) 느렸다. 끝없이 띄워 두지는 않는다 — 코어를 잇는 쪽이 코어가 쉴 때를 기다려 새 판으로 바꾸기 때문이다.
- 사람이 편집기 화면을 열거나 문서를 열면(`GET /documents/{id}/settings`) 코어를 뒤에서 미리 띄운다. 이미 떠 있으면 쉰 시간만 다시 센다. 화면이 10초마다 다시 읽는 주소(`/editor/engine`·`/editor/threads`)에는 걸지 않는다. 걸면 화면을 켜 둔 동안 코어가 내려가지 않는다.
- 미리 띄우기는 그 요청의 답을 늦추지 않는다. 실패하면 까닭을 표준 오류에 적고 콘솔은 그대로 돈다. 코어가 떠 있지 않으면(미리 띄우기 실패, 도중에 죽음) 다음 일이 새로 띄운다. 스스로 되풀이해 띄우지 않는다.
- 미리 띄우는 중에 일이 오면 둘을 띄우지 않고 그 코어를 기다려 쓴다.
- `video core`는 `ready`를 보낸 뒤 뒤에서 시험 그리기를 한 번 한다. 새로 뜬 프로세스의 첫 그리기가 느려, 앱을 다시 띄운 뒤의 첫 미리보기에 그 몫(약 18ms)이 얹히기 때문이다. `ready`와 먼저 온 일의 답을 늦추지 않고, 결과는 버리며, 실패해도 코어는 그대로 돈다. `video core --job`은 하지 않는다.
- `VIDEO_RENDER_CONCURRENCY`는 `target`마다 센다. 한 PC의 긴 렌더가 다른 PC의 렌더를 막지 않는다.

### 19.3 줄 약속

JSON을 한 줄에 하나씩 주고받는다. 한 줄은 1MB까지다. 표준 오류는 로그다. 모르는 종류의 줄을 받으면 무시하지 않고 그 일을 실패시킨다.

| 방향 | `type` | 내용 |
|---|---|---|
| 콘솔 → 코어 | `hello` | `protocol`(1), `version` |
| 코어 → 콘솔 | `ready` | `protocol`, `version`. 하나라도 다르면 콘솔은 일을 맡기지 않고 `CORE_VERSION_MISMATCH`로 실패시킨다 |
| 콘솔 → 코어 | `render` · `frame` · `beats` · `scout` · `inspect` | `job`, `target?`, `files`, 일마다의 인자 — `render`: `doc`·`quality`{name,x264Preset,crf}·`beats`(결과에 그대로 실을 박자 보고) · `frame`: `doc`·`frame`(전체 프레임 번호) · `beats`: `source`·`start`·`duration`·`mode`·`minConfidence` · `scout`: `source`·`length`·`max`·`sheet` · `inspect`: `source` |
| 콘솔 → 코어 | `cancel` | `job` |
| 콘솔 → 코어 | `attach` | `job`, `target?` — 콘솔이 다시 뜬 뒤 전에 맡긴 렌더를 이어 받겠다는 뜻 |
| 콘솔 → 코어 | `close` | `job` — 결과를 다 받았으니 일 폴더를 지워도 된다 |
| 코어 → 콘솔 | `progress` | `job`, `done`, `total`. 0.2초에 한 번까지 |
| 코어 → 콘솔 | `done` | `job`, `files`(결과), `result`(지금 결과에 싣는 값 그대로) |
| 코어 → 콘솔 | `failed` | `job`, `code`, `message`. 취소면 `CANCELLED`, 모르는 일이면 `JOB_UNKNOWN` |

- 문서는 박자를 다 푼 것(`resolve::prepare`의 결과)을 보낸다. 코어는 다시 풀거나 검증하지 않는다. 숫자가 오가며 바뀌면 프레임이 달라지므로 `serde_json`의 `float_roundtrip`을 켠다.
- `render`와 `frame`은 함께 돌 수 있다. 렌더 중에도 미리보기가 기다리지 않는다.
- 실패 글과 HTTP 오류 코드는 한 프로세스일 때와 같다.

### 19.4 파일

내용은 통로에 싣지 않고 `files` 목록으로만 말한다: `[{ "sha256", "bytes", "path" }]`.

- 문서 안의 소재·서체 경로는 `sha256:<해시>`로 바꿔 보낸다. 코어는 `files`에 있는 해시만 연다. 절대 경로·상대 경로·http 주소가 남은 문서는 `FILE_NOT_LISTED`로 거절한다.
- `source`와 문서의 경로는 `sha256:<해시>`다. `done`의 `files`는 렌더의 MP4, 프레임의 PNG, `scout`의 접촉 시트 한 개이고 나머지 일은 비어 있다.
- `path`는 **받는 쪽이 여는 경로**다. 같은 PC면 콘솔이 적은 원래 경로를 그대로 열어 사본을 만들지 않는다. 다른 PC로 잇는 연결 프로그램은 파일을 옮긴 뒤 `path`를 그 PC의 경로로 바꿔 넘긴다. 돌아오는 `done`의 `files`도 같다.
- 같은 해시를 이미 가진 PC에 다시 보내지 않는 것과 그 캐시를 비우는 것은 옮기는 쪽(연결 프로그램)이 한다. 콘솔은 해시를 정확히 주는 것까지가 몫이다.
- 코어는 받은 파일을 고치지 않고, 쓰기는 제 일 폴더 안에서만 한다.
- 콘솔은 결과 파일의 크기와 해시를 맞춰 보고 데이터 폴더로 옮긴 뒤 `close`를 보낸다.
- 해시는 경로·크기·고친 시각이 같으면 다시 재지 않는다(`<데이터>/cache/hashes.json`). `video files <문서>`가 같은 목록을 `{ok, files}`로 낸다.
- 이미지는 콘솔이 PNG로 푼 것을 보낸다. 파일 이름에 확장자가 없을 수 있으므로 PNG인지는 내용으로 가른다.

### 19.5 렌더 하나만 하는 코어

긴 렌더를 콘솔과 떼어 끝까지 돌리는 환경을 위한 꼴이다. `video core --job <폴더>`는 `<폴더>/input.json`(`render` 줄과 같은 꼴)을 읽고 `<폴더>/out/video.mp4`와 `<폴더>/result.json`을 쓴다. `files`의 상대 경로는 그 폴더 기준이다.

- 표준 출력에는 `{"progress": 0~1}` 줄만 낸다.
- 성공이면 종료 코드 0이고 `result.json`은 `done`의 `result`다. 실패면 0이 아니고 `result.json`은 `{"error": {"code", "message"}}`다.

### 19.6 끊김과 끝

- **취소**: 콘솔이 바로 `CANCELLED`로 적고 `cancel`을 보낸다. 코어는 그 일의 ffmpeg까지 내리고 일 폴더를 지운 뒤 `failed`로 답한다. 그 답이 올 때까지 렌더 자리를 비우지 않는다.
- **콘솔이 끝남**: 코어는 표준 입력이 끝나면 모든 일을 취소하고 ffmpeg를 내리고 일 폴더를 지운 뒤 끝난다.
- **코어가 죽음**: 맡긴 일은 종료 코드와 표준 오류 끝 줄을 까닭으로 실패한다. 다음 일은 새로 띄워 맡긴다. 다른 코어나 같은 프로세스로 몰래 옮기지 않는다.
- **콘솔이 다시 뜸**: 두 프로세스로 돌던 `RENDERING` 작업은 바로 실패로 적지 않고 `attach`를 보낸다. 잇는 쪽이 그 일을 알면 진행과 결과가 이어지고, `JOB_UNKNOWN`이면 지금과 같은 글로 실패한다. `video core`는 늘 `JOB_UNKNOWN`으로 답한다(콘솔과 함께 끝나므로 이어 줄 것이 없다). 이어 받은 뒤에도 업로드가 되도록 렌더 기록에 `upload`·`target`을 남긴다.

### 19.7 코어를 잇는 쪽이 알 것

- `job`은 영문·숫자·`._-`만 쓴다. 렌더의 `job`은 렌더 작업 id다. 코어는 `close`를 받을 때까지 그 일의 결과 파일을 둔다.
- 코어의 실패 `code`: `FILE_NOT_LISTED` · `TARGET_UNKNOWN` · `JOB_UNKNOWN` · `CANCELLED` · `UNKNOWN_TYPE` · `INVALID_MESSAGE` · 일마다 `RENDER_FAILED`·`BEATS_FAILED`·`SCOUT_FAILED`·`INSPECT_FAILED`·`INTERNAL_ERROR`. 콘솔이 내는 것: `CORE_START_FAILED` · `CORE_VERSION_MISMATCH` · `CORE_EXITED` · `CORE_PROTOCOL` · `CORE_RESULT_INVALID` · `CORE_LINE_TOO_LONG`(HTTP 502).
- 코어는 표준 입력이 끝나면 도는 일을 취소하고, 취소를 살피지 않는 짧은 일(프레임·박자·구간·검사)은 끝나기를 기다린 뒤 끝난다.
- `ready`는 콘솔이 30초까지 기다린다.

### 19.8 GPU(§18)와 만나는 곳

GPU가 되는지 재는 것은 엔진이 도는 프로세스의 일이다. 두 프로세스면 콘솔은 재지 않고 코어가 재며, `encode`·`timings`는 `done`의 `result`에 실려 온다.

### 19.9 실측 (2026-12-29)

고치기 전 바이너리와 번갈아 쟀다. 문서는 20초(600프레임) 1080x1920, 영상 클립 + 글자, `VIDEO_FORCE_CPU=1`, 24코어에 다른 작업이 함께 돌던 상태(부하 9~11). HTTP 요청부터 답까지의 중간값이다.

| 갈래 | 미리보기 한 장(10번) | 렌더(5번) |
|---|---|---|
| 고치기 전 | 272ms | 13.66초 |
| 한 프로세스 | 269ms | 13.40초 |
| 두 프로세스(떠 있는 코어) | 272ms | 13.72초 |

500MB 소재의 첫 해시는 약 0.25초(파일 캐시가 데워진 상태, `sha256sum`과 같은 수준)이고, 다시 쓸 때는 기억한 값을 써 프레임 요청 전체가 0.01초였다.
