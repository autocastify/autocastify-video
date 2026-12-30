//! 합성기 — 프레임 하나를 RGBA로 그린다(CPU 뒷단). 같은 문서·소재면 같은 프레임.
use crate::doc::*;
use crate::media::{self, Decoder};
use crate::rich::{char_attrs, counted, find_number, SpanRule};
use ab_glyph::{Font, FontArc, FontVec, OutlineCurve, VariableFont};
use anyhow::{Context, Result};
use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tiny_skia::{Color, FillRule, FilterQuality, GradientStop, LineJoin, LinearGradient, Mask, Paint, Path, PathBuilder, Pixmap, PixmapPaint, PixmapRef, Point, Rect, Shader, SpreadMode, Transform};
use tiny_skia::Stroke as SkStroke;

/// 렌더 진행·취소 손잡이 — 서버 작업이 진행 프레임을 읽고 취소를 건다.
#[derive(Default)]
pub struct Control {
    pub done: std::sync::atomic::AtomicU32,
    pub cancel: std::sync::atomic::AtomicBool,
}

/// 렌더가 무엇으로 돌았고 어디서 기다렸는지.
pub struct Report {
    pub device: media::Device,
    /// GPU가 도중에 죽어 CPU로 다시 돌았으면 까닭 한 줄.
    pub fallback_reason: Option<String>,
    pub timings: Timings,
}

/// 렌더 순환이 각 단계에서 기다린 시간(단계들은 파이프로 겹쳐 돈다).
#[derive(Default)]
pub struct Timings {
    pub decode: Duration,
    pub draw: Duration,
    pub encode: Duration,
}

impl Report {
    /// 결과에 `encode`·`timings`를 싣는다.
    pub fn add_to(&self, result: &mut serde_json::Value) {
        let (device, encoder) = self.device.names();
        result["encode"] = serde_json::json!({"device": device, "encoder": encoder, "fallbackReason": self.fallback_reason});
        let t = &self.timings;
        result["timings"] = serde_json::json!({"decodeSeconds": t.decode.as_secs_f64(), "drawSeconds": t.draw.as_secs_f64(), "encodeSeconds": t.encode.as_secs_f64()});
    }
}

/// 인코더가 낸 실패 — 다른 장치로 다시 돌릴 수 있는 것만 담는다(취소·입력 오류는 아니다).
enum Failure {
    Encoder(anyhow::Error),
    Other(anyhow::Error),
}

impl From<anyhow::Error> for Failure {
    fn from(e: anyhow::Error) -> Self {
        Failure::Other(e)
    }
}

pub struct Renderer {
    pub doc: VideoDoc,
    base: PathBuf,
    /// (서체 이름, 굵기) → 서체. 가변 서체는 문서가 쓰는 굵기마다 한 벌씩 만든다.
    fonts: HashMap<(String, u32), FontArc>,
    /// 소재 이름 → 이미지(image 요소가 쓰는 것만).
    images: HashMap<String, Pixmap>,
}

fn ease_out(p: f32) -> f32 {
    1.0 - (1.0 - p.clamp(0.0, 1.0)).powi(3)
}

fn ease_in_out(p: f32) -> f32 {
    let p = p.clamp(0.0, 1.0);
    if p < 0.5 {
        4.0 * p * p * p
    } else {
        1.0 - (-2.0 * p + 2.0).powi(3) / 2.0
    }
}

