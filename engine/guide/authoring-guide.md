# 영상 문서 작성 안내 (게임 소개 영상)

실제 게임 소개 영상 수준이 목표다 — 소재가 화면을 채우고, 컷이 박자에 맞고, 글자가 가림막 위에서 읽히고, 전환·효과가 쓰인다. 가장 빠른 길은 `example`(본보기 문서)을 복사해 `exampleFill`대로 값만 바꾸는 것이다.

## 순서
1. find_trailer{title} → videoId (못 찾으면 makerNames에 제작·유통사 영문 이름을 준다)
2. **scout_trailer{videoId}** → 쓸 만한 구간 후보(`candidates[].start·duration`, 잰 값 `measures`)와 건너뛸 구간(`skip` — 제작사 로고·등급 표시·검은 도입·끝 카드) + 접촉 시트(그림 한 장: 위에서부터 후보 줄, 마지막 빨간 테두리 줄이 건너뛸 구간). 그림을 보고 게임 장면인지 확인한다.
3. fetch_clip{videoId, start, duration} → videoUrl (소재 주소) — **후보의 start·duration을 준다. `start: 0`(in:0)을 그대로 쓰지 않는다**: 예고편 앞은 제작사 로고와 검은 도입이라 영상 내내 로고만 나온다. 후보 1·2·3위를 각각 받아 장면마다 다른 구간을 깐다(본보기의 game·game2·game3). `game`은 소리·박자·여러 장면을 맡으니 `length: 20`으로 한 번 훑은 1위를, `game2`·`game3`는 `length: 8` 안팎으로 훑은 1·2위를 쓴다(후보 길이는 그 소재가 깔릴 장면들의 길이 이상).
4. find_game_assets{appid 또는 name} → 로고(`logo.url`, 배경 투명)·스크린샷(`screenshots[].url`)·배너·대표 색 (이름은 스팀 상점 이름과 같아야 한다 — 안 찾아지면 appid)
5. extract_beats{source: 1위 구간의 videoUrl} → 박자 시각. 못 뽑으면 문서 beats.times에 직접 적는다
6. example을 채워 declarative_validate → create_document{format: "shorts-vertical"}
7. render_still로 장면마다 한 장씩 눈으로 보고 add_version으로 고친다 → render_submit

## 화면 채우기 (가장 흔한 실수)
- 세로(1080x1920) 화면에 가로 예고편을 쓸 때 배경 clip의 `fit`은 반드시 `"cover"`다. `contain`이면 소재가 작게 가운데 얹히고 위아래가 검다.
- cover로 자르는 중심은 `focus {x, y}`(0~1)로 정한다 — 인물·주인공이 있는 쪽. 장면마다 바꾸면 같은 소재도 다른 컷처럼 보인다.
- `zoom {from, to}`(1.0~1.2)로 천천히 밀어 정지 화면을 피한다.
- `grade {contrast, saturation, vignette}`로 색을 살린다(대비 1.1, 채도 1.15~1.3, 비네트 0.3~0.5).

## 장면·길이·박자
- 장면 5~7개, 전체 15~35초. 한 장면 2~5초. 첫 장면은 hook(게임 이름), 마지막은 행동 유도(CTA).
- 컷은 박자에 맞춘다: 장면 끝은 `untilBeat`, 글자·도형 등장은 `motion.onBeat`+`visible.fromBeat`, 효과는 `atBeat`. seconds류와 섞어 쓰지 않는다.
- 장면이 여럿이어도 같은 소재를 `sync: true`로 이어 쓰면 소리가 끊기지 않는다.

## 전환 (첫 장면 제외, 장면의 `transition`)
- `dip` 어두워졌다 밝아짐(분위기 전환) · `wipe`/`slide` 방향(`direction`) 있는 밀기(진행감) · `zoom` 확 당김(몰입) · `flash` 색(`color`)·세기(`intensity`)로 번쩍(강한 지점) · `fade` 부드러운 연결 · `cut` 기본.
- 길이는 0.25~0.4초. 장면마다 다른 전환을 쓰되 3종 이내로 일관되게.

## 도형·이미지·가림막 글자
- 글자가 소재 위에서 안 읽히면 그 뒤에 `shape`(rect·rrect)를 깐다: 아래쪽 어두운 그라데이션(`gradient from #00000000 to #000000dd, angle 90`), 반투명 패널(`fill #101018cc`).
- `image` 요소는 게임 배너·로고에(`fit: contain`). 도형 `wipe-in`은 띠가 그어지는 연출.
- 글자 모션: `wipe-in`(가림막이 걷히며 등장)·`scale-in`+`stagger: "char"`(글자 하나씩 튀어나옴, 글자 요소만)·`slide-left`·`fade-up`.
- 하이라이트 순간은 `clip.speeds`로 느리게(`[{"from": 1.0, "speed": 0.35}, {"from": 2.0, "speed": 1}]`)하거나 `speed: 0`으로 멈춰 잡고 그 위에 글자를 얹는다(`from`은 장면 안 초). 소리는 속도와 무관하게 1배로 흐른다.
- `wipe` 전환·`wipe-in` 모션에 `softness`(0~1, 0.3~0.5)를 주면 가장자리가 부드럽다. 패널·칩(rect·rrect)에는 `style.shadow {dx, dy, blur, color}`로 그림자를 준다.
- `flash` 효과·전환은 **짧게**(효과 3~5프레임·세기 0.5, 전환 0.2초 이하·세기 0.6) — 길거나 세면 흰 화면이 남고 그 위의 글자가 뜬다. 글자 칩은 그림이 보이는 장면에 둔다. `dip`도 0.2초 안팎(검정에 머물지 않게).
- `effects`: `shake`(frames 5~6, amplitude 10~14)와 `flash`는 하이라이트 순간 한두 번만.

