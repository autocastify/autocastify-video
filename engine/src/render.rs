//! 합성기 — 프레임 하나를 RGBA로 그린다(CPU 뒷단). 같은 문서·소재면 같은 프레임.
use crate::doc::*;
use crate::media::{self, Decoder};
use ab_glyph::{Font, FontArc, FontVec, OutlineCurve, VariableFont};
use anyhow::{Context, Result};
use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use tiny_skia::{Color, FillRule, FilterQuality, LineJoin, Paint, Path, PathBuilder, Pixmap, PixmapPaint, PixmapRef, Rect, Transform};
use tiny_skia::Stroke as SkStroke;

/// 렌더 진행·취소 손잡이 — 서버 작업이 진행 프레임을 읽고 취소를 건다.
#[derive(Default)]
pub struct Control {
    pub done: std::sync::atomic::AtomicU32,
    pub cancel: std::sync::atomic::AtomicBool,
}

pub struct Renderer {
    pub doc: VideoDoc,
    base: PathBuf,
    /// (서체 이름, 굵기) → 서체. 가변 서체는 문서가 쓰는 굵기마다 한 벌씩 만든다.
    fonts: HashMap<(String, u32), FontArc>,
}

fn ease_out(p: f32) -> f32 {
    1.0 - (1.0 - p.clamp(0.0, 1.0)).powi(3)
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

/// 박스 너비에 맞춰 줄바꿈(공백 우선, 긴 낱말은 글자 단위).
fn wrap(font: &FontArc, text: &str, size: f32, width: f32) -> Vec<String> {
    let mut lines = vec![];
    for para in text.split('\n') {
        let mut cur = String::new();
        let mut cw = 0.0;
        for word in para.split(' ') {
            let ww: f32 = word.chars().map(|c| advance(font, c, size)).sum();
            let sp = if cur.is_empty() { 0.0 } else { advance(font, ' ', size) };
            if !cur.is_empty() && cw + sp + ww > width {
                lines.push(std::mem::take(&mut cur));
                cw = 0.0;
            }
            if ww > width {
                for c in word.chars() {
                    let a = advance(font, c, size);
                    if cw + a > width && !cur.is_empty() {
                        lines.push(std::mem::take(&mut cur));
                        cw = 0.0;
                    }
                    cur.push(c);
                    cw += a;
                }
            } else {
                if !cur.is_empty() {
                    cur.push(' ');
                    cw += sp;
                }
                cur.push_str(word);
                cw += ww;
            }
        }
        lines.push(cur);
    }
    lines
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

impl Renderer {
    pub fn new(doc: VideoDoc, base: &std::path::Path) -> Result<Renderer> {
        let mut fonts = HashMap::new();
        let mut used: std::collections::BTreeSet<(String, u32)> = Default::default();
        for sc in &doc.scenes {
            for e in &sc.elements {
                if let Some(st) = &e.style {
                    used.insert((st.font.clone().unwrap_or_else(|| "display".into()), st.weight.unwrap_or(400)));
                }
            }
        }
        for (k, f) in &doc.theme.font {
            let bytes = crate::media::read_font(&base.join(f)).with_context(|| format!("서체 {f}"))?;
            for (_, w) in used.iter().filter(|(uk, _)| uk == k) {
                let mut font = FontVec::try_from_vec(bytes.clone()).context("서체 해석")?;
                // 가변 서체(wght 축)면 굵기를 맞춘다. 고정 굵기 서체면 무시된다.
                let _ = font.set_variation(b"wght", *w as f32);
                fonts.insert((k.clone(), *w), FontArc::new(font));
            }
        }
        Ok(Renderer { doc, base: base.to_path_buf(), fonts })
    }

    fn clip_decoder(&self, c: &Clip, start_frame: u32) -> Result<Decoder> {
        let speed = c.speed.unwrap_or(1.0);
        let src = &self.doc.sources[&c.source];
        let f = c.focus.as_ref().map(|f| (f.x, f.y)).unwrap_or((0.5, 0.5));
        let start = c.in_ + start_frame as f64 * speed / self.doc.fps as f64;
        Decoder::open(&crate::media::resolve_source(&src.path, &self.base)?.to_string_lossy(), start, speed, self.doc.fps, self.doc.width, self.doc.height, c.fit.as_deref() != Some("contain"), f)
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
        let (mut sx, mut sy, mut shake_amp) = (0.0f32, 0.0f32, 0.0f32);
        for ef in &scene.effects {
            let start = (ef.at_seconds.unwrap_or(0.0) * fps).round() as u32;
            let len = ef.frames.unwrap_or(if ef.kind == "flash" { 6 } else { 4 });
            if n >= start && n < start + len {
                let k = (n - start) as f32;
                match ef.kind.as_str() {
                    "flash" => flash = flash.max((1.0 - k / len as f32) * 0.9),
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
            p.set_color_rgba8(255, 255, 255, (flash * 255.0) as u8);
            pm.fill_rect(Rect::from_xywh(0.0, 0.0, w as f32, h as f32).unwrap(), &p, Transform::identity(), None);
        }
        pm
    }

    fn draw_element(&self, pm: &mut Pixmap, e: &Element, t: f64) {
        let st = e.style.clone().unwrap_or_default();
        let font = &self.fonts[&(st.font.clone().unwrap_or_else(|| "display".into()), st.weight.unwrap_or(400))];
        let size = st.size.unwrap_or(64.0);
        let from = e.visible.as_ref().and_then(|v| v.from_seconds).unwrap_or(0.0);
        if t < from {
            return;
        }
        if let Some(d) = e.visible.as_ref().and_then(|v| v.seconds) {
            if t >= from + d {
                return;
            }
        }
        let text = e.value.clone().unwrap_or_default();
        let lines = wrap(font, &text, size, e.bx.w);
        let lh = size * st.line_height.unwrap_or(1.25);
        let ascent = font.ascent_unscaled() * size / font.units_per_em().unwrap_or(1000.0);
        let opacity = st.opacity.unwrap_or(1.0);
        let stroke_w = st.stroke.as_ref().map_or(0.0, |s| s.width);
        // 글리프 목록 만들기: (path, 위치, 진행도)
        struct G {
            path: Path,
            cx: f32,
            cy: f32,
            x: f32,
            y: f32,
            e: f32,
        }
        let mut gl: Vec<G> = vec![];
        let mut idx = 0usize;
        for (li, line) in lines.iter().enumerate() {
            let lw: f32 = line.chars().map(|c| advance(font, c, size)).sum();
            let mut x = match st.align.as_deref() {
                Some("center") => e.bx.x + (e.bx.w - lw) / 2.0,
                Some("right") => e.bx.x + e.bx.w - lw,
                _ => e.bx.x,
            };
            let y = e.bx.y + ascent + li as f32 * lh;
            for ch in line.chars() {
                let a = advance(font, ch, size);
                let (delay, dur, per_char) = e.motion.as_ref().map_or((0.0, 0.0, false), |m| (m.delay.unwrap_or(0.0), m.duration.unwrap_or(0.5), m.stagger.as_deref() == Some("char")));
                let d = delay + if per_char { idx as f64 * 0.04 } else { 0.0 };
                let prog = if e.motion.is_none() { 1.0 } else { ease_out(((t - from - d) / dur.max(1e-3)) as f32) };
                if !ch.is_whitespace() {
                    if let Some(path) = glyph_path(font, ch, size) {
                        gl.push(G { path, cx: a / 2.0, cy: -size * 0.35, x, y, e: prog });
                    }
                }
                x += a;
                idx += 1;
            }
        }
        let preset = e.motion.as_ref().map(|m| m.preset.as_str()).unwrap_or("");
        let xf = |g: &G, ox: f32, oy: f32, org: (f32, f32)| {
            let (mut dx, mut dy, mut sc) = (0.0, 0.0, 1.0);
            match preset {
                "fade-up" => dy = (1.0 - g.e) * 40.0,
                "scale-in" => sc = 0.6 + 0.4 * g.e,
                "slide-left" => dx = (1.0 - g.e) * 160.0,
                "slide-right" => dx = -(1.0 - g.e) * 160.0,
                _ => {}
            }
            Transform::from_translate(-g.cx, -g.cy).post_scale(sc, sc).post_translate(g.cx + g.x + dx + ox - org.0, g.cy + g.y + dy + oy - org.1)
        };
        // 그림자: 박스 주변 레이어에 그려 흐린 뒤 합성
        if let Some(sh) = &st.shadow {
            let blur = sh.blur.unwrap_or(0.0);
            let m = (blur * 2.0 + stroke_w * 2.0 + size).ceil();
            let org = (e.bx.x - m, e.bx.y - m);
            let lw = (e.bx.w + 2.0 * m).ceil() as u32;
            let lhh = (lines.len() as f32 * lh + 2.0 * m + size).ceil() as u32;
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
            p.set_color(color(&self.doc, st.color.as_deref().unwrap_or("#ffffff"), g.e * opacity));
            p.anti_alias = true;
            pm.fill_path(&g.path, &p, FillRule::Winding, tr, None);
        }
    }

    /// 전환(장면 시작부) 적용.
    fn transition(&self, si: usize, n: u32, cur: Pixmap, prev: impl FnOnce() -> Option<Pixmap>) -> Pixmap {
        let sc = &self.doc.scenes[si];
        let Some(tr) = &sc.transition else { return cur };
        let tf = (tr.seconds.unwrap_or(0.0) * self.doc.fps as f64).round() as u32;
        if tr.kind == "cut" || tf == 0 || n >= tf {
            return cur;
        }
        let a = (n as f32 + 1.0) / (tf as f32 + 1.0);
        let mut out = cur;
        if tr.kind == "fade" {
            if let Some(pv) = prev() {
                let d = out.data_mut();
                for (o, p) in d.iter_mut().zip(pv.data()) {
                    *o = (*p as f32 * (1.0 - a) + *o as f32 * a).round() as u8;
                }
            }
        } else {
            let mut p = Paint::default();
            p.set_color_rgba8(255, 255, 255, ((1.0 - a) * 255.0) as u8);
            out.fill_rect(Rect::from_xywh(0.0, 0.0, self.doc.width as f32, self.doc.height as f32).unwrap(), &p, Transform::identity(), None);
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
                let mut d = self.clip_decoder(c, n)?;
                let f = d.next().to_vec();
                self.scene_frame(si, n, Some(&f))
            }
            None => self.scene_frame(si, n, None),
        };
        let nf_prev = if si > 0 { self.doc.scene_frames(&self.doc.scenes[si - 1]) } else { 0 };
        let this = self;
        Ok(self.transition(si, n, cur, || if si > 0 { this.single(si - 1, nf_prev - 1).ok() } else { None }))
    }

    /// 화질을 정하고, `ctl`이 있으면 진행 프레임 수를 올리며 취소 요청을 확인한다(서버 렌더 작업용).
    pub fn render_with(&self, out: &str, q: &crate::settings::Quality, ctl: Option<&Control>) -> Result<()> {
        let total = self.doc.total_frames();
        let mut tracks = Vec::new();
        for a in &self.doc.audio {
            let src = &self.doc.sources[&a.source];
            let path = crate::media::resolve_source(&src.path, &self.base)?.to_string_lossy().to_string();
            let from = a.in_.unwrap_or(0.0);
            let to = a.out.unwrap_or(crate::media::probe_duration(&path)?);
            tracks.push(media::AudioInput { path, from, to, at: a.at.unwrap_or(0.0), volume: a.volume.unwrap_or(1.0), fade_in: a.fade_in.unwrap_or(0.0), fade_out: a.fade_out.unwrap_or(0.0) });
        }
        let mut enc = media::spawn_encoder(out, self.doc.width, self.doc.height, self.doc.fps, &tracks, total as f64 / self.doc.fps as f64, q)?;
        let mut si_in = enc.stdin.take().unwrap();
        let mut prev: Option<Pixmap> = None;
        let mut done = 0u32;
        for si in 0..self.doc.scenes.len() {
            let s = &self.doc.scenes[si];
            let nf = self.doc.scene_frames(s);
            let mut dec = match s.background.as_ref().and_then(|b| b.clip.as_ref()) {
                Some(c) => Some(self.clip_decoder(c, 0)?),
                None => None,
            };
            let mut last = None;
            for n in 0..nf {
                let cur = match dec.as_mut() {
                    Some(d) => {
                        let f = d.next().to_vec();
                        self.scene_frame(si, n, Some(&f))
                    }
                    None => self.scene_frame(si, n, None),
                };
                let pv = prev.take();
                let out_f = self.transition(si, n, cur, || pv.clone());
                prev = pv;
                si_in.write_all(out_f.data())?;
                last = Some(out_f);
                done += 1;
                if let Some(c) = ctl {
                    c.done.store(done, std::sync::atomic::Ordering::Relaxed);
                    if c.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                        drop(si_in);
                        let _ = enc.kill();
                        let _ = enc.wait();
                        anyhow::bail!("취소됨");
                    }
                } else if done % 30 == 0 {
                    eprintln!("프레임 {done}/{total}");
                }
            }
            prev = last;
        }
        drop(si_in);
        let st = enc.wait()?;
        anyhow::ensure!(st.success(), "ffmpeg 인코드가 실패했다");
        Ok(())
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