/// 박스 `(x,y,w,h)`의 모서리를 `r`만큼 둥글린 경로.
fn rrect_path(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<Path> {
    let r = r.clamp(0.0, w.min(h) / 2.0);
    if r <= 0.0 {
        return PathBuilder::from_rect(Rect::from_xywh(x, y, w, h)?).into();
    }
    let k = r * 0.5523;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

fn color(doc: &VideoDoc, c: &str, alpha: f32) -> Color {
    let (r, g, b, a) = doc.resolve_color(c).and_then(|x| parse_hex(&x)).unwrap_or((255, 255, 255, 255));
    Color::from_rgba8(r, g, b, ((a as f32) * alpha.clamp(0.0, 1.0)).round() as u8)
}

fn glyph_path(font: &FontArc, ch: char, size: f32) -> Option<Path> {
    let og = font.outline(font.glyph_id(ch))?;
    let k = size / font.units_per_em().unwrap_or(1000.0);
    let mut pb = PathBuilder::new();
    let mut last: Option<(f32, f32)> = None;
    let p = |x: f32, y: f32| (x * k, -y * k);
    for c in &og.curves {
        let start = match c {
            OutlineCurve::Line(a, _) | OutlineCurve::Quad(a, _, _) | OutlineCurve::Cubic(a, _, _, _) => p(a.x, a.y),
        };
        if last.is_none_or(|l| (l.0 - start.0).abs() > 0.01 || (l.1 - start.1).abs() > 0.01) {
            if last.is_some() {
                pb.close();
            }
            pb.move_to(start.0, start.1);
        }
        last = Some(match c {
            OutlineCurve::Line(_, b) => {
                let q = p(b.x, b.y);
                pb.line_to(q.0, q.1);
                q
            }
            OutlineCurve::Quad(_, b, e) => {
                let (q, r) = (p(b.x, b.y), p(e.x, e.y));
                pb.quad_to(q.0, q.1, r.0, r.1);
                r
            }
            OutlineCurve::Cubic(_, b, c2, e) => {
                let (q, r, s) = (p(b.x, b.y), p(c2.x, c2.y), p(e.x, e.y));
                pb.cubic_to(q.0, q.1, r.0, r.1, s.0, s.1);
                s
            }
        });
    }
    pb.close();
    pb.finish()
}

fn advance(font: &FontArc, ch: char, size: f32) -> f32 {
    font.h_advance_unscaled(font.glyph_id(ch)) * size / font.units_per_em().unwrap_or(1000.0)
}

/// 박스 너비에 맞춰 줄바꿈(공백 우선, 긴 낱말은 글자 단위). 글자 번호(`chars` 안 위치)의 줄 묶음을 돌려준다 —
/// 글자마다 굵기가 달라도(`adv(k)`가 k번째 글자의 폭) 같은 번호로 모양을 따라간다. 줄 끝에서 꺾인 공백은 빠진다.
fn wrap(chars: &[char], adv: &dyn Fn(usize) -> f32, width: f32) -> Vec<Vec<usize>> {
    let mut paras: Vec<Vec<usize>> = vec![vec![]];
    for (k, c) in chars.iter().enumerate() {
        if *c == '\n' {
            paras.push(vec![]);
        } else {
            paras.last_mut().unwrap().push(k);
        }
    }
    let mut lines: Vec<Vec<usize>> = vec![];
    for para in paras {
        // 낱말(공백으로 나눈 것)과 그 앞 공백의 번호
        let mut words: Vec<(Option<usize>, Vec<usize>)> = vec![(None, vec![])];
        for k in para {
            if chars[k] == ' ' {
                words.push((Some(k), vec![]));
            } else {
                words.last_mut().unwrap().1.push(k);
            }
        }
        let mut cur: Vec<usize> = vec![];
        let mut cw = 0.0;
        for (space, word) in words {
            let ww: f32 = word.iter().map(|k| adv(*k)).sum();
            let sp = if cur.is_empty() { 0.0 } else { space.map_or(0.0, adv) };
            if !cur.is_empty() && cw + sp + ww > width {
                lines.push(std::mem::take(&mut cur));
                cw = 0.0;
            }
            if ww > width {
                for k in word {
                    let a = adv(k);
                    if cw + a > width && !cur.is_empty() {
                        lines.push(std::mem::take(&mut cur));
                        cw = 0.0;
                    }
                    cur.push(k);
                    cw += a;
                }
            } else {
                if !cur.is_empty() {
                    if let Some(si) = space {
                        cur.push(si);
                    }
                    cw += sp;
                }
                cur.extend(word);
                cw += ww;
            }
        }
        lines.push(cur);
    }
    lines
}

/// 가장자리 부드러움 알파: 진행 앞선 `front`(정규화 좌표 u가 이보다 작으면 열림), 띠 폭 `soft`. soft<=0이면 직선.
fn soft_alpha(u: f32, front: f32, soft: f32) -> f32 {
    if soft <= 0.0 {
        return if u <= front { 1.0 } else { 0.0 };
    }
    let t = ((front - u) / soft).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn box_blur(px: &mut [u8], w: usize, h: usize, r: usize) {
    if r == 0 {
        return;
    }
    let mut tmp = vec![0u8; px.len()];
    for pass in 0..2 {
        let (a, b): (&[u8], &mut [u8]) = if pass == 0 { (&*px, &mut tmp[..]) } else { (&*tmp, &mut *px) };
        // 가로(pass 0)·세로(pass 1) 상자 평균
        let (len, lines, stride_i, stride_l) = if pass == 0 { (w, h, 4, w * 4) } else { (h, w, w * 4, 4) };
        for l in 0..lines {
            for ch in 0..4 {
                let base = l * stride_l + ch;
                let mut sum: u32 = 0;
                let win = 2 * r + 1;
                for i in 0..=r.min(len - 1) {
                    sum += a[base + i * stride_i] as u32;
                }
                for i in 0..len {
                    b[base + i * stride_i] = (sum / win as u32) as u8;
                    let add = i + r + 1;
                    if add < len {
                        sum += a[base + add * stride_i] as u32;
                    }
                    if i >= r {
                        sum -= a[base + (i - r) * stride_i] as u32;
                    }
                }
            }
        }
    }
}

/// 클립의 한 재생 구간 — 장면 프레임 `[start, end)`가 소재 `src`초부터 `speed`배로 흐른다(`speed == 0`이면 `src`의 한 프레임에 멈춘다).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Seg {
    pub start: u32,
    pub end: u32,
    pub src: f64,
    pub speed: f64,
}

/// `clip.speed`·`clip.speeds`를 프레임 단위 재생 구간으로 푼다. `speeds`가 없으면 구간 하나(고정 속도).
pub fn clip_segments(c: &Clip, fps: u32, nf: u32) -> Vec<Seg> {
    let base = c.speed.unwrap_or(1.0);
    let mut steps: Vec<(u32, f64)> = c.speeds.iter().map(|s| (((s.from * fps as f64).round() as u32).min(nf), s.speed)).collect();
    steps.sort_by_key(|x| x.0);
    let mut cuts: Vec<(u32, f64)> = vec![(0, base)];
    for (f, sp) in steps {
        if f == cuts.last().unwrap().0 {
            cuts.pop();
        }
        cuts.push((f, sp));
    }
    let mut segs = Vec::new();
    let mut src = c.in_;
    for (i, (f, sp)) in cuts.iter().enumerate() {
        let end = cuts.get(i + 1).map_or(nf, |x| x.0);
        if end <= *f {
            continue;
        }
        segs.push(Seg { start: *f, end, src, speed: *sp });
        src += (end - f) as f64 * sp / fps as f64;
    }
    if segs.is_empty() {
        segs.push(Seg { start: 0, end: nf.max(1), src: c.in_, speed: base });
    }
    segs
}

/// 구간마다 디코더를 열어 프레임을 순서대로 낸다. 정지 구간은 한 프레임만 디코드해 붙든다.
struct ClipPlayer {
    path: String,
    fps: u32,
    w: u32,
    h: u32,
    cover: bool,
    focus: (f32, f32),
    segs: Vec<Seg>,
    pos: u32,
    idx: usize,
    dec: Option<Decoder>,
    frozen: Option<Vec<u8>>,
    last: Vec<u8>,
}

impl ClipPlayer {
    /// 장면의 `pos`번째 프레임을 내고 다음으로 넘어간다.
    fn next(&mut self) -> Result<Vec<u8>> {
        while self.idx + 1 < self.segs.len() && self.pos >= self.segs[self.idx].end {
            self.idx += 1;
            self.dec = None;
            self.frozen = None;
        }
        let seg = self.segs[self.idx];
        let off = self.pos.saturating_sub(seg.start) as f64;
        let frame = if seg.speed == 0.0 {
            if self.frozen.is_none() {
                let mut d = Decoder::open(&self.path, seg.src, 1.0, self.fps, self.w, self.h, self.cover, self.focus)?;
                self.frozen = Some(d.next().to_vec());
            }
            self.frozen.clone().unwrap()
        } else {
            if self.dec.is_none() {
                let start = seg.src + off * seg.speed / self.fps as f64;
                self.dec = Some(Decoder::open(&self.path, start, seg.speed, self.fps, self.w, self.h, self.cover, self.focus)?);
            }
            self.dec.as_mut().unwrap().next().to_vec()
        };
        self.pos += 1;
        self.last = frame.clone();
        Ok(frame)
    }
}

struct G {
    path: Path,
    cx: f32,
    cy: f32,
    x: f32,
    y: f32,
    e: f32,
    adv: f32,
    /// `spans`가 정한 글자색(없으면 `style.color`).
    color: Option<String>,
}

struct TextLayout<'a> {
    gl: Vec<G>,
    lines: usize,
    lh: f32,
    size: f32,
    ascent: f32,
    descent: f32,
    _font: std::marker::PhantomData<&'a ()>,
}

/// 글리프 하나의 변환 — 글리프 로컬 좌표(기준선 원점)를 화면 좌표로. 프리셋의 이동·배율을 진행도 `g.e`로 계산한다.
fn glyph_tf(preset: &str, g: &G, ox: f32, oy: f32, org: (f32, f32)) -> Transform {
    let (mut dx, mut dy, mut sc) = (0.0, 0.0, 1.0);
    match preset {
        "fade-up" => dy = (1.0 - g.e) * 40.0,
        "scale-in" => sc = 0.6 + 0.4 * g.e,
        "slide-left" => dx = (1.0 - g.e) * 160.0,
        "slide-right" => dx = -(1.0 - g.e) * 160.0,
        _ => {}
    }
    Transform::from_translate(-g.cx, -g.cy).post_scale(sc, sc).post_translate(g.cx + g.x + dx + ox - org.0, g.cy + g.y + dy + oy - org.1)
}

impl Renderer {
    pub fn new(doc: VideoDoc, base: &std::path::Path) -> Result<Renderer> {
        Self::build(doc, base, true)
    }

    /// 요소 위치 계산용 — 서체만 읽고 이미지·소재는 건드리지 않는다.
    pub fn for_layout(doc: VideoDoc, base: &std::path::Path) -> Result<Renderer> {
        Self::build(doc, base, false)
    }

    fn build(doc: VideoDoc, base: &std::path::Path, load_images: bool) -> Result<Renderer> {
        let mut fonts = HashMap::new();
        let mut used: std::collections::BTreeSet<(String, u32)> = Default::default();
        for sc in &doc.scenes {
            for e in sc.elements.iter().filter(|e| e.kind == "text") {
                if let Some(st) = &e.style {
                    let fk = st.font.clone().unwrap_or_else(|| "display".into());
                    used.insert((fk.clone(), st.weight.unwrap_or(400)));
                    for w in e.spans.iter().filter_map(|sp| sp.weight) {
                        used.insert((fk.clone(), w));
                    }
                }
            }
        }
        for (k, f) in &doc.theme.font {
            let bytes = crate::media::read_font(&crate::media::locate(base, f)).with_context(|| format!("서체 {f}"))?;
            for (_, w) in used.iter().filter(|(uk, _)| uk == k) {
                let mut font = FontVec::try_from_vec(bytes.clone()).context("서체 해석")?;
                // 가변 서체(wght 축)면 굵기를 맞춘다. 고정 굵기 서체면 무시된다.
                let _ = font.set_variation(b"wght", *w as f32);
                fonts.insert((k.clone(), *w), FontArc::new(font));
            }
        }
        let mut images = HashMap::new();
        for sc in &doc.scenes {
            for e in sc.elements.iter().filter(|e| load_images && e.kind == "image") {
                let key = e.source.clone().unwrap_or_default();
                if images.contains_key(&key) {
                    continue;
                }
                let src = doc.sources.get(&key).with_context(|| format!("이미지 소재 {key}"))?;
                let file = crate::media::resolve_image(&src.path, base)?;
                let pm = Pixmap::load_png(&file).map_err(|e| anyhow::anyhow!("이미지 {}를 읽지 못했다: {e}", src.path))?;
                images.insert(key, pm);
            }
        }
        Ok(Renderer { doc, base: base.to_path_buf(), fonts, images })
    }

    /// 장면 배경 클립의 재생기 — `start_frame`번째 장면 프레임부터 구간별 속도·정지 프레임대로 프레임을 낸다.
    fn clip_player(&self, c: &Clip, scene_frames: u32, start_frame: u32) -> Result<ClipPlayer> {
        let src = &self.doc.sources[&c.source];
        let f = c.focus.as_ref().map(|f| (f.x, f.y)).unwrap_or((0.5, 0.5));
        Ok(ClipPlayer {
            path: crate::media::resolve_source(&src.path, &self.base)?.to_string_lossy().to_string(),
            fps: self.doc.fps,
            w: self.doc.width,
            h: self.doc.height,
            cover: c.fit.as_deref() != Some("contain"),
            focus: f,
            segs: clip_segments(c, self.doc.fps, scene_frames),
            pos: start_frame,
            idx: 0,
            dec: None,
            frozen: None,
            last: Vec::new(),
        })
    }

    /// 장면의 n번째 프레임(전환 적용 전). bg는 디코드된 배경 RGBA(없으면 단색).
    fn scene_frame(&self, si: usize, n: u32, bg: Option<&[u8]>) -> Pixmap {
        let (w, h) = (self.doc.width, self.doc.height);
        let scene = &self.doc.scenes[si];
        let nf = self.doc.scene_frames(scene);
        let fps = self.doc.fps as f64;
        let t = n as f64 / fps;
        let mut pm = Pixmap::new(w, h).unwrap();
        let bgc = scene.background.as_ref().and_then(|b| b.color.as_ref()).map(|c| color(&self.doc, c, 1.0)).unwrap_or(Color::BLACK);
        pm.fill(bgc);
        if let Some(am) = scene.background.as_ref().and_then(|b| b.ambient.as_ref()) {
            let before: u32 = self.doc.scenes[..si].iter().map(|x| self.doc.scene_frames(x)).sum();
            self.draw_ambient(&mut pm, am, (before + n) as f64 / fps);
        }
        if let (Some(buf), Some(bgd)) = (bg, scene.background.as_ref()) {
            if let Some(clip) = &bgd.clip {
                let src = PixmapRef::from_bytes(buf, w, h).unwrap();
                let z = clip.zoom.as_ref().map_or(1.0, |z| z.from + (z.to - z.from) * (if nf > 1 { n as f32 / (nf - 1) as f32 } else { 0.0 }));
                let (fx, fy) = clip.focus.as_ref().map_or((0.5, 0.5), |f| (f.x, f.y));
                let tr = Transform::from_row(z, 0.0, 0.0, z, -(z - 1.0) * fx * w as f32, -(z - 1.0) * fy * h as f32);
                let paint = PixmapPaint { quality: if (z - 1.0).abs() < 1e-4 { FilterQuality::Nearest } else { FilterQuality::Bilinear }, ..Default::default() };
                pm.draw_pixmap(0, 0, src, &paint, tr, None);
            }
        }
        if let Some(g) = scene.background.as_ref().and_then(|b| b.grade.as_ref()) {
            grade(pm.data_mut(), w as usize, h as usize, g);
        }
        for e in &scene.elements {
            self.draw_element(&mut pm, e, t);
        }
        // 효과
        let mut flash = 0.0f32;
        let mut flash_rgb = (255u8, 255u8, 255u8);
        let (mut sx, mut sy, mut shake_amp) = (0.0f32, 0.0f32, 0.0f32);
        for ef in &scene.effects {
            let start = (ef.at_seconds.unwrap_or(0.0) * fps).round() as u32;
            let len = ef.frames.unwrap_or(if ef.kind == "flash" { 6 } else { 4 });
            if n >= start && n < start + len {
                let k = (n - start) as f32;
                match ef.kind.as_str() {
                    "flash" => {
                        let v = (1.0 - k / len as f32) * ef.intensity.unwrap_or(0.9).clamp(0.0, 1.0);
                        if v >= flash {
                            flash = v;
                            flash_rgb = ef.color.as_ref().and_then(|c| self.doc.resolve_color(c)).and_then(|c| parse_hex(&c)).map_or((255, 255, 255), |(r, g, b, _)| (r, g, b));
                        }
                    }
                    _ => {
                        let amp = ef.amplitude.unwrap_or(8.0) * (1.0 - k / len as f32);
                        // 결정적 의사 난수(프레임 번호만으로 정해진다)
                        let s = ((n.wrapping_mul(2654435761)) >> 8) as f32;
                        sx = (s.sin()) * amp;
                        sy = ((s * 1.7).cos()) * amp;
                        shake_amp = shake_amp.max(amp);
                    }
                }
            }
        }
        if shake_amp > 0.0 {
            let z = 1.0 + 2.0 * shake_amp / w as f32;
            let mut out = Pixmap::new(w, h).unwrap();
            let tr = Transform::from_row(z, 0.0, 0.0, z, -(z - 1.0) * w as f32 / 2.0 + sx, -(z - 1.0) * h as f32 / 2.0 + sy);
            out.draw_pixmap(0, 0, pm.as_ref(), &PixmapPaint { quality: FilterQuality::Bilinear, ..Default::default() }, tr, None);
            pm = out;
        }
        if flash > 0.0 {
            let mut p = Paint::default();
            p.set_color_rgba8(flash_rgb.0, flash_rgb.1, flash_rgb.2, (flash * 255.0) as u8);
            pm.fill_rect(Rect::from_xywh(0.0, 0.0, w as f32, h as f32).unwrap(), &p, Transform::identity(), None);
        }
        pm
    }

    fn draw_element(&self, pm: &mut Pixmap, e: &Element, t: f64) {
        let from = e.visible.as_ref().and_then(|v| v.from_seconds).unwrap_or(0.0);
        if t < from {
            return;
        }
        if let Some(d) = e.visible.as_ref().and_then(|v| v.seconds) {
            if t >= from + d {
                return;
            }
        }
        // 가림막 등장(wipe-in): 요소를 한 장에 그린 뒤 왼쪽에서 오른쪽으로 열리는 가림판으로 합성한다.
        if let Some(m) = e.motion.as_ref().filter(|m| m.preset == "wipe-in") {
            let prog = ease_out(((t - from - m.delay.unwrap_or(0.0)) / m.duration.unwrap_or(0.5).max(1e-3)) as f32);
            if prog <= 0.0 {
                return;
            }
            let (w, h) = (pm.width(), pm.height());
            let mut layer = Pixmap::new(w, h).unwrap();
            self.draw_body(&mut layer, e, t, from, true);
            let margin = (e.bx.h * 0.5).max(60.0);
            let soft = m.softness.unwrap_or(0.0).clamp(0.0, 1.0);
            if soft > 0.0 {
                // 부드러운 열림: 열리는 길이를 0~1로 보고 열 단위로 알파를 곱한다.
                let full = e.bx.w + 2.0 * margin;
                let front = prog * (1.0 + soft);
                let wu = w as usize;
                let d = layer.data_mut();
                for x in 0..wu {
                    let u = ((x as f32 + 0.5) - (e.bx.x - margin)) / full;
                    let al = soft_alpha(u, front, soft);
                    if al >= 1.0 {
                        continue;
                    }
                    for y in 0..h as usize {
                        let i = (y * wu + x) * 4;
                        for c in 0..4 {
                            d[i + c] = (d[i + c] as f32 * al).round() as u8;
                        }
                    }
                }
                pm.draw_pixmap(0, 0, layer.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                return;
            }
            let (x0, ww) = (e.bx.x - margin, (e.bx.w + 2.0 * margin) * prog);
            if let (Some(r), Some(mut mask)) = (Rect::from_xywh(x0.max(0.0), 0.0, (ww - (x0.max(0.0) - x0)).max(0.5), h as f32), Mask::new(w, h)) {
                mask.fill_path(&PathBuilder::from_rect(r), FillRule::Winding, false, Transform::identity());
                pm.draw_pixmap(0, 0, layer.as_ref(), &PixmapPaint::default(), Transform::identity(), Some(&mask));
            }
            return;
        }
        self.draw_body(pm, e, t, from, false);
    }

    fn draw_body(&self, pm: &mut Pixmap, e: &Element, t: f64, from: f64, full: bool) {
        match e.kind.as_str() {
            "shape" => self.draw_shape(pm, e, t, from, full),
            "image" => self.draw_image(pm, e, t, from, full),
            "chart" => self.draw_chart(pm, e, t, from, full),
            _ => self.draw_text(pm, e, t, from, full),
        }
    }

    /// 글자 아닌 요소의 모션 → (투명도 곱, dx, dy, 배율). `full`이면 모션 없이 완성 상태.
    fn box_motion(e: &Element, t: f64, from: f64, full: bool) -> (f32, f32, f32, f32) {
        let Some(m) = e.motion.as_ref().filter(|_| !full) else { return (1.0, 0.0, 0.0, 1.0) };
        let p = ease_out(((t - from - m.delay.unwrap_or(0.0)) / m.duration.unwrap_or(0.5).max(1e-3)) as f32);
        match m.preset.as_str() {
            "fade-up" => (p, 0.0, (1.0 - p) * 40.0, 1.0),
            "scale-in" => (p, 0.0, 0.0, 0.6 + 0.4 * p),
            "slide-left" => (p, (1.0 - p) * 160.0, 0.0, 1.0),
            "slide-right" => (p, -(1.0 - p) * 160.0, 0.0, 1.0),
            "fade" => (p, 0.0, 0.0, 1.0),
            _ => (1.0, 0.0, 0.0, 1.0),
        }
    }

    fn draw_shape(&self, pm: &mut Pixmap, e: &Element, t: f64, from: f64, full: bool) {
        let Some(sh) = &e.shape else { return };
        let st = e.style.clone().unwrap_or_default();
        let (ma, dx, dy, sc) = Self::box_motion(e, t, from, full);
        let alpha = ma * st.opacity.unwrap_or(1.0);
        if alpha <= 0.0 {
            return;
        }
        let b = &e.bx;
        let (cx, cy) = (b.x + b.w / 2.0, b.y + b.h / 2.0);
        let tr = Transform::from_translate(-cx, -cy).post_scale(sc, sc).post_translate(cx + dx, cy + dy);
        if sh.kind == "line" {
            if let Some(s) = &st.stroke {
                let mut pb = PathBuilder::new();
                pb.move_to(b.x, b.y);
                pb.line_to(b.x + b.w, b.y + b.h);
                let mut p = Paint::default();
                p.set_color(color(&self.doc, &s.color, alpha));
                p.anti_alias = true;
                if let Some(path) = pb.finish() {
                    pm.stroke_path(&path, &p, &SkStroke { width: s.width.max(0.5), line_cap: tiny_skia::LineCap::Round, ..Default::default() }, tr, None);
                }
            }
            return;
        }
        let path = if sh.kind == "ellipse" {
            Rect::from_xywh(b.x, b.y, b.w, b.h).and_then(PathBuilder::from_oval)
        } else {
            rrect_path(b.x, b.y, b.w, b.h, if sh.kind == "rrect" { sh.radius.unwrap_or(16.0) } else { 0.0 })
        };
        let Some(path) = path else { return };
        if let Some(shd) = &st.shadow {
            // 그림자: 모양의 실루엣을 번짐 여백을 둔 레이어에 그려 흐린 뒤 (dx, dy)만큼 옮겨 합성한다.
            let blur = shd.blur.unwrap_or(0.0).max(0.0);
            let sw = st.stroke.as_ref().map_or(0.0, |s| s.width);
            let m = (blur * 2.0 + sw + 2.0).ceil();
            let (rw, rh) = (b.w * sc, b.h * sc);
            let (ox, oy) = ((cx + dx - rw / 2.0 - m).floor(), (cy + dy - rh / 2.0 - m).floor());
            let (lw, lh) = ((rw + 2.0 * m).ceil() as u32 + 2, (rh + 2.0 * m).ceil() as u32 + 2);
            if let Some(mut layer) = Pixmap::new(lw, lh) {
                let mut sp = Paint::default();
                sp.set_color(color(&self.doc, &shd.color, alpha));
                sp.anti_alias = true;
                let ltr = tr.post_translate(-ox, -oy);
                if sh.kind == "line" {
                    let mut pb = PathBuilder::new();
                    pb.move_to(b.x, b.y);
                    pb.line_to(b.x + b.w, b.y + b.h);
                    if let Some(lp) = pb.finish() {
                        layer.stroke_path(&lp, &sp, &SkStroke { width: sw.max(0.5), line_cap: tiny_skia::LineCap::Round, ..Default::default() }, ltr, None);
                    }
                } else {
                    layer.fill_path(&path, &sp, FillRule::Winding, ltr, None);
                    if sw > 0.0 {
                        layer.stroke_path(&path, &sp, &SkStroke { width: sw, line_join: LineJoin::Round, ..Default::default() }, ltr, None);
                    }
                }
                box_blur(layer.data_mut(), lw as usize, lh as usize, (blur / 2.0).round() as usize);
                pm.draw_pixmap((ox + shd.dx.unwrap_or(0.0)).round() as i32, (oy + shd.dy.unwrap_or(0.0)).round() as i32, layer.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
            }
        }
        let mut p = Paint::default();
        p.anti_alias = true;
        if let Some(g) = &sh.gradient {
            let th = g.angle.unwrap_or(0.0).to_radians();
            let half = (b.w * th.cos().abs() + b.h * th.sin().abs()) / 2.0;
            let (ux, uy) = (th.cos(), th.sin());
            let stops = vec![GradientStop::new(0.0, color(&self.doc, &g.from, alpha)), GradientStop::new(1.0, color(&self.doc, &g.to, alpha))];
            if let Some(sd) = LinearGradient::new(Point::from_xy(cx - ux * half, cy - uy * half), Point::from_xy(cx + ux * half, cy + uy * half), stops, SpreadMode::Pad, Transform::identity()) {
                p.shader = sd;
                pm.fill_path(&path, &p, FillRule::Winding, tr, None);
            }
        } else if let Some(f) = &sh.fill {
            p.shader = Shader::SolidColor(color(&self.doc, f, alpha));
            pm.fill_path(&path, &p, FillRule::Winding, tr, None);
        }
        if let Some(s) = &st.stroke {
            if s.width > 0.0 {
                let mut sp = Paint::default();
                sp.set_color(color(&self.doc, &s.color, alpha));
                sp.anti_alias = true;
                pm.stroke_path(&path, &sp, &SkStroke { width: s.width, line_join: LineJoin::Round, ..Default::default() }, tr, None);
            }
        }
    }

    /// 은은한 배경 움직임 — 각도가 천천히 흔들리는 그라데이션 위로 빛무리 둘이 떠다닌다. `t`는 영상 전체 시각.
    fn draw_ambient(&self, pm: &mut Pixmap, am: &Ambient, t: f64) {
        let tau = std::f64::consts::TAU;
        let (fw, fh) = (pm.width() as f32, pm.height() as f32);
        let period = am.period.unwrap_or(10.0).max(0.1);
        let ang = (am.angle.unwrap_or(90.0) + am.swing.unwrap_or(20.0) * (t / period * tau).sin() as f32).to_radians();
        let (ux, uy) = (ang.cos(), ang.sin());
        let half = (fw * ux.abs() + fh * uy.abs()) / 2.0;
        let (cx, cy) = (fw / 2.0, fh / 2.0);
        let full = Rect::from_xywh(0.0, 0.0, fw, fh).unwrap();
        let stops = vec![GradientStop::new(0.0, color(&self.doc, &am.from, 1.0)), GradientStop::new(1.0, color(&self.doc, &am.to, 1.0))];
        if let Some(sd) = LinearGradient::new(Point::from_xy(cx - ux * half, cy - uy * half), Point::from_xy(cx + ux * half, cy + uy * half), stops, SpreadMode::Pad, Transform::identity()) {
            let mut p = Paint::default();
            p.shader = sd;
            pm.fill_rect(full, &p, Transform::identity(), None);
        }
        if let Some(g) = &am.glow {
            let op = am.glow_opacity.unwrap_or(0.18).clamp(0.0, 1.0);
            for k in 0..2 {
                let kf = k as f64;
                let gx = fw as f64 * (0.5 + 0.32 * (t / (period * 1.3) * tau + kf * std::f64::consts::PI).sin());
                let gy = fh as f64 * (0.5 + 0.28 * (t / (period * 1.7) * tau + kf * 2.1).cos());
                let c = Point::from_xy(gx as f32, gy as f32);
                let stops = vec![GradientStop::new(0.0, color(&self.doc, g, op)), GradientStop::new(1.0, color(&self.doc, g, 0.0))];
                if let Some(sd) = tiny_skia::RadialGradient::new(c, c, fw.max(fh) * 0.65, stops, SpreadMode::Pad, Transform::identity()) {
                    let mut p = Paint::default();
                    p.shader = sd;
                    pm.fill_rect(full, &p, Transform::identity(), None);
                }
            }
        }
    }

    /// 그래프 — 선(`line`)은 왼쪽부터 길이를 따라 그려지고, 막대(`bar`)는 바닥에서 차례로 자란다.
    fn draw_chart(&self, pm: &mut Pixmap, e: &Element, t: f64, from: f64, full: bool) {
        let Some(ch) = &e.chart else { return };
        if ch.values.is_empty() {
            return;
        }
        let st = e.style.clone().unwrap_or_default();
        let (ma, dx, dy, sc) = Self::box_motion(e, t, from, full);
        let alpha = ma * st.opacity.unwrap_or(1.0);
        if alpha <= 0.0 {
            return;
        }
        let b = &e.bx;
        let (cx, cy) = (b.x + b.w / 2.0, b.y + b.h / 2.0);
        let tr = Transform::from_translate(-cx, -cy).post_scale(sc, sc).post_translate(cx + dx, cy + dy);
        let secs = ch.seconds.unwrap_or(0.8);
        let raw = if secs <= 0.0 { 1.0 } else { ((t - from - ch.delay.unwrap_or(0.0)) / secs).clamp(0.0, 1.0) as f32 };
        let bar = ch.kind == "bar";
        let vmin = ch.values.iter().cloned().fold(f64::MAX, f64::min);
        let vmax = ch.values.iter().cloned().fold(f64::MIN, f64::max);
        let lo = ch.min.unwrap_or(if bar { vmin.min(0.0) } else { vmin });
        let mut hi = ch.max.unwrap_or(if bar { vmax.max(0.0) } else { vmax });
        if hi - lo < 1e-12 {
            hi = lo + 1.0;
        }
        let n = ch.values.len();
        let main = ch.color.as_deref().unwrap_or("#ffffff");
        if bar {
            let y_of = |v: f64| b.y + b.h - ((v.clamp(lo, hi) - lo) / (hi - lo)) as f32 * b.h;
            let base = y_of(0.0f64.clamp(lo, hi));
            let slot = b.w / n as f32;
            let gap = ch.gap.unwrap_or(0.3).clamp(0.0, 0.9);
            let bw = slot * (1.0 - gap);
            for (i, v) in ch.values.iter().enumerate() {
                let p = ease_out(raw * 1.6 - i as f32 / n as f32 * 0.6);
                let tip = base + (y_of(*v) - base) * p;
                let (top, h) = (tip.min(base), (tip - base).abs());
                if h < 0.5 {
                    continue;
                }
                let x = b.x + slot * i as f32 + (slot - bw) / 2.0;
                let Some(path) = rrect_path(x, top, bw, h, ch.radius.unwrap_or(0.0)) else { continue };
                let mut pt = Paint::default();
                pt.anti_alias = true;
                pt.set_color(color(&self.doc, ch.colors.get(i).map(|c| c.as_str()).unwrap_or(main), alpha));
                pm.fill_path(&path, &pt, FillRule::Winding, tr, None);
            }
            return;
        }
        if raw <= 0.0 {
            return;
        }
        let lw = ch.width.unwrap_or(6.0).max(0.5);
        let pad = lw * 1.3;
        let (ix0, ix1, iy0, iy1) = (b.x + pad, b.x + b.w - pad, b.y + pad, b.y + b.h - pad);
        let pts: Vec<(f32, f32)> = ch
            .values
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let x = if n == 1 { (ix0 + ix1) / 2.0 } else { ix0 + (ix1 - ix0) * i as f32 / (n - 1) as f32 };
                (x, iy1 - ((v.clamp(lo, hi) - lo) / (hi - lo)) as f32 * (iy1 - iy0))
            })
            .collect();
        // 길이를 따라 raw만큼 그린 앞부분
        let total: f32 = pts.windows(2).map(|w| ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt()).sum();
        let mut left = ease_out(raw) * total;
        let mut vis = vec![pts[0]];
        for w in pts.windows(2) {
            let l = ((w[1].0 - w[0].0).powi(2) + (w[1].1 - w[0].1).powi(2)).sqrt();
            if left >= l {
                vis.push(w[1]);
                left -= l;
            } else {
                let f = if l > 0.0 { left / l } else { 0.0 };
                vis.push((w[0].0 + (w[1].0 - w[0].0) * f, w[0].1 + (w[1].1 - w[0].1) * f));
                break;
            }
        }
        if vis.len() >= 2 {
            if let Some(fc) = &ch.fill {
                let mut pb = PathBuilder::new();
                pb.move_to(vis[0].0, b.y + b.h);
                for q in &vis {
                    pb.line_to(q.0, q.1);
                }
                pb.line_to(vis[vis.len() - 1].0, b.y + b.h);
                pb.close();
                let stops = vec![GradientStop::new(0.0, color(&self.doc, fc, alpha)), GradientStop::new(1.0, color(&self.doc, fc, 0.0))];
                if let (Some(path), Some(sd)) = (pb.finish(), LinearGradient::new(Point::from_xy(0.0, b.y), Point::from_xy(0.0, b.y + b.h), stops, SpreadMode::Pad, Transform::identity())) {
                    let mut pt = Paint::default();
                    pt.shader = sd;
                    pt.anti_alias = true;
                    pm.fill_path(&path, &pt, FillRule::Winding, tr, None);
                }
            }
            let mut pb = PathBuilder::new();
            pb.move_to(vis[0].0, vis[0].1);
            for q in &vis[1..] {
                pb.line_to(q.0, q.1);
            }
            if let Some(path) = pb.finish() {
                let mut pt = Paint::default();
                pt.anti_alias = true;
                pt.set_color(color(&self.doc, main, alpha));
                pm.stroke_path(&path, &pt, &SkStroke { width: lw, line_cap: tiny_skia::LineCap::Round, line_join: LineJoin::Round, ..Default::default() }, tr, None);
            }
        }
        if ch.dot.unwrap_or(true) {
            let q = vis[vis.len() - 1];
            if let Some(path) = Rect::from_xywh(q.0 - lw * 1.1, q.1 - lw * 1.1, lw * 2.2, lw * 2.2).and_then(PathBuilder::from_oval) {
                let mut pt = Paint::default();
                pt.anti_alias = true;
                pt.set_color(color(&self.doc, main, alpha));
                pm.fill_path(&path, &pt, FillRule::Winding, tr, None);
            }
        }
    }

    fn draw_image(&self, pm: &mut Pixmap, e: &Element, t: f64, from: f64, full: bool) {
        let Some(img) = e.source.as_ref().and_then(|k| self.images.get(k)) else { return };
        let st = e.style.clone().unwrap_or_default();
        let (ma, dx, dy, sc) = Self::box_motion(e, t, from, full);
        let alpha = ma * st.opacity.unwrap_or(1.0);
        if alpha <= 0.0 {
            return;
        }
        let b = &e.bx;
        let (iw, ih) = (img.width() as f32, img.height() as f32);
        let cover = e.fit.as_deref() == Some("cover");
        let k = if cover { (b.w / iw).max(b.h / ih) } else { (b.w / iw).min(b.h / ih) };
        let (ox, oy) = (b.x + (b.w - iw * k) / 2.0, b.y + (b.h - ih * k) / 2.0);
        let (cx, cy) = (b.x + b.w / 2.0, b.y + b.h / 2.0);
        let world = Transform::from_translate(-cx, -cy).post_scale(sc, sc).post_translate(cx + dx, cy + dy);
        let tr = Transform::from_scale(k, k).post_translate(ox, oy).post_concat(world);
        let mask = if cover {
            Mask::new(pm.width(), pm.height()).and_then(|mut m| {
                m.fill_path(&PathBuilder::from_rect(Rect::from_xywh(b.x, b.y, b.w, b.h)?), FillRule::Winding, true, world);
                Some(m)
            })
        } else {
            None
        };
        let paint = PixmapPaint { opacity: alpha, quality: FilterQuality::Bicubic, ..Default::default() };
        pm.draw_pixmap(0, 0, img.as_ref(), &paint, tr, mask.as_ref());
    }

    /// 글자 요소의 글리프 배치(줄바꿈·정렬·글자별 모션 진행도). 그리기와 요소 위치 계산이 같은 배치를 쓴다.
    fn text_layout(&self, e: &Element, t: f64, from: f64, full: bool) -> TextLayout<'_> {
        let st = e.style.clone().unwrap_or_default();
        let fname = st.font.clone().unwrap_or_else(|| "display".into());
        let bw = st.weight.unwrap_or(400);
        let font = &self.fonts[&(fname.clone(), bw)];
        let size = st.size.unwrap_or(64.0);
        let mut chars: Vec<char> = e.value.clone().unwrap_or_default().chars().collect();
        let rules: Vec<SpanRule> = e.spans.iter().map(|sp| SpanRule { text: &sp.text, color: sp.color.as_deref(), weight: sp.weight }).collect();
        let mut attrs = char_attrs(&chars, &rules, bw);
        if let (Some(c), Some(num)) = (&e.count, find_number(&chars)) {
            let p = ease_out(((t - from - c.delay.unwrap_or(0.0)) / c.seconds.unwrap_or(1.0).max(1e-3)) as f32);
            (chars, attrs) = counted(&chars, &attrs, &num, c.from.unwrap_or(0.0), p);
        }
        let fnt = |k: usize| self.fonts.get(&(fname.clone(), attrs[k].weight)).unwrap_or(font);
        let adv_of = |k: usize| advance(fnt(k), chars[k], size);
        let lines = wrap(&chars, &adv_of, e.bx.w);
        let lh = size * st.line_height.unwrap_or(1.25);
        let upm = font.units_per_em().unwrap_or(1000.0);
        let ascent = font.ascent_unscaled() * size / upm;
        let descent = -font.descent_unscaled() * size / upm;
        let mut gl: Vec<G> = vec![];
        let mut idx = 0usize;
        for (li, line) in lines.iter().enumerate() {
            let lw: f32 = line.iter().map(|k| adv_of(*k)).sum();
            let mut x = match st.align.as_deref() {
                Some("center") => e.bx.x + (e.bx.w - lw) / 2.0,
                Some("right") => e.bx.x + e.bx.w - lw,
                _ => e.bx.x,
            };
            let y = e.bx.y + ascent + li as f32 * lh;
            for &k in line {
                let ch = chars[k];
                let a = adv_of(k);
                let (delay, dur, per_char) = e.motion.as_ref().map_or((0.0, 0.0, false), |m| (m.delay.unwrap_or(0.0), m.duration.unwrap_or(0.5), m.stagger.as_deref() == Some("char")));
                let d = delay + if per_char { idx as f64 * 0.04 } else { 0.0 };
                let prog = if e.motion.is_none() || full { 1.0 } else { ease_out(((t - from - d) / dur.max(1e-3)) as f32) };
                if !ch.is_whitespace() {
                    if let Some(path) = glyph_path(fnt(k), ch, size) {
                        gl.push(G { path, cx: a / 2.0, cy: -size * 0.35, x, y, e: prog, adv: a, color: attrs[k].color.clone() });
                    }
                }
                x += a;
                idx += 1;
            }
        }
        TextLayout { gl, lines: lines.len(), lh, size, ascent, descent, _font: std::marker::PhantomData }
    }

    /// 그 시각(장면 안 시각 `t`, 보이기 시작한 시각 `from`)에 요소가 실제로 그려지는 사각형 `(x, y, w, h)`.
    /// 모션의 이동·배율, 글자의 실제 폭·높이(글리프 칸의 합), 테두리 두께, 가림막 등장의 열린 폭을 반영한다. 아직 아무것도 안 나왔으면 None.
    /// 그림자·글로우의 번짐은 넣지 않는다. 그리기와 같은 `text_layout`·`glyph_tf`·`box_motion`을 쓴다.
    pub fn element_rect(&self, e: &Element, t: f64, from: f64) -> Option<(f32, f32, f32, f32)> {
        let wipe = e.motion.as_ref().filter(|m| m.preset == "wipe-in");
        let rect = if e.kind == "text" {
            let st = e.style.clone().unwrap_or_default();
            let lay = self.text_layout(e, t, from, wipe.is_some());
            let preset = e.motion.as_ref().map(|m| m.preset.as_str()).unwrap_or("");
            let sw = st.stroke.as_ref().map_or(0.0, |s| s.width);
            let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for g in lay.gl.iter().filter(|g| g.e > 0.0) {
                let tr = glyph_tf(preset, g, 0.0, 0.0, (0.0, 0.0));
                // 글리프 칸: 진행폭 × (ascent+descent). 글리프 기준점(g.x, g.y)이 기준선이다.
                for (px, py) in [(g.x, g.y - lay.ascent), (g.x + g.adv, g.y - lay.ascent), (g.x, g.y + lay.descent), (g.x + g.adv, g.y + lay.descent)] {
                    let mut p = tiny_skia::Point::from_xy(px - g.x, py - g.y);
                    // glyph_tf는 글리프 로컬 좌표(기준선 원점)를 받는다
                    tr.map_points(std::slice::from_mut(&mut p));
                    x0 = x0.min(p.x - sw);
                    y0 = y0.min(p.y - sw);
                    x1 = x1.max(p.x + sw);
                    y1 = y1.max(p.y + sw);
                }
            }
            if x0 > x1 {
                return None;
            }
            (x0, y0, x1 - x0, y1 - y0)
        } else {
            let (ma, dx, dy, sc) = Self::box_motion(e, t, from, wipe.is_some());
            if ma <= 0.0 {
                return None;
            }
            let b = &e.bx;
            let (cx, cy) = (b.x + b.w / 2.0 + dx, b.y + b.h / 2.0 + dy);
            let sw = if e.kind == "shape" { e.style.as_ref().and_then(|s| s.stroke.as_ref()).map_or(0.0, |s| s.width / 2.0) } else { 0.0 };
            (cx - b.w * sc / 2.0 - sw, cy - b.h * sc / 2.0 - sw, b.w * sc + 2.0 * sw, b.h * sc + 2.0 * sw)
        };
        if let Some(m) = wipe {
            // 그리기와 같은 가림판: 왼쪽 경계에서 (박스 폭+양쪽 여백) × 진행도만큼 열린다
            let prog = ease_out(((t - from - m.delay.unwrap_or(0.0)) / m.duration.unwrap_or(0.5).max(1e-3)) as f32);
            if prog <= 0.0 {
                return None;
            }
            let margin = (e.bx.h * 0.5).max(60.0);
            let soft = m.softness.unwrap_or(0.0).clamp(0.0, 1.0);
            let right = e.bx.x - margin + (e.bx.w + 2.0 * margin) * prog * (1.0 + soft);
            let w = right.min(rect.0 + rect.2) - rect.0;
            if w <= 0.0 {
                return None;
            }
            return Some((rect.0, rect.1, w, rect.3));
        }
        Some(rect)
    }

    fn draw_text(&self, pm: &mut Pixmap, e: &Element, t: f64, from: f64, full: bool) {
        let st = e.style.clone().unwrap_or_default();
        let lay = self.text_layout(e, t, from, full);
        let (size, lh, nlines) = (lay.size, lay.lh, lay.lines);
        let opacity = st.opacity.unwrap_or(1.0);
        let stroke_w = st.stroke.as_ref().map_or(0.0, |s| s.width);
        let gl = lay.gl;
        let preset = e.motion.as_ref().map(|m| m.preset.as_str()).unwrap_or("");
        let xf = |g: &G, ox: f32, oy: f32, org: (f32, f32)| glyph_tf(preset, g, ox, oy, org);
        // 그림자: 박스 주변 레이어에 그려 흐린 뒤 합성
        if let Some(sh) = &st.shadow {
            let blur = sh.blur.unwrap_or(0.0);
            let m = (blur * 2.0 + stroke_w * 2.0 + size).ceil();
            let org = (e.bx.x - m, e.bx.y - m);
            let lw = (e.bx.w + 2.0 * m).ceil() as u32;
            let lhh = (nlines as f32 * lh + 2.0 * m + size).ceil() as u32;
            if let Some(mut layer) = Pixmap::new(lw, lhh) {
                for g in &gl {
                    if g.e <= 0.0 {
                        continue;
                    }
                    let mut p = Paint::default();
                    p.set_color(color(&self.doc, &sh.color, g.e * opacity));
                    p.anti_alias = true;
                    let tr = xf(g, 0.0, 0.0, org);
                    if stroke_w > 0.0 {
                        let s = SkStroke { width: stroke_w * 2.0, line_join: LineJoin::Round, ..Default::default() };
                        layer.stroke_path(&g.path, &p, &s, tr, None);
                    }
                    layer.fill_path(&g.path, &p, FillRule::Winding, tr, None);
                }
                box_blur(layer.data_mut(), lw as usize, lhh as usize, (blur / 2.0).round() as usize);
                pm.draw_pixmap((org.0 + sh.dx.unwrap_or(0.0)).round() as i32, (org.1 + sh.dy.unwrap_or(0.0)).round() as i32, layer.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
            }
        }
        for g in &gl {
            if g.e <= 0.0 {
                continue;
            }
            let tr = xf(g, 0.0, 0.0, (0.0, 0.0));
            if let Some(s) = &st.stroke {
                if s.width > 0.0 {
                    let mut p = Paint::default();
                    p.set_color(color(&self.doc, &s.color, g.e * opacity));
                    p.anti_alias = true;
                    let sk = SkStroke { width: s.width * 2.0, line_join: LineJoin::Round, ..Default::default() };
                    pm.stroke_path(&g.path, &p, &sk, tr, None);
                }
            }
            let mut p = Paint::default();
            p.set_color(color(&self.doc, g.color.as_deref().or(st.color.as_deref()).unwrap_or("#ffffff"), g.e * opacity));
            p.anti_alias = true;
            pm.fill_path(&g.path, &p, FillRule::Winding, tr, None);
        }
    }

    /// 전환(장면 시작부) 적용. 앞 장면의 마지막 프레임(`prev`)과 새 장면 프레임(`cur`)을 섞는다.
    fn transition(&self, si: usize, n: u32, cur: Pixmap, prev: impl FnOnce() -> Option<Pixmap>) -> Pixmap {
        let sc = &self.doc.scenes[si];
        let Some(tr) = &sc.transition else { return cur };
        let tf = (tr.seconds.unwrap_or(0.0) * self.doc.fps as f64).round() as u32;
        if tr.kind == "cut" || tf == 0 || n >= tf {
            return cur;
        }
        let a = (n as f32 + 1.0) / (tf as f32 + 1.0);
        let (w, h) = (self.doc.width, self.doc.height);
        let full = Rect::from_xywh(0.0, 0.0, w as f32, h as f32).unwrap();
        let rgb = |c: Option<&String>, def: (u8, u8, u8)| c.and_then(|c| self.doc.resolve_color(c)).and_then(|c| parse_hex(&c)).map_or(def, |(r, g, b, _)| (r, g, b));
        let mut out = cur;
        match tr.kind.as_str() {
            "fade" => {
                if let Some(pv) = prev() {
                    let d = out.data_mut();
                    for (o, p) in d.iter_mut().zip(pv.data()) {
                        *o = (*p as f32 * (1.0 - a) + *o as f32 * a).round() as u8;
                    }
                }
            }
            "dip" => {
                // 앞 장면이 색으로 잦아들었다가 새 장면이 그 색에서 나온다.
                let Some(pv) = prev() else { return out };
                let c = rgb(tr.color.as_ref(), (0, 0, 0));
                let (mut base, k) = if a < 0.5 { (pv, a * 2.0) } else { (out, (1.0 - a) * 2.0) };
                let mut p = Paint::default();
                p.set_color_rgba8(c.0, c.1, c.2, (k * 255.0).round() as u8);
                base.fill_rect(full, &p, Transform::identity(), None);
                out = base;
            }
            "wipe" | "slide" | "zoom" => {
                let Some(pv) = prev() else { return out };
                let e = ease_in_out(a);
                let (fw, fh) = (w as f32, h as f32);
                let dir = tr.direction.as_deref().unwrap_or("left");
                let mut res = Pixmap::new(w, h).unwrap();
                let plain = PixmapPaint::default();
                match tr.kind.as_str() {
                    "wipe" if tr.softness.unwrap_or(0.0) > 0.0 => {
                        // 부드러운 가장자리: 새 장면이 들어오는 축을 0~1로 정규화해 띠 폭만큼 알파가 서서히 올라간다.
                        let soft = tr.softness.unwrap_or(0.0).clamp(0.0, 1.0);
                        let front = e * (1.0 + soft);
                        let (wu, hu) = (w as usize, h as usize);
                        let (pd, cd) = (pv.data(), out.data());
                        let mut buf = vec![0u8; pd.len()];
                        for y in 0..hu {
                            for x in 0..wu {
                                let u = match dir {
                                    "right" => (x as f32 + 0.5) / fw,
                                    "up" => 1.0 - (y as f32 + 0.5) / fh,
                                    "down" => (y as f32 + 0.5) / fh,
                                    _ => 1.0 - (x as f32 + 0.5) / fw,
                                };
                                let al = soft_alpha(u, front, soft);
                                let i = (y * wu + x) * 4;
                                for c in 0..4 {
                                    buf[i + c] = (pd[i + c] as f32 * (1.0 - al) + cd[i + c] as f32 * al).round() as u8;
                                }
                            }
                        }
                        res.data_mut().copy_from_slice(&buf);
                    }
                    "wipe" => {
                        res.draw_pixmap(0, 0, pv.as_ref(), &plain, Transform::identity(), None);
                        let r = match dir {
                            "right" => Rect::from_xywh(0.0, 0.0, (fw * e).max(0.5), fh),
                            "up" => Rect::from_xywh(0.0, fh * (1.0 - e), fw, (fh * e).max(0.5)),
                            "down" => Rect::from_xywh(0.0, 0.0, fw, (fh * e).max(0.5)),
                            _ => Rect::from_xywh(fw * (1.0 - e), 0.0, (fw * e).max(0.5), fh),
                        };
                        if let (Some(r), Some(mut m)) = (r, Mask::new(w, h)) {
                            m.fill_path(&PathBuilder::from_rect(r), FillRule::Winding, false, Transform::identity());
                            res.draw_pixmap(0, 0, out.as_ref(), &plain, Transform::identity(), Some(&m));
                        }
                    }
                    "slide" => {
                        let (px, py, cx, cy) = match dir {
                            "right" => (e * fw, 0.0, -(1.0 - e) * fw, 0.0),
                            "up" => (0.0, e * fh, 0.0, -(1.0 - e) * fh),
                            "down" => (0.0, -e * fh, 0.0, (1.0 - e) * fh),
                            _ => (-e * fw, 0.0, (1.0 - e) * fw, 0.0),
                        };
                        // 방향은 새 장면이 들어오는 움직임이다: left면 오른쪽에서 들어와 왼쪽으로 민다. up/down은 y 부호를 뒤집어 맞춘다.
                        let (py, cy) = if dir == "up" || dir == "down" { (-py, -cy) } else { (py, cy) };
                        res.draw_pixmap(px.round() as i32, py.round() as i32, pv.as_ref(), &plain, Transform::identity(), None);
                        res.draw_pixmap(cx.round() as i32, cy.round() as i32, out.as_ref(), &plain, Transform::identity(), None);
                    }
                    _ => {
                        // 줌 크로스: 앞 장면은 확대되며 사라지고 새 장면은 크게 시작해 제자리로 줄어든다.
                        let at = |s: f32| Transform::from_translate(-fw / 2.0, -fh / 2.0).post_scale(s, s).post_translate(fw / 2.0, fh / 2.0);
                        let q = |op: f32| PixmapPaint { opacity: op, quality: FilterQuality::Bilinear, ..Default::default() };
                        res.draw_pixmap(0, 0, pv.as_ref(), &q(1.0), at(1.0 + 0.6 * e), None);
                        res.draw_pixmap(0, 0, out.as_ref(), &q(e), at(1.6 - 0.6 * e), None);
                    }
                }
                out = res;
            }
            _ => {
                // flash: 새 장면 위에 색이 얹혔다가 걷힌다.
                let c = rgb(tr.color.as_ref(), (255, 255, 255));
                let mut p = Paint::default();
                p.set_color_rgba8(c.0, c.1, c.2, ((1.0 - a) * tr.intensity.unwrap_or(1.0).clamp(0.0, 1.0) * 255.0) as u8);
                out.fill_rect(full, &p, Transform::identity(), None);
            }
        }
        out
    }

    /// 전체 n번째(0부터) 프레임 하나 — 장면 시작부터 디코드하지 않고 해당 시각만 요청한다.
    pub fn frame_at(&self, global: u32) -> Result<Pixmap> {
        let mut acc = 0;
        for (si, s) in self.doc.scenes.iter().enumerate() {
            let nf = self.doc.scene_frames(s);
            if global < acc + nf {
                return self.single(si, global - acc);
            }
            acc += nf;
        }
        anyhow::bail!("프레임 {global}은 영상 밖이다(전체 {acc}프레임)")
    }

    fn single(&self, si: usize, n: u32) -> Result<Pixmap> {
        let s = &self.doc.scenes[si];
        let clip = s.background.as_ref().and_then(|b| b.clip.as_ref());
        let cur = match clip {
            Some(c) => {
                let mut d = self.clip_player(c, self.doc.scene_frames(s), n)?;
                let f = d.next()?;
                self.scene_frame(si, n, Some(&f))
            }
            None => self.scene_frame(si, n, None),
        };
        let nf_prev = if si > 0 { self.doc.scene_frames(&self.doc.scenes[si - 1]) } else { 0 };
        let this = self;
        Ok(self.transition(si, n, cur, || if si > 0 { this.single(si - 1, nf_prev - 1).ok() } else { None }))
    }

    /// 화질을 정하고, `ctl`이 있으면 진행 프레임 수를 올리며 취소 요청을 확인한다(서버 렌더 작업용).
    pub fn render_with(&self, out: &str, q: &crate::settings::Quality, ctl: Option<&Control>) -> Result<Report> {
        self.render_using(media::device(), out, q, ctl)
    }

    fn render_using(&self, device: media::Device, out: &str, q: &crate::settings::Quality, ctl: Option<&Control>) -> Result<Report> {
        let mut tracks = Vec::new();
        for a in &self.doc.audio {
            let src = &self.doc.sources[&a.source];
            let path = crate::media::resolve_source(&src.path, &self.base)?.to_string_lossy().to_string();
            let from = a.in_.unwrap_or(0.0);
            let to = a.out.unwrap_or(crate::media::probe_duration(&path)?);
            tracks.push(media::AudioInput { path, from, to, at: a.at.unwrap_or(0.0), volume: a.volume.unwrap_or(1.0), fade_in: a.fade_in.unwrap_or(0.0), fade_out: a.fade_out.unwrap_or(0.0) });
        }
        let cancelled = || ctl.is_some_and(|c| c.cancel.load(std::sync::atomic::Ordering::Relaxed));
        let (device, fallback_reason, timings) = match self.render_on(&device, out, q, &tracks, ctl) {
            Ok(t) => (device, None, t),
            Err(Failure::Encoder(e)) if device != media::Device::Cpu && !cancelled() => {
                let why = format!("{e:#}");
                eprintln!("GPU 인코드 실패 — CPU로 처음부터 다시 렌더한다: {why}");
                media::forget_device();
                if let Some(c) = ctl {
                    c.done.store(0, std::sync::atomic::Ordering::Relaxed);
                }
                let t = self.render_on(&media::Device::Cpu, out, q, &tracks, ctl).map_err(|f| match f {
                    Failure::Encoder(e) | Failure::Other(e) => e,
                })?;
                (media::Device::Cpu, Some(why), t)
            }
            Err(Failure::Encoder(e) | Failure::Other(e)) => return Err(e),
        };
        Ok(Report { device, fallback_reason, timings })
    }

    /// 정한 장치로 처음부터 끝까지 한 번 렌더한다.
    fn render_on(&self, device: &media::Device, out: &str, q: &crate::settings::Quality, tracks: &[media::AudioInput], ctl: Option<&Control>) -> std::result::Result<Timings, Failure> {
        let total = self.doc.total_frames();
        let mut t = Timings::default();
        let mut enc = media::spawn_encoder(device, out, self.doc.width, self.doc.height, self.doc.fps, tracks, total as f64 / self.doc.fps as f64, q).map_err(Failure::Encoder)?;
        let mut prev: Option<Pixmap> = None;
        let mut done = 0u32;
        for si in 0..self.doc.scenes.len() {
            let s = &self.doc.scenes[si];
            let nf = self.doc.scene_frames(s);
            let mut dec = match s.background.as_ref().and_then(|b| b.clip.as_ref()) {
                Some(c) => Some(self.clip_player(c, nf, 0)?),
                None => None,
            };
            let mut last = None;
            for n in 0..nf {
                let t0 = Instant::now();
                let f = dec.as_mut().map(|d| d.next()).transpose()?;
                let t1 = Instant::now();
                let cur = self.scene_frame(si, n, f.as_deref());
                let pv = prev.take();
                let out_f = self.transition(si, n, cur, || pv.clone());
                prev = pv;
                let t2 = Instant::now();
                enc.write(out_f.data()).map_err(Failure::Encoder)?;
                t.decode += t1 - t0;
                t.draw += t2 - t1;
                t.encode += t2.elapsed();
                last = Some(out_f);
                done += 1;
                if let Some(c) = ctl {
                    c.done.store(done, std::sync::atomic::Ordering::Relaxed);
                    if c.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        return Err(anyhow::anyhow!("취소됨").into());
                    }
                } else if done % 30 == 0 {
                    eprintln!("프레임 {done}/{total}");
                }
            }
            prev = last;
        }
        let t0 = Instant::now();
        enc.finish().map_err(Failure::Encoder)?;
        t.encode += t0.elapsed();
        Ok(t)
    }
}

