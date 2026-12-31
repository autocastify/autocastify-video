# 편집기 — 엔진이 화면·채팅까지 스스로 낸다

작성: 2026-12-07. 쓰는 쪽(콘솔·앱 호스트)이 같은 화면을 띄울 수 있다 — 이 저장소가 정본이다.

`video serve` 하나로 편집기가 돈다. 오토캐스티파이 앱(연동 API·AI 앱)이 없어도 된다.

```mermaid
flowchart LR
  B["브라우저<br>editor/dist (정적)"] -->|"GET /"| E["video serve<br>(Rust, 127.0.0.1)"]
  B -->|"/video/apis/*<br>문서·프레임·타임라인·렌더"| E
  B -->|"/video/apis/editor/*<br>말·말 목록·줄기"| E
  E -->|"대화 저장<br>data/editor/threads/*.jsonl"| D[("데이터 폴더")]
  E -->|"모델 한 걸음"| M{"설정"}
  M -->|"autocast"| A["오토캐스티파이 AI 앱<br>chats/tool-turn"]
  M -->|"anthropic"| P["모델 API 직접(curl)"]
  E -->|"도구 호출(같은 프로세스)"| T["엔진 도구 = MCP 처리기"]
```

## 구성

| 조각 | 자리 | 하는 일 |
|---|---|---|
| 화면 | `editor/` (React + Vite) | 미리보기·채팅·타임라인. 사람은 고르고 말하고, 고치는 것은 AI. 빌드 결과는 `editor/dist/`(정적 파일, git 추적 안 함) |
| 정적 서빙 | `engine/src/server.rs` `static_file` | `GET /`·`/assets/*`. 폴더 밖·숨김 파일은 404. MP4 Range 206은 그대로 |
| 채팅 | `engine/src/editor.rs` | 말 받기(202) → 모델 반복(최대 24걸음) → 진행 `status` 말 → 최종 `result` 말(새 판·번호별 결과·전후 프레임) |
| 프레임 그림 | `engine/src/editor_frames.rs` | 고른 곳 시각의 프레임을 긴 변 1280 이하 PNG로 줄이고 번호 상자를 얹어 모델에 첨부 |
| 모델 호출 | `engine/src/editor_model.rs` | 호출 상대 두 가지(아래) |

### 화면 요청은 전부 상대 경로

`/apps/<id>/` 같은 대신 전달 아래에서도 깨지지 않게, 화면은 **떠 있는 폴더 주소**(`http.ts`의 `baseUrl`) 기준으로 요청한다. 빌드는 `base: './'`라 자산 주소도 상대다. 엔진이 돌려주는 `/video/apis/files/frames/…`·`/video/apis/renders/<id>/video` 같은 절대 경로도 화면이 같은 기준으로 바꿔 쓴다. 대신 전달은 `…/apps/<id>/`를 **끝 `/` 포함**해 엔진의 `/`로 넘겨야 한다.

### HTTP

기존 `/video/apis/*`(문서·프레임·타임라인·설정·렌더)에 더해 `/video/apis/editor/*`가 있다. 모양은 오토캐스티파이 연동 앱 `/integration/apis/video-editor/*`와 같다.

| 메서드·경로 | 뜻 |
|---|---|
| `GET /video/apis/editor/engine` | `{up:true, model:"<호출 상대 한 줄>", modelReady, modelReason}` — 키 값은 없다 |
| `GET /video/apis/editor/threads` | 영상 목록 — 대화 줄기와 줄기 없는 문서(최근 순) |
| `GET /video/apis/editor/threads/<줄기>/messages?after=<n>` | `{running, documentId, version, messages[]}` — AI가 일하는 동안 `running` |
| `POST /video/apis/editor/threads/<줄기>/messages` | `{text, at?, selections?[]}` → **202** `{accepted, messageId}`. 일하는 중이면 409 `EDITOR_BUSY`, 모델 설정이 없으면 400 `MODEL_NOT_CONFIGURED`, AI 앱에 안 닿으면 409 `MODEL_UNAVAILABLE`, 없는 문서의 문서 줄기면 404 `DOCUMENT_NOT_FOUND`(읽기도) |

대화는 `<데이터 폴더>/editor/threads/<줄기>.jsonl`에 말 한 줄씩 쌓인다(말 번호는 줄기 안에서 1부터).

