# 영상 문서 작성 안내 (게임 소개 영상)

실제 게임 소개 영상 수준이 목표다 — 소재가 화면을 채우고, 컷이 박자에 맞고, 글자가 가림막 위에서 읽히고, 전환·효과가 쓰인다. 가장 빠른 길은 `example`(본보기 문서)을 복사해 `exampleFill`대로 값만 바꾸는 것이다.

## 순서
1. find_trailer{title} → videoId (못 찾으면 makerNames에 제작·유통사 영문 이름을 준다)
2. fetch_clip{videoId, start, duration} → videoUrl (소재 주소)
3. extract_beats{source: videoUrl} → 박자 시각. 못 뽑으면 문서 beats.times에 직접 적는다
4. example을 채워 declarative_validate → create_document{format: "shorts-vertical"}
5. render_still로 장면마다 한 장씩 눈으로 보고 add_version으로 고친다 → render_submit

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
- `effects`: `shake`(frames 5~6, amplitude 10~14)와 `flash`는 하이라이트 순간 한두 번만.

## 글자 크기·안전 영역
- 1080x1920 기준 제목 100~140, 본문 문구 76~100, 칩·부제 70~80. 한 줄은 8~12자 안.
- 글자 박스는 화면 안(x 60~1020)에 둔다. 위 140px·아래 ~200px은 플랫폼 UI에 가려지니 핵심 글자를 두지 않는다(CTA는 y 1100~1500).
- 글자에는 `stroke`(검정 5~8)와 `shadow`를 준다. 한글은 서체 글리프가 있어야 한다(theme.font).
- 글자 박스 `w`는 실제 글자 폭 이상으로 — 넘치면 검증이 알려 준다.

## 하지 않는 것
- 문서에 코드·식을 넣지 않는다. 어휘 밖 이름은 검증이 거절한다 — describe_schema의 vocabulary를 본다.
- 시험 영상은 로컬 확인용이다. 유튜브·사이트에 올리지 않는다.