fn grade(px: &mut [u8], w: usize, h: usize, g: &Grade) {
    let c = g.contrast.unwrap_or(1.0);
    let s = g.saturation.unwrap_or(1.0);
    let v = g.vignette.unwrap_or(0.0);
    if c == 1.0 && s == 1.0 && v == 0.0 {
        return;
    }
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let maxd = (cx * cx + cy * cy).sqrt();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(16);
    let rows = h.div_ceil(threads);
    std::thread::scope(|sc| {
        for (ci, chunk) in px.chunks_mut(rows * w * 4).enumerate() {
            sc.spawn(move || {
                for (ry, row) in chunk.chunks_mut(w * 4).enumerate() {
                    let y = ci * rows + ry;
                    for x in 0..w {
                        let i = x * 4;
                        let (mut r, mut gg, mut b) = (row[i] as f32, row[i + 1] as f32, row[i + 2] as f32);
                        let l = 0.2126 * r + 0.7152 * gg + 0.0722 * b;
                        r = (l + (r - l) * s - 128.0) * c + 128.0;
                        gg = (l + (gg - l) * s - 128.0) * c + 128.0;
                        b = (l + (b - l) * s - 128.0) * c + 128.0;
                        if v > 0.0 {
                            let d = (((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt() / maxd).powi(2);
                            let k = 1.0 - v * d;
                            r *= k;
                            gg *= k;
                            b *= k;
                        }
                        row[i] = r.clamp(0.0, 255.0) as u8;
                        row[i + 1] = gg.clamp(0.0, 255.0) as u8;
                        row[i + 2] = b.clamp(0.0, 255.0) as u8;
                    }
                }
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn renderer() -> Renderer {
        let doc = VideoDoc::parse(r##"{"version":1,"fps":30,"width":320,"height":568,"scenes":[{"id":"s1","seconds":1,"background":{"color":"#336699"}}]}"##).unwrap();
        Renderer::new(doc, std::path::Path::new(".")).unwrap()
    }

    #[test]
    fn gpu가_죽으면_cpu로_다시_돌지만_취소는_다시_돌지_않는다() {
        let dir = std::env::temp_dir().join(format!("video-render-fallback-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dead = media::Device::Gpu("/bin/false".into());
        let q = crate::settings::Quality::default();

        let out = dir.join("a.mp4");
        let r = renderer().render_using(dead.clone(), &out.to_string_lossy(), &q, None).unwrap();
        assert_eq!(r.device, media::Device::Cpu);
        assert!(r.fallback_reason.is_some());
        assert!(out.is_file());

        let out = dir.join("b.mp4");
        let ctl = Control::default();
        ctl.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(renderer().render_using(dead, &out.to_string_lossy(), &q, Some(&ctl)).is_err());
        assert!(!out.exists(), "취소한 렌더가 CPU로 다시 돌았다");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
