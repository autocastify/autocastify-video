//! 영상 설정 — 화질 단계·규격 묶음·설정 요약. 값 이름은 CLI·HTTP·MCP가 똑같이 쓴다.
use crate::doc::VideoDoc;
use serde_json::{json, Value};

/// 렌더 화질(libx264). 기본값은 첫 판부터 써 온 값(veryfast·crf 16)이다.
#[derive(Debug, Clone, PartialEq)]
pub struct Quality {
    /// 이름 붙인 단계(`preview`·`standard`·`high`) — 직접 값이면 `custom`.
    pub name: String,
    pub x264_preset: String,
    pub crf: u32,
}

const X264_PRESETS: [&str; 9] = ["ultrafast", "superfast", "veryfast", "faster", "fast", "medium", "slow", "slower", "veryslow"];

/// (이름, libx264 preset, crf, 설명)
pub const QUALITY_STEPS: [(&str, &str, u32, &str); 3] = [
    ("preview", "ultrafast", 28, "미리보기 — 빠르고 파일이 작다. 화질 확인용이 아니다"),
    ("standard", "veryfast", 16, "보통(기본) — 첫 판부터 써 온 값"),
    ("high", "slow", 12, "높음 — 느리고 파일이 크다. 최종본용"),
];

pub const DEFAULT_QUALITY: &str = "standard";

impl Default for Quality {
    fn default() -> Self {
        Quality::named(DEFAULT_QUALITY).unwrap()
    }
}

impl Quality {
    pub fn named(name: &str) -> Option<Quality> {
        QUALITY_STEPS.iter().find(|s| s.0 == name).map(|s| Quality { name: s.0.into(), x264_preset: s.1.into(), crf: s.2 })
    }

    /// 이름과 직접 값을 합친다 — 이름이 바탕이고 `x264Preset`·`crf`가 있으면 그 값이 덮는다. 모르는 값은 오류 문장을 돌려준다.
    pub fn build(name: Option<&str>, x264_preset: Option<&str>, crf: Option<u32>) -> Result<Quality, String> {
        let mut q = match name {
            Some(n) => Quality::named(n).ok_or_else(|| format!("모르는 화질 단계: {n} (가능: {})", QUALITY_STEPS.map(|s| s.0).join("|")))?,
            None => Quality::default(),
        };
        if let Some(p) = x264_preset {
            if !X264_PRESETS.contains(&p) {
                return Err(format!("모르는 x264Preset: {p} (가능: {})", X264_PRESETS.join("|")));
            }
            q.x264_preset = p.into();
            q.name = "custom".into();
        }
        if let Some(c) = crf {
            if c > 51 {
                return Err(format!("crf는 0~51: {c}"));
            }
            q.crf = c;
            q.name = "custom".into();
        }
        Ok(q)
    }

    /// 요청 JSON의 `quality`(이름 문자열 또는 `{name,x264Preset,crf}` 객체)를 읽는다.
    pub fn from_json(v: Option<&Value>) -> Result<Quality, String> {
        match v {
            None | Some(Value::Null) => Ok(Quality::default()),
            Some(Value::String(s)) => Quality::build(Some(s), None, None),
            Some(Value::Object(o)) => {
                let name = o.get("name").and_then(|x| x.as_str());
                let pr = o.get("x264Preset").and_then(|x| x.as_str());
                let crf = o.get("crf").and_then(|x| x.as_u64()).map(|x| x as u32);
                Quality::build(name, pr, crf)
            }
            _ => Err("quality는 이름 문자열이거나 {name, x264Preset, crf} 객체여야 한다".into()),
        }
    }

    /// 저장해 둔 `to_json` 값을 적힌 그대로 읽는다 — 요청 해석(`from_json`)과 달리 직접 값이 있어도 이름을 바꾸지 않는다. 세 칸이 다 없으면 None.
    pub fn from_stored(v: &Value) -> Option<Quality> {
        Some(Quality {
            name: v["name"].as_str()?.into(),
            x264_preset: v["x264Preset"].as_str()?.into(),
            crf: v["crf"].as_u64()?.try_into().ok()?,
        })
    }

    /// GPU(h264_nvenc)의 단계 — x264 preset이 느릴수록 높은 단계.
    pub fn nvenc_preset(&self) -> &'static str {
        match self.x264_preset.as_str() {
            "ultrafast" | "superfast" => "p1",
            "veryfast" | "faster" | "fast" => "p4",
            "medium" => "p5",
            "slow" => "p6",
            _ => "p7",
        }
    }

    /// GPU의 `cq` — `crf` 값을 그대로 쓴다(0은 NVENC에서 「자동」이라 1). SSIM으로 맞춰 본 값이 아니다(docs/design.md §18).
    pub fn nvenc_cq(&self) -> u32 {
        self.crf.max(1)
    }

    pub fn to_json(&self) -> Value {
        json!({"name": self.name, "x264Preset": self.x264_preset, "crf": self.crf})
    }
}

/// (이름, 가로, 세로, fps, 설명)
pub const FORMATS: [(&str, u32, u32, u32, &str); 3] = [
    ("shorts-vertical", 1080, 1920, 30, "세로 쇼츠 1080x1920 30fps"),
    ("landscape", 1920, 1080, 30, "가로 1920x1080 30fps"),
    ("square", 1080, 1080, 30, "정사각 1080x1080 30fps"),
];

/// 규격 이름 → (가로, 세로, fps).
pub fn format_named(name: &str) -> Option<(u32, u32, u32)> {
    FORMATS.iter().find(|f| f.0 == name).map(|f| (f.1, f.2, f.3))
}

/// 해상도·fps가 이름 붙은 규격과 같으면 그 이름.
pub fn format_of(doc: &VideoDoc) -> Option<&'static str> {
    FORMATS.iter().find(|f| f.1 == doc.width && f.2 == doc.height && f.3 == doc.fps).map(|f| f.0)
}

/// 문서 JSON에 규격 이름을 채운다 — 문서에 없는 width·height·fps만 채우고 있는 값은 건드리지 않는다.
pub fn apply_format(doc: &mut Value, name: &str) -> Result<(), String> {
    let (w, h, f) = format_named(name).ok_or_else(|| format!("모르는 규격: {name} (가능: {})", FORMATS.map(|f| f.0).join("|")))?;
    let o = doc.as_object_mut().ok_or("문서는 JSON 객체여야 한다")?;
    o.entry("width").or_insert(json!(w));
    o.entry("height").or_insert(json!(h));
    o.entry("fps").or_insert(json!(f));
    Ok(())
}

/// 이름 붙인 화질 단계·규격 목록.
pub fn catalog() -> Value {
    json!({
        "qualities": QUALITY_STEPS.map(|s| json!({"name": s.0, "x264Preset": s.1, "crf": s.2, "description": s.3, "default": s.0 == DEFAULT_QUALITY})),
        "formats": FORMATS.map(|f| json!({"name": f.0, "width": f.1, "height": f.2, "fps": f.3, "description": f.4})),
        "x264Presets": X264_PRESETS,
    })
}

/// 지금 문서의 설정 전부 — 규격·길이·소리·알림 정보·화질 기본값.
pub fn summary(doc: &VideoDoc) -> Value {
    let frames = doc.total_frames();
    json!({
        "width": doc.width, "height": doc.height, "fps": doc.fps,
        "format": format_of(doc),
        "frames": frames,
        "seconds": frames as f64 / doc.fps as f64,
        "scenes": doc.scenes.len(),
        "audioTracks": doc.audio.len(),
        "meta": doc.meta.clone().unwrap_or_default(),
        "quality": Quality::default().to_json(),
    })
}
