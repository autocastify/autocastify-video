//! 편집기 채팅이 모델에 싣는 프레임 그림 — 어느 시각을 싣는지(순수 계획), 번호 표시 상자를 그린 축소 PNG.
//! 엔진이 그린 프레임(PNG 파일)을 긴 변 1280 이하로 줄이고 고른 곳에 빨간 상자와 번호를 얹는다. CPU만 쓴다(tiny-skia·ab_glyph).
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use tiny_skia::{FilterQuality, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Stroke, Transform};

/// 고른 곳이 있을 때 싣는 프레임의 상한(서로 다른 시각 수).
pub const MAX_SELECTION_FRAMES: usize = 4;
/// 고르지 않고 말만 보냈을 때 싣는 대표 프레임 지점(길이 비율).
pub const OVERVIEW_RATIOS: [f64; 3] = [0.15, 0.5, 0.85];
/// 모델에 싣는 그림의 긴 변(픽셀) — 글자가 읽히는지 보려면 이 정도 해상도가 필요하다.
pub const LONG_EDGE: u32 = 1280;

const CIRCLED: [&str; 10] = ["①", "②", "③", "④", "⑤", "⑥", "⑦", "⑧", "⑨", "⑩"];

/// 번호를 동그라미 숫자로(범위 밖은 `(n)`).
pub fn circled(n: u32) -> String {
    CIRCLED.get((n as usize).wrapping_sub(1)).map_or_else(|| format!("({n})"), |s| s.to_string())
}

/// 사람이 고른 곳 하나 — 화면이 채워 보낸다.
#[derive(Clone, Debug, Default)]
pub struct Selection {
    pub n: u32,
    pub kind: String,
    pub target: Option<String>,
    pub element_kind: Option<String>,
    pub start: Option<f64>,
    pub end: Option<f64>,
    pub at: Option<f64>,
    pub bbox: Option<(f64, f64, f64, f64)>,
    pub value: Option<Value>,
}

impl Selection {
    pub fn from_json(v: &Value) -> Option<Selection> {
        let n = v.get("n")?.as_u64()?;
        if !(1..=10).contains(&n) {
            return None;
        }
        let kind = v.get("kind")?.as_str()?.to_string();
        if !matches!(kind.as_str(), "element" | "region" | "range") {
            return None;
        }
        let f = |k: &str| v.get(k).and_then(|x| x.as_f64()).filter(|x| *x >= 0.0);
        let bbox = v.get("box").and_then(|b| Some((b.get("x")?.as_f64()?, b.get("y")?.as_f64()?, b.get("w")?.as_f64()?, b.get("h")?.as_f64()?)));
        Some(Selection {
            n: n as u32,
            kind,
            target: v.get("ref").and_then(|x| x.as_str()).map(|s| s.chars().take(200).collect()),
            element_kind: v.get("elementKind").and_then(|x| x.as_str()).map(|s| s.chars().take(40).collect()),
            start: f("start"),
            end: f("end"),
            at: f("at"),
            bbox,
            value: v.get("value").cloned(),
        })
    }
}

/// 모델에 싣기로 한 프레임 하나 — `ns`는 이 프레임에 표시할 번호들이다(대표 프레임이면 비었다).
#[derive(Clone, Debug, PartialEq)]
pub struct Planned {
    pub at: f64,
    pub ns: Vec<u32>,
}

fn r1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

fn selection_time(s: &Selection, playhead: Option<f64>) -> f64 {
    if let (Some(a), Some(b)) = (s.start, s.end) {
        return (a + b) / 2.0;
    }
    s.at.or(s.start).or(s.end).or(playhead).unwrap_or(0.0)
}