### 줄기 없는 문서도 목록에

문서는 채팅 말고 MCP·HTTP·CLI로도 생긴다. 그런 문서는 대화 줄기가 없어 「영상 고르기」에 안 나왔다. 엔진이 목록을 합쳐서 내고, 화면은 고르는 방법을 바꾸지 않는다.

- **문서 줄기**: 이름이 `d-<문서 id>`인 줄기는 그 문서에 묶인다. 파일이 없어도 읽을 수 있고, 첫 말을 보낼 때 파일이 생긴다. 화면이 새로 만드는 줄기는 `v-`로 시작해 겹치지 않는다. 주소 `?t=d-<문서 id>`로 문서를 바로 열 수 있다.
- **목록**(`GET …/editor/threads`): 말이 있는 줄기에, 어느 줄기의 지금 문서도 아닌 문서를 `{thread:"d-<id>", documentId, title:<문서 이름>, messages:0, updatedAt}`로 더한다. 둘을 합쳐 최근 순이다. 문서 줄기의 제목은 말이 생긴 뒤에도 문서 이름이다.
- **묶임은 바뀌지 않는다**: 문서 줄기에서 AI가 다른 문서를 만들어도 이 줄기의 문서·판은 그대로다. 새로 생긴 문서는 목록에 자기 줄로 나온다.
- **없는 문서**의 문서 줄기는 읽기·보내기 모두 404 `DOCUMENT_NOT_FOUND`.
- **판**: 말 목록의 `version`은 저장소의 최신 판이다(모든 줄기). 문서를 못 읽을 때만 마지막 결과 말의 판을 쓴다. 채팅 밖에서 쌓은 판이 있어도 AI에게 가는 「최신 n판」과 전후 비교가 맞는다.
- 화면은 목록을 10초마다 다시 읽는다. 편집기를 열어 둔 채 MCP로 만든 문서도 나온다.

### 모델을 못 부르면 보내기 전에 보인다

`GET …/editor/engine`에 `modelReady`(참·거짓)와 `modelReason`(못 부르는 까닭, 되면 `null`)을 더한다.

| 호출 상대(아래 「모델 호출 상대」) | 되는 조건 |
|---|---|
| `anthropic` | 키가 있다. 키가 맞는지는 부르지 않고는 모르므로 확인하지 않는다 |
| `autocast` | AI 앱 주소에 TCP로 닿는다(0.5초까지 기다린다). 앱 안의 모델 설정은 확인하지 않는다 |

- 까닭은 할 일까지 말한다. 키가 없어 `autocast`로 정해진 경우에는 키가 없다는 것과 AI 앱에 닿지 않는다는 것을 함께 적는다. 키 값은 적지 않는다.
- 말 보내기도 같은 판정을 쓴다. 키가 없으면 400 `MODEL_NOT_CONFIGURED`, AI 앱에 안 닿으면 409 `MODEL_UNAVAILABLE`이고 말은 저장하지 않는다(503은 화면이 「엔진이 꺼졌다」로 읽으므로 쓰지 않는다).
- 화면은 채팅 입력칸 자리에 까닭을 보이고 보내기를 막는다. 적던 글과 고른 곳은 남는다. 미리보기·타임라인·렌더는 그대로 된다. 10초마다 다시 확인해 되면 저절로 풀린다. `modelReady`가 없는 응답(앞 판 엔진)은 되는 것으로 본다.

## 모델 호출 상대 (설정)

| `VIDEO_EDITOR_MODEL_PROVIDER` | 동작 |
|---|---|
| `autocast` | 오토캐스티파이 AI 앱 `POST {AUTOCAST_AI_URL}/ai/apis/chats/tool-turn`. provider·모델은 AI 앱 설정이 정한다. 사용량 기록 이름은 「콘솔 영상 편집기」 |
| `anthropic` | 모델 API(Messages) 직접. `curl`로 부른다(키가 프로세스 목록에 보이지 않게 설정을 표준입력으로 넘긴다) |
| (안 줌) | 키가 있으면 `anthropic`, 없으면 `autocast` |

말을 받기 전에 상대를 부를 수 있는지 본다(위 「모델을 못 부르면 보내기 전에 보인다」).

🔴 **키는 환경에서만 읽는다.** 코드·문서·로그·`/editor/engine` 응답에 없다.

## 환경 값

