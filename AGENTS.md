# autocastify-video

JSON 장면 문서를 MP4로 그리는 네이티브 영상 합성 엔진. autocastify의 Remotion 렌더를 점차 대체한다. 설계는 `docs/design.md`, 완료 기준 기법 표는 `docs/reference-techniques.md`.

## 규칙

- 브랜치: `develop`에서 개발한다. `main`은 병합 전용이다.
- 엔진은 CPU만으로 끝까지 돌아야 한다. GPU는 켜고 끄는 뒷단이다.
- JSON 문서에 코드·식을 넣지 않는다 — 엔진이 그릴 수 있는 것이 곧 스키마다.
- 사람이 막대를 끌어 고치는 편집 화면은 만들지 않는다. 제어 표면은 HTTP·CLI·MCP이고, 편집기 화면(`editor/`)은 말·고른 곳으로 AI에게 시키는 것뿐이다(`docs/editor.md`).
- 시험 영상은 로컬 확인용이다. 유튜브·사이트에 올리지 않는다.
- 로컬 포트: HTTP 3500(`HIVE_APP_PORT`로도 받는다), MCP(HTTP일 때) 3510 — autocastify 33xx·34xx와 겹치지 않는다.
- 옛 저장소 `autocastify-remotion`과 섞지 않는다.
- 언어·라이브러리는 시험 구현 뒤 확정한다(`docs/design.md` §5).