/// 어느 시각 프레임을 싣는지 정한다. 고른 곳이 있으면 같은 시각(0.1초)끼리 묶어 시각마다 한 장(번호 표시), 4장 상한.
/// 고르지 않았으면 재생 머리가 0보다 클 때 그 시각 한 장과, 길이를 알 때 대표 프레임 3장.
pub fn plan_frames(sels: &[Selection], playhead: Option<f64>, duration: Option<f64>) -> Vec<Planned> {
    if !sels.is_empty() {
        let mut groups: Vec<Planned> = vec![];
        for s in sels {
            let at = r1(selection_time(s, playhead)).max(0.0);
            match groups.iter_mut().find(|g| (g.at - at).abs() < 1e-9) {
                Some(g) => g.ns.push(s.n),
                None => groups.push(Planned { at, ns: vec![s.n] }),
            }
        }
        groups.truncate(MAX_SELECTION_FRAMES);
        return groups;
    }
    let mut out = vec![];
    if let Some(p) = playhead.filter(|p| *p > 0.0) {
        out.push(Planned { at: r1(p), ns: vec![] });
    }
    if let Some(d) = duration.filter(|d| *d > 0.0) {
        out.extend(OVERVIEW_RATIOS.iter().map(|r| Planned { at: r1(d * r), ns: vec![] }));
    }
    out
}

/// 모델이 읽는 말에 덧붙는 「첨부 그림」 줄.
pub fn frame_note_lines(sels: &[Selection], playhead: Option<f64>, duration: Option<f64>) -> Vec<String> {
    let frames = plan_frames(sels, playhead, duration);
    if frames.is_empty() {
        return vec![];
    }
    let mut lines = vec!["[첨부 그림] 빨간 상자와 번호가 고른 곳이다. 상자 좌표·값이 정본이고 그림은 겹침·가독성·배경 내용을 보는 용도다.".to_string()];
    if !sels.is_empty() {
        for f in &frames {
            lines.push(format!("- 프레임 {:.2}초 · 표시 {}", f.at, f.ns.iter().map(|n| circled(*n)).collect::<String>()));
        }
        return lines;
    }
    if let Some(p) = playhead.filter(|p| *p > 0.0) {
        lines.push(format!("- 프레임 {:.2}초(지금 시각)", r1(p)));
    }
    if duration.is_some_and(|d| d > 0.0) {
        let pts = OVERVIEW_RATIOS.iter().map(|r| format!("{}%", (r * 100.0).round())).collect::<Vec<_>>().join("·");
        lines.push(format!("- 대표 프레임 {}장({pts} 지점)", OVERVIEW_RATIOS.len()));
    }
    lines
}

fn scaled_size(w: u32, h: u32) -> (u32, u32, f32) {
    let scale = (LONG_EDGE as f32 / w.max(h) as f32).min(1.0);
    (((w as f32 * scale).round() as u32).max(1), ((h as f32 * scale).round() as u32).max(1), scale)
}

fn scale_pixmap(src: &Pixmap, w: u32, h: u32, scale: f32) -> Result<Pixmap> {
    if scale >= 1.0 {
        return Ok(src.clone());
    }
    let mut dst = Pixmap::new(w, h).ok_or_else(|| anyhow!("그림 크기가 이상하다"))?;
    let paint = PixmapPaint { quality: FilterQuality::Bilinear, ..Default::default() };
    dst.draw_pixmap(0, 0, src.as_ref(), &paint, Transform::from_scale(scale, scale), None);
    Ok(dst)
}

/// PNG 바이트를 긴 변 {@link LONG_EDGE} 이하로 줄인 PNG로(작으면 그대로) — 접촉 시트 같은 도구 결과 그림용.
pub fn shrink_png(bytes: &[u8]) -> Result<Vec<u8>> {
    let src = Pixmap::decode_png(bytes).map_err(|e| anyhow!("PNG 해석 실패: {e}"))?;
    let (w, h, scale) = scaled_size(src.width(), src.height());
    if scale >= 1.0 {
        return Ok(bytes.to_vec());
    }
    scale_pixmap(&src, w, h, scale)?.encode_png().map_err(|e| anyhow!("PNG 쓰기 실패: {e}"))
}

