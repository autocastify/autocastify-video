//! VideoDoc v1 — 장면 문서 타입과 의미 검증. 구조 계약은 `schema/videodoc.v1.schema.json`.
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct VideoDoc {
    pub version: u32,
    pub fps: u32,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub theme: Theme,
    #[serde(default)]
    pub sources: HashMap<String, Source>,
    #[serde(default)]
    pub audio: Vec<AudioTrack>,
    pub beats: Option<BeatsSpec>,
    /// 알림 정보(제목·설명·태그) — 렌더에는 쓰이지 않고 판과 함께 저장된다.
    pub meta: Option<DocMeta>,
    pub scenes: Vec<Scene>,
}

/// 영상 알림 정보. 나중에 발행 단계가 읽는다.
#[derive(Deserialize, Serialize, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct DocMeta {
    pub title: Option<String>,
    pub description: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
}

/// 소리 트랙 — 소재(video의 원음 또는 audio 파일)의 한 구간을 타임라인 `at`초에 놓는다.
#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct AudioTrack {
    pub source: String,
    #[serde(rename = "in")]
    pub in_: Option<f64>,
    pub out: Option<f64>,
    pub at: Option<f64>,
    pub volume: Option<f64>,
    #[serde(rename = "fadeIn")]
    pub fade_in: Option<f64>,
    #[serde(rename = "fadeOut")]
    pub fade_out: Option<f64>,
}

