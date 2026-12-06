//! VideoDoc v1 — 장면 문서 타입과 의미 검증. 구조 계약은 `schema/videodoc.v1.schema.json`.
use serde::Deserialize;
use std::collections::HashMap;

#[derive(Deserialize, Debug, Clone)]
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
    pub scenes: Vec<Scene>,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct Theme {
    #[serde(default)]
    pub color: HashMap<String, String>,
    #[serde(default)]
    pub font: HashMap<String, String>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub kind: String,
    pub path: String,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Scene {
    pub id: String,
    pub seconds: f64,
    pub transition: Option<Transition>,
    pub background: Option<Background>,
    #[serde(default)]
    pub effects: Vec<Effect>,
    #[serde(default)]
    pub elements: Vec<Element>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Transition {
    pub kind: String,
    pub seconds: Option<f64>,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct Background {
    pub color: Option<String>,
    pub clip: Option<Clip>,
    pub grade: Option<Grade>,
}

#[derive(Deserialize, Debug, Clone)]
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
}

#[derive(Deserialize, Debug, Clone)]
pub struct Focus {
    pub x: f32,
    pub y: f32,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Zoom {
    pub from: f32,
    pub to: f32,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Grade {
    pub contrast: Option<f32>,
    pub saturation: Option<f32>,
    pub vignette: Option<f32>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Effect {
    pub kind: String,
    #[serde(rename = "atSeconds")]
    pub at_seconds: f64,
    pub frames: Option<u32>,
    pub amplitude: Option<f32>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Element {
    pub id: String,
    pub kind: String,
    pub value: Option<String>,
    pub source: Option<String>,
    #[serde(rename = "box")]
    pub bx: BoxPx,
    pub style: Option<Style>,
    pub motion: Option<Motion>,
    pub visible: Option<Visible>,
}

#[derive(Deserialize, Debug, Clone)]
pub struct BoxPx {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Deserialize, Debug, Clone, Default)]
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

#[derive(Deserialize, Debug, Clone)]
pub struct Stroke {
    pub color: String,
    pub width: f32,
}

#[derive(Deserialize, Debug, Clone)]
pub struct Shadow {
    pub dx: Option<f32>,
    pub dy: Option<f32>,
    pub blur: Option<f32>,
    pub color: String,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Motion {
    pub preset: String,
    pub delay: Option<f64>,
    pub duration: Option<f64>,
    pub stagger: Option<String>,
}

#[derive(Deserialize, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct Visible {
    #[serde(rename = "fromSeconds")]
    pub from_seconds: Option<f64>,
    pub seconds: Option<f64>,
}

impl VideoDoc {
    pub fn parse(json: &str) -> anyhow::Result<VideoDoc> {
        Ok(serde_json::from_str(json)?)
    }

    /// 장면 프레임 수(반올림 규칙: 장면마다 round(seconds*fps), 최소 1).
    pub fn scene_frames(&self, s: &Scene) -> u32 {
        ((s.seconds * self.fps as f64).round() as u32).max(1)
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