fn fill_circle(pm: &mut Pixmap, cx: f32, cy: f32, r: f32, rgb: (u8, u8, u8)) {
    let mut paint = Paint::default();
    paint.set_color_rgba8(rgb.0, rgb.1, rgb.2, 255);
    paint.anti_alias = true;
    if let Some(path) = PathBuilder::from_circle(cx, cy, r) {
        pm.fill_path(&path, &paint, tiny_skia::FillRule::Winding, Transform::identity(), None);
    }
}

/// 번호 글자(흰색)를 원 가운데에 얹는다 — 글꼴을 못 읽었으면 원만 남는다.
fn draw_digits(pm: &mut Pixmap, font: Option<&ab_glyph::FontArc>, text: &str, cx: f32, cy: f32, size: f32) {
    use ab_glyph::{point, Font, ScaleFont};
    let Some(font) = font else { return };
    let scaled = font.as_scaled(ab_glyph::PxScale::from(size));
    let width: f32 = text.chars().map(|c| scaled.h_advance(font.glyph_id(c))).sum();
    let mut x = cx - width / 2.0;
    let baseline = cy + (scaled.ascent() + scaled.descent()) / 2.0;
    let (pw, ph) = (pm.width() as i32, pm.height() as i32);
    for c in text.chars() {
        let id = font.glyph_id(c);
        let glyph = id.with_scale_and_position(ab_glyph::PxScale::from(size), point(x, baseline));
        x += scaled.h_advance(id);
        if let Some(outlined) = font.outline_glyph(glyph) {
            let b = outlined.px_bounds();
            outlined.draw(|gx, gy, cov| {
                let (px, py) = (b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32);
                if px < 0 || py < 0 || px >= pw || py >= ph {
                    return;
                }
                let idx = (py * pw + px) as usize;
                let dst = pm.pixels_mut()[idx];
                let mix = |d: u8| (d as f32 * (1.0 - cov) + 255.0 * cov).round() as u8;
                if let Some(c) = tiny_skia::PremultipliedColorU8::from_rgba(mix(dst.red()), mix(dst.green()), mix(dst.blue()), 255) {
                    pm.pixels_mut()[idx] = c;
                }
            });
        }
    }
}

/// 엔진이 그린 프레임 PNG를 모델에 싣는 크기로 줄이고 고른 곳(`marked`)에 번호 상자를 얹는다.
/// 상자 자리는 고른 곳의 box, 없으면 그 시각 그려진 요소(`elements`, 엔진 `render_still`의 `elements[]`) 중 ref가 같은 것.
/// 돌려주는 값은 (PNG 바이트, 그림 앞 설명 글).
pub fn frame_image(png: &[u8], planned: &Planned, marked: &[Selection], elements: &Value, font: Option<&ab_glyph::FontArc>) -> Result<(Vec<u8>, String)> {
    let src = Pixmap::decode_png(png).map_err(|e| anyhow!("프레임 PNG 해석 실패: {e}"))?;
    let (w, h, scale) = scaled_size(src.width(), src.height());
    let mut pm = scale_pixmap(&src, w, h, scale)?;
    for s in marked.iter().filter(|s| planned.ns.contains(&s.n)) {
        let drawn = s.target.as_deref().and_then(|t| {
            elements.as_array()?.iter().find(|e| e["id"].as_str() == Some(t) && e["drawn"].as_bool() != Some(false)).and_then(|e| Some((e["x"].as_f64()?, e["y"].as_f64()?, e["w"].as_f64()?, e["h"].as_f64()?)))
        });
        let Some((bx, by, bw, bh)) = s.bbox.or(drawn) else { continue };
        let sc = scale as f64;
        let (x, y) = ((bx * sc) as f32, (by * sc) as f32);
        let (rw, rh) = (((bw * sc) as f32).max(6.0), ((bh * sc) as f32).max(6.0));
        let mut paint = Paint::default();
        paint.set_color_rgba8(255, 45, 85, 255);
        if let Some(rect) = Rect::from_xywh(x, y, rw, rh) {
            pm.stroke_path(&PathBuilder::from_rect(rect), &paint, &Stroke { width: 4.0, ..Default::default() }, Transform::identity(), None);
        }
        let r = 16.0f32;
        let cx = (x + r).clamp(r, w as f32 - r);
        let cy = (y + r).clamp(r, h as f32 - r);
        fill_circle(&mut pm, cx, cy, r, (255, 45, 85));
        draw_digits(&mut pm, font, &s.n.to_string(), cx, cy, 20.0);
    }
    let label = format!("프레임 {:.2}초{}", planned.at, if planned.ns.is_empty() { String::new() } else { format!(" · 표시 {}", planned.ns.iter().map(|n| circled(*n)).collect::<String>()) });
    Ok((pm.encode_png().map_err(|e| anyhow!("PNG 쓰기 실패: {e}"))?, label))
}