## 로고·스크린샷 (find_game_assets가 준 주소)
- 주소는 `sources.<이름>: {kind: "image", path: <url>}`에 그대로 쓰고 `image` 요소로 얹는다. 첫 장면(hook)에 **로고**를 크게(박스 900x506 안쪽, `fit: contain`, `scale-in`), 마지막 장면(CTA)에 한 번 더.
- **배경 없는 로고를 쓴다**(`hasAlpha: true`). `logo`가 없을 때만 `banner`(캐릭터가 든 네모 그림)를 쓰는데, 그대로 붙이면 상자가 떠 보이니 뒤에 어두운 그라데이션(`shape` gradient)을 깔고 박스 가장자리를 `shape` 어둡게 덮어 화면에 녹인다.
- **스크린샷 넘기기**: 같은 박스에 `image`(`fit: cover`) 두 장을 겹쳐 두고 첫 장은 `slide-left`, 둘째는 몇 박자 뒤(`fromBeat`)에 `slide-right`로 덮는다. 뒤에 `rrect` 테두리(`stroke`·`shadow`)를 깔면 액자처럼 읽힌다. 배경 소재는 어둡게(`#101018b0` 막) 눌러 스크린샷이 앞에 서게 한다.
- 스크린샷은 1920x1080(가로)이다 — 세로 화면에 박스 944x560 정도로 가운데 놓고, 그 아래 게임 이름 칩을 둔다.

## 숫자·그래프·강조 글자·배경 움직임 (시세·수치 영상)
- **숫자가 올라가게**: 글자 요소에 `count {from, seconds, delay}`. `value`는 **끝값 그대로**(`"$1,234.56"`, `"▲ 3.2%"`) 쓴다 — 첫 숫자만 `from`(기본 0)에서 끝값까지 올라가고, 소수 자릿수·천 단위 쉼표·앞뒤 기호는 `value` 모양을 따른다. 1~1.5초가 읽기 좋다. 보이기 시작(`visible.fromSeconds`)한 뒤부터 센다.
- **일부 글자만 강조**: `spans [{text: "3.2%", color: "#ff9f1c", weight: 900}]` — `text`가 `value`에 나타나는 모든 자리가 칠해진다(`color`·`weight` 중 하나 이상). 자막에서 숫자만 강조색으로 할 때 쓴다. `count`와 함께 써도 된다.
- **그래프**: `kind: "chart"` + `chart {type: "line"|"bar", values: [...], color, seconds, delay}`. 선은 왼쪽부터 그어지고(`fill`을 주면 선 아래가 옅게 채워진다) 막대는 바닥에서 차례로 자란다(`colors`로 막대마다 색). 박스는 그래프 영역 전체 — 값 라벨은 따로 글자 요소로 얹는다. 범위는 `min`·`max`로 고정하면 여러 그래프를 같은 눈금으로 비교한다.
- **정지 화면이 멈춰 보이지 않게**: 소재 클립이 없는 표·카드 장면은 `background.ambient {kind: "drift", from, to, angle: 90, swing: 20, period: 10, glow: "#4d7cff", glowOpacity: 0.18}`을 준다. 그라데이션 각도가 천천히 흔들리고 빛무리가 떠다닌다(전체 시각 기준이라 장면이 이어져도 끊기지 않는다). 전체 화면 그라데이션 `shape`를 배경으로 까는 대신 이것을 쓴다.
- 도형은 `rect`·`rrect`·`ellipse`(정사각 박스면 원)·`line`. 테두리만 그리려면 `fill` 없이 `style.stroke {color, width}`.
- 요소는 **배열 순서대로** 겹쳐 그려진다(뒤 항목이 위). 별도 `layer` 필드는 없다.

## 글자 크기·안전 영역
- 1080x1920 기준 제목·문구 **110~150**, 칩·부제 100~120(작은 글자는 쇼츠에서 안 읽힌다). 한 줄은 8~12자 안.
- **글자 꼴은 두세 가지로 줄인다**: ① 흰 글자+검정 테두리 8+그림자(본문) ② 강조색(`$accent`) 글자+같은 테두리(태그·CTA) ③ 어두운 글자+밝은 칩. 장면마다 테두리 색·굵기를 바꾸지 않는다.
- **글자 판(panel)은 글자에 맞춘다**: 판 높이 = 글자 크기×1.8 안팎, 폭은 박스 안쪽. 판이 글자보다 훨씬 크면 빈 판으로 보인다.
- 글자 박스는 화면 안(x 60~1020)에 둔다. 위 140px·아래 ~200px은 플랫폼 UI에 가려지니 핵심 글자를 두지 않는다(CTA는 y 1100~1500).
- 글자에는 `stroke`(검정 5~8)와 `shadow`를 준다. 한글은 서체 글리프가 있어야 한다(theme.font).
- 글자 박스 `w`는 실제 글자 폭 이상으로 — 넘치면 검증이 알려 준다.

## 하지 않는 것
- 문서에 코드·식을 넣지 않는다. 어휘 밖 이름은 검증이 거절한다 — describe_schema의 vocabulary를 본다.
- 시험 영상은 로컬 확인용이다. 유튜브·사이트에 올리지 않는다.
