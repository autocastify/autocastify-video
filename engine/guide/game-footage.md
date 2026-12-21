# 게임 소개 영상 — 소재 찾기

게임 소개 영상(예고편 구간·로고·스크린샷을 깐 영상)을 만들 때만 읽는다. 쓰는 법 일반은 `guide`가 정본이고, 여기는 게임 소재를 받는 순서만 담는다. 소재는 시안대로 새로 짠 문서의 `sources`에 넣는다(예시 문서 `usageExamples`를 복사해 쓰지 않는다).

## 소재를 받는 순서
1. find_trailer{title} → videoId (못 찾으면 makerNames에 제작·유통사 영문 이름을 준다)
2. **scout_trailer{videoId}** → 쓸 만한 구간 후보(`candidates[].start·duration`, 잰 값 `measures`)와 건너뛸 구간(`skip` — 제작사 로고·등급 표시·검은 도입·끝 카드) + 접촉 시트(그림 한 장: 위에서부터 후보 줄, 마지막 빨간 테두리 줄이 건너뛸 구간). 그림을 보고 게임 장면인지 확인한다.
3. fetch_clip{videoId, start, duration} → videoUrl (소재 주소) — **후보의 start·duration을 준다. `start: 0`(in:0)을 그대로 쓰지 않는다**: 예고편 앞은 제작사 로고와 검은 도입이라 영상 내내 로고만 나온다. 후보 1·2·3위를 각각 받아 장면마다 다른 구간을 깐다(소재 이름 예: game·game2·game3). `game`은 소리·박자·여러 장면을 맡으니 `length: 20`으로 한 번 훑은 1위를, `game2`·`game3`는 `length: 8` 안팎으로 훑은 1·2위를 쓴다(후보 길이는 그 소재가 깔릴 장면들의 길이 이상).
4. find_game_assets{appid 또는 name} → 로고(`logo.url`, 배경 투명)·스크린샷(`screenshots[].url`)·배너·대표 색 (이름은 스팀 상점 이름과 같아야 한다 — 안 찾아지면 appid)
5. extract_beats{source: 1위 구간의 videoUrl} → 박자 시각. 못 뽑으면 문서 beats.times에 직접 적는다
6. example을 채워 declarative_validate → create_document{format: "shorts-vertical"}
7. render_still로 장면마다 한 장씩 눈으로 보고 add_version으로 고친다 → render_submit

## 로고·스크린샷 (find_game_assets가 준 주소)
- 주소는 `sources.<이름>: {kind: "image", path: <url>}`에 그대로 쓰고 `image` 요소로 얹는다. 첫 장면(hook)에 **로고**를 크게(박스 900x506 안쪽, `fit: contain`, `scale-in`), 마지막 장면(CTA)에 한 번 더.
- **배경 없는 로고를 쓴다**(`hasAlpha: true`). `logo`가 없을 때만 `banner`(캐릭터가 든 네모 그림)를 쓰는데, 그대로 붙이면 상자가 떠 보이니 뒤에 어두운 그라데이션(`shape` gradient)을 깔고 박스 가장자리를 `shape` 어둡게 덮어 화면에 녹인다.
- **스크린샷 넘기기**: 같은 박스에 `image`(`fit: cover`) 두 장을 겹쳐 두고 첫 장은 `slide-left`, 둘째는 몇 박자 뒤(`fromBeat`)에 `slide-right`로 덮는다. 뒤에 `rrect` 테두리(`stroke`·`shadow`)를 깔면 액자처럼 읽힌다. 배경 소재는 어둡게(`#101018b0` 막) 눌러 스크린샷이 앞에 서게 한다.
- 스크린샷은 1920x1080(가로)이다 — 세로 화면에 박스 944x560 정도로 가운데 놓고, 그 아래 게임 이름 칩을 둔다.