/// 도구 호출 하나에 싣는 그림 JSON(`{mediaType, data, label}`).
pub fn image_json(png: &[u8], label: &str) -> Value {
    json!({"mediaType": "image/png", "data": crate::mcp::base64(png), "label": label})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sel(n: u32, at: Option<f64>) -> Selection {
        Selection { n, kind: "element".into(), at, ..Default::default() }
    }

    #[test]
    fn 같은_시각_고른_곳은_한_장으로_묶고_상한은_넷이다() {
        let sels = vec![sel(1, Some(1.04)), sel(2, Some(1.0)), sel(3, Some(2.0)), sel(4, Some(3.0)), sel(5, Some(4.0)), sel(6, Some(5.0))];
        let p = plan_frames(&sels, None, None);
        assert_eq!(p.len(), 4);
        assert_eq!(p[0], Planned { at: 1.0, ns: vec![1, 2] });
    }

    #[test]
    fn 고르지_않으면_재생_머리와_대표_프레임() {
        let p = plan_frames(&[], Some(2.04), Some(10.0));
        assert_eq!(p.iter().map(|f| f.at).collect::<Vec<_>>(), vec![2.0, 1.5, 5.0, 8.5]);
        assert!(plan_frames(&[], None, None).is_empty());
        assert!(frame_note_lines(&[], Some(0.0), None).is_empty());
    }

    #[test]
    fn 구간은_가운데_시각() {
        let mut s = sel(1, None);
        s.start = Some(1.0);
        s.end = Some(3.0);
        assert_eq!(plan_frames(&[s], None, None)[0].at, 2.0);
    }

    #[test]
    fn 고른_곳_json_검증() {
        assert!(Selection::from_json(&json!({"n": 11, "kind": "element"})).is_none());
        assert!(Selection::from_json(&json!({"n": 1, "kind": "zzz"})).is_none());
        let s = Selection::from_json(&json!({"n": 2, "kind": "region", "box": {"x": 1, "y": 2, "w": 3, "h": 4}, "at": 1.5})).unwrap();
        assert_eq!(s.bbox, Some((1.0, 2.0, 3.0, 4.0)));
    }

    #[test]
    fn 큰_그림은_줄이고_상자를_얹는다() {
        let big = Pixmap::new(1080, 1920).unwrap();
        let bytes = big.encode_png().unwrap();
        let planned = Planned { at: 1.0, ns: vec![1] };
        let mut s = sel(1, Some(1.0));
        s.bbox = Some((100.0, 100.0, 300.0, 200.0));
        let (out, label) = frame_image(&bytes, &planned, &[s], &json!([]), None).unwrap();
        let back = Pixmap::decode_png(&out).unwrap();
        assert_eq!((back.width(), back.height()), (720, 1280));
        assert_eq!(label, "프레임 1.00초 · 표시 ①");
        let small = shrink_png(&bytes).unwrap();
        assert_eq!(Pixmap::decode_png(&small).unwrap().height(), 1280);
    }
}