| 이름 | 기본 | 뜻 |
|---|---|---|
| `--port` / `VIDEO_PORT` | 3500 | REST 포트. `--port`가 먼저, 다음 `VIDEO_PORT` |
| `VIDEO_ALLOWED_ORIGINS` | (없음) | 브라우저가 부를 수 있는 출처(쉼표로 여럿, 예 `https://proxy.example.com`). 없으면 Origin 요청은 전부 403 — 단 아래 같은 출처 예외. 이 출처의 호스트로 온 `Host`도 받는다 |
| `VIDEO_DATA_DIR` / `--data` | `~/.local/share/video-engine` | 문서·렌더·프레임·대화·**캐시**(`<데이터>/cache`)의 자리 |
| `VIDEO_NOTIFY_URL` / `VIDEO_NOTIFY_TOKEN` | (없음) | 주면 렌더 완료·실패 때 그 주소로 `POST {title, body, level}`(JSON, 토큰이 있으면 Bearer)을 보낸다 |
| `VIDEO_CACHE_DIR` | `<데이터>/cache` | 캐시만 따로 둘 때 |
| `VIDEO_EDITOR_DIR` | 자동 | 편집기 화면 폴더. 없으면 실행 파일 위치에서 `editor/dist/` → `editor/`(`src/` 없는 것)를 찾는다 |
| `VIDEO_EDITOR_MODEL_PROVIDER` | 위 표 | `autocast` \| `anthropic` |
| `VIDEO_EDITOR_API_KEY` / `ANTHROPIC_API_KEY` | (없음) | 모델 API 키(앞의 것이 먼저) |
| `VIDEO_EDITOR_MODEL` | `claude-sonnet-5-5` | 직접 부를 때의 모델 |
| `VIDEO_EDITOR_KEY_HELP` | (없음) | 키가 없을 때 사용자가 할 일. 주면 그 글이 `모델 API 키가 없다 — <값>`이 된다(환경 변수·AI 앱 안내 없이). AI 앱을 직접 고른 경우의 글은 그대로 |
| `ANTHROPIC_BASE_URL` | `https://api.anthropic.com` | 모델 API 주소(시험용 가짜 서버로 바꿀 때) |
| `AUTOCAST_AI_URL` | `http://127.0.0.1:3330` | AI 앱 주소(`autocast`일 때) |

**글꼴·기본 자산**: 문서에 적힌 상대 경로(`assets/fonts/…`)가 `--base` 아래에 없으면 실행 파일 위치에서 위로 올라가며(설치본 `<exe>/assets`, 소스 트리 저장소 루트) 찾는다 — 작업 폴더가 달라도 글꼴이 보인다.

### 출처(Origin) 규칙 — 같은 출처 예외

브라우저는 **같은 출처 POST에도 `Origin`을 붙인다.** 엔진이 내는 편집기 화면이 말을 보내려면 `Origin: http://<루프백 Host>`(엔진 자신)를 받아야 해서, 이것만 예외로 받는다. 다른 사이트의 요청은 Origin이 달라 여전히 403이고, `Host` 검사(루프백만)가 DNS 리바인딩을 막는다. MCP 포트는 예외 없이 Origin을 전부 거절한다.

## 실행

```bash
scripts/build-editor.sh                      # editor/dist 만들기(Node·pnpm 필요)
cd engine && cargo build --release
ANTHROPIC_API_KEY=… engine/target/release/video serve --no-mcp   # http://127.0.0.1:3500/
```

## 검증 (2026-12-07)

- 화면 테스트 `editor/` `pnpm test` — 22개(대신 전달 `/apps/video/` 아래 요청 경로 포함). 엔진 `cargo test --release` — 정적 서빙·허용 출처·`VIDEO_PORT`·채팅 반복(가짜 모델)·글꼴 위치 포함.
- 브라우저 실측 1회(`docs/assets/editor-standalone-check.png`): 오토캐스티파이 앱 없이 `video serve`만 띄우고 모델은 **가짜 Messages 서버**(`ANTHROPIC_BASE_URL`)로 두어, 말 한 줄 → 1판 생성 → 미리보기 MP4 로드(2.5초, 540x960, 탐색 가능)까지 확인했다. 진짜 모델 API는 키가 없어 부르지 않았다 — 진짜 키로 한 번 돌려 보는 것은 남은 일이다.