/// 박자 — `track`번 소리 트랙에서 뽑은 박자 시각(타임라인 기준)에 컷·글자·효과를 맞춘다.
/// `times`(타임라인 초)는 자동으로 못 뽑을 때(대사·효과음 구간)를 위해 직접 적는 길이다.
#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct BeatsSpec {
    pub track: Option<usize>,
    #[serde(rename = "minConfidence")]
    pub min_confidence: Option<f64>,
    /// "auto"(기본) | "grid" | "onset"
    pub mode: Option<String>,
    pub times: Option<Vec<f64>>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    #[serde(default)]
    pub color: HashMap<String, String>,
    #[serde(default)]
    pub font: HashMap<String, String>,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub kind: String,
    pub path: String,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Scene {
    pub id: String,
    pub seconds: Option<f64>,
    #[serde(rename = "untilBeat")]
    pub until_beat: Option<usize>,
    pub transition: Option<Transition>,
    pub background: Option<Background>,
    #[serde(default)]
    pub effects: Vec<Effect>,
    #[serde(default)]
    pub elements: Vec<Element>,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Transition {
    /// cut | fade | flash | dip | wipe | slide | zoom
    pub kind: String,
    pub seconds: Option<f64>,
    /// flash·dip가 지나가는 색(기본: flash 흰색, dip 검정).
    pub color: Option<String>,
    /// flash 세기 0~1(기본 1).
    pub intensity: Option<f32>,
    /// wipe·slide의 방향(left|right|up|down, 기본 left) — 새 장면이 들어오는 움직임의 방향.
    pub direction: Option<String>,
    /// wipe의 가장자리 부드러움 0~1(이동 축 길이에 대한 비율, 기본 0 = 직선).
    pub softness: Option<f32>,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct Background {
    pub color: Option<String>,
    pub clip: Option<Clip>,
    pub grade: Option<Grade>,
    /// 정지 화면에 깔리는 은은한 배경 움직임(소재 클립 없는 장면용).
    pub ambient: Option<Ambient>,
}

/// 은은한 배경 움직임 — 두 색 그라데이션의 각도가 천천히 흔들리고 빛무리가 느리게 떠다닌다.
/// 시각은 영상 전체 타임라인 기준이라 장면이 이어져도 움직임이 끊기지 않는다.
#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Ambient {
    /// drift(하나뿐)
    pub kind: String,
    pub from: String,
    pub to: String,
    /// 기준 각도(도, 0=왼→오른쪽, 90=위→아래, 기본 90).
    pub angle: Option<f32>,
    /// 각도가 기준에서 흔들리는 폭(도, 기본 20).
    pub swing: Option<f32>,
    /// 한 번 흔들리는 데 걸리는 초(기본 10).
    pub period: Option<f64>,
    /// 빛무리 색(없으면 빛무리 없음)과 세기 0~1(기본 0.18).
    pub glow: Option<String>,
    #[serde(rename = "glowOpacity")]
    pub glow_opacity: Option<f32>,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Clip {
    pub source: String,
    #[serde(rename = "in")]
    pub in_: f64,
    pub out: Option<f64>,
    pub speed: Option<f64>,
    pub fit: Option<String>,
    pub focus: Option<Focus>,
    pub zoom: Option<Zoom>,
    /// true면 `in`을 장면이 시작하는 타임라인 시각에 더한다 — 컷이 박자로 밀려도 소재 원음과 어긋나지 않는다.
    pub sync: Option<bool>,
    /// 장면 시각별 재생 속도 — `from`(장면 안 초)부터 `speed`로 흐른다. `speed: 0`은 그 시각의 소재 프레임을 멈춰 잡는 정지 프레임.
    /// 첫 `from` 앞은 `speed`(기본 1)다. 소재 소리(audio 트랙)는 속도의 영향을 받지 않는다.
    #[serde(default)]
    pub speeds: Vec<SpeedStep>,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct SpeedStep {
    pub from: f64,
    pub speed: f64,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct Focus {
    pub x: f32,
    pub y: f32,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct Zoom {
    pub from: f32,
    pub to: f32,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Grade {
    pub contrast: Option<f32>,
    pub saturation: Option<f32>,
    pub vignette: Option<f32>,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Effect {
    pub kind: String,
    #[serde(rename = "atSeconds")]
    pub at_seconds: Option<f64>,
    #[serde(rename = "atBeat")]
    pub at_beat: Option<usize>,
    pub frames: Option<u32>,
    pub amplitude: Option<f32>,
    /// flash 색(기본 흰색)과 세기 0~1(기본 0.9).
    pub color: Option<String>,
    pub intensity: Option<f32>,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Element {
    pub id: String,
    pub kind: String,
    pub value: Option<String>,
    pub source: Option<String>,
    /// kind: shape일 때의 모양.
    pub shape: Option<Shape>,
    /// kind: image일 때 박스 안에 맞추는 방식(contain 기본 | cover).
    pub fit: Option<String>,
    #[serde(rename = "box")]
    pub bx: BoxPx,
    /// kind: text — 값 안의 첫 숫자가 시작값에서 끝값(= `value`의 숫자)까지 올라간다.
    pub count: Option<Count>,
    /// kind: text — 값 안의 일부 글자만 다른 색·굵기로.
    #[serde(default)]
    pub spans: Vec<Span>,
    /// kind: chart — 값 배열을 선·막대로 그린다.
    pub chart: Option<Chart>,
    pub style: Option<Style>,
    pub motion: Option<Motion>,
    pub visible: Option<Visible>,
}

/// 숫자 올라가는 효과. 끝값·소수 자릿수·천 단위 쉼표·앞뒤 기호는 `value`가 정한다.
#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Count {
    /// 시작값(기본 0).
    pub from: Option<f64>,
    /// 올라가는 데 걸리는 초(기본 1).
    pub seconds: Option<f64>,
    /// 보이기 시작한 뒤 기다리는 초(기본 0).
    pub delay: Option<f64>,
}

/// 일부 글자 강조 — `text`와 같은 글자 구간이 값 안에 나타나는 모든 자리를 칠한다.
#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Span {
    pub text: String,
    pub color: Option<String>,
    pub weight: Option<u32>,
}

/// 그래프 — 박스 안에 `values`를 그린다. 그려지는 움직임은 `seconds`·`delay`.
#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Chart {
    /// line | bar
    #[serde(rename = "type")]
    pub kind: String,
    pub values: Vec<f64>,
    /// 값 범위(기본: 값의 최소·최대, bar는 0을 포함).
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// 선·막대 색(기본 흰색). bar는 `colors`로 막대마다 따로 줄 수 있다.
    pub color: Option<String>,
    #[serde(default)]
    pub colors: Vec<String>,
    /// line의 선 굵기(px, 기본 6).
    pub width: Option<f32>,
    /// line 아래 채움 색(위에서 아래로 투명해진다).
    pub fill: Option<String>,
    /// line 끝점 표시(기본 true).
    pub dot: Option<bool>,
    /// bar 막대 사이 간격 비율 0~0.9(기본 0.3), 모서리 반지름(px).
    pub gap: Option<f32>,
    pub radius: Option<f32>,
    /// 그려지는 데 걸리는 초(기본 0.8, 0이면 처음부터 다 그려져 있다)와 기다리는 초.
    pub seconds: Option<f64>,
    pub delay: Option<f64>,
}

/// 도형 — 박스를 채우는 사각·둥근 사각·타원(정사각 박스면 원), 또는 박스 대각선의 선. 테두리는 `style.stroke`, 투명도는 `style.opacity`.
#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Shape {
    /// rect | rrect | ellipse | line
    #[serde(rename = "type")]
    pub kind: String,
    /// rrect의 모서리 반지름(px).
    pub radius: Option<f32>,
    /// 단색 채움.
    pub fill: Option<String>,
    /// 그라데이션 채움(`fill`보다 우선).
    pub gradient: Option<Gradient>,
}

/// 두 색 사이 선형 그라데이션. `angle`은 도(0=왼→오른쪽, 90=위→아래).
#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Gradient {
    pub from: String,
    pub to: String,
    pub angle: Option<f32>,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct BoxPx {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Deserialize, Serialize, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct Style {
    pub font: Option<String>,
    pub size: Option<f32>,
    pub weight: Option<u32>,
    pub color: Option<String>,
    pub align: Option<String>,
    #[serde(rename = "lineHeight")]
    pub line_height: Option<f32>,
    pub opacity: Option<f32>,
    pub stroke: Option<Stroke>,
    pub shadow: Option<Shadow>,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct Stroke {
    pub color: String,
    pub width: f32,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
pub struct Shadow {
    pub dx: Option<f32>,
    pub dy: Option<f32>,
    pub blur: Option<f32>,
    pub color: String,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Motion {
    pub preset: String,
    pub delay: Option<f64>,
    #[serde(rename = "onBeat")]
    pub on_beat: Option<usize>,
    pub duration: Option<f64>,
    pub stagger: Option<String>,
    /// wipe-in의 가장자리 부드러움 0~1(열리는 길이에 대한 비율, 기본 0 = 직선).
    pub softness: Option<f32>,
}

#[derive(Deserialize, Serialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Visible {
    #[serde(rename = "fromSeconds")]
    pub from_seconds: Option<f64>,
    #[serde(rename = "fromBeat")]
    pub from_beat: Option<usize>,
    pub seconds: Option<f64>,
}

impl VideoDoc {
    pub fn parse(json: &str) -> anyhow::Result<VideoDoc> {
        Ok(serde_json::from_str(json)?)
    }

    /// 장면 프레임 수(반올림 규칙: 장면마다 round(seconds*fps), 최소 1).
    pub fn scene_frames(&self, s: &Scene) -> u32 {
        ((s.seconds.unwrap_or(0.0) * self.fps as f64).round() as u32).max(1)
    }

    pub fn total_frames(&self) -> u32 {
        self.scenes.iter().map(|s| self.scene_frames(s)).sum()
    }

    /// `$name` 색 참조를 테마로 푼다.
    pub fn resolve_color(&self, c: &str) -> Option<String> {
        match c.strip_prefix('$') {
            Some(k) => self.theme.color.get(k).cloned(),
            None => Some(c.to_string()),
        }
    }
}

/// 색 문자열(#rrggbb[aa]) → (r,g,b,a)
pub fn parse_hex(c: &str) -> Option<(u8, u8, u8, u8)> {
    let h = c.strip_prefix('#')?;
    let b = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok();
    match h.len() {
        6 => Some((b(0)?, b(2)?, b(4)?, 255)),
        8 => Some((b(0)?, b(2)?, b(4)?, b(6)?)),
        _ => None,
    }
}
