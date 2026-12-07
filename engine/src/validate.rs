//! 렌더 전 의미 검증 — 문제를 모아 한 번에 돌려준다.
use crate::doc::*;
use crate::media;
use ab_glyph::{Font, FontRef};
use std::collections::HashSet;
use std::path::Path;

pub struct Problem {
    pub path: String,
    pub message: String,
}

fn add(v: &mut Vec<Problem>, path: String, message: String) {
    v.push(Problem { path, message });
}

/// base: 문서 안 상대 경로를 푸는 기준 폴더.
pub fn validate(doc: &VideoDoc, base: &Path) -> Vec<Problem> {
    let mut p = Vec::new();
    if doc.version != 1 {
        add(&mut p, "version".into(), format!("지원하는 버전은 1이다(받은 값 {})", doc.version));
    }
    if doc.fps == 0 || doc.fps > 120 {
        add(&mut p, "fps".into(), "fps는 1~120".into());
    }
    if doc.width == 0 || doc.height == 0 || doc.width % 2 != 0 || doc.height % 2 != 0 {
        add(&mut p, "width/height".into(), "해상도는 짝수 양의 정수(yuv420p)".into());
    }
    if let Some(m) = &doc.meta {
        if m.title.as_ref().is_some_and(|t| t.chars().count() > 100) {
            add(&mut p, "meta.title".into(), "제목은 100자 이하".into());
        }
        if m.description.as_ref().is_some_and(|t| t.chars().count() > 5000) {
            add(&mut p, "meta.description".into(), "설명은 5000자 이하".into());
        }
    }
    if doc.scenes.is_empty() {
        add(&mut p, "scenes".into(), "장면이 하나 이상 필요하다".into());
    }
    // 서체 로드 + 글리프 검사
    let mut fonts: std::collections::HashMap<String, Vec<u8>> = Default::default();
    for (k, f) in &doc.theme.font {
        match media::read_font(&media::locate(base, f)) {
            Ok(b) if FontRef::try_from_slice(&b).is_ok() => {
                fonts.insert(k.clone(), b);
            }
            Ok(_) => add(&mut p, format!("theme.font.{k}"), format!("서체를 읽을 수 없다: {f}")),
            Err(_) => add(&mut p, format!("theme.font.{k}"), format!("서체 파일이 없다: {f}")),
        }
    }
    let mut durations: std::collections::HashMap<String, f64> = Default::default();
    for (k, s) in &doc.sources {
        let full = match if s.kind == "image" { media::resolve_image(&s.path, base) } else { media::resolve_source(&s.path, base) } {
            Ok(f) => f,
            Err(e) => {
                add(&mut p, format!("sources.{k}.path"), format!("소재를 가져오지 못했다: {e}"));
                continue;
            }
        };
        if !full.exists() {
            add(&mut p, format!("sources.{k}.path"), format!("소재 파일이 없다: {}", s.path));
        } else if s.kind == "video" || s.kind == "audio" {
            match media::probe_duration(&full.to_string_lossy()) {
                Ok(d) => {
                    durations.insert(k.clone(), d);
                }
                Err(e) => add(&mut p, format!("sources.{k}"), format!("소재를 읽을 수 없다: {e}")),
            }
        }
    }
    for (ai, a) in doc.audio.iter().enumerate() {
        let ap = format!("audio[{ai}]");
        match doc.sources.get(&a.source) {
            None => add(&mut p, format!("{ap}.source"), format!("sources에 없다: {}", a.source)),
            Some(src) if src.kind != "video" && src.kind != "audio" => add(&mut p, format!("{ap}.source"), "소리 트랙은 video(원음)·audio 소재만 쓴다".into()),
            Some(src) => {
                if let Ok(full) = media::resolve_source(&src.path, base) {
                    if full.exists() && !media::has_audio(&full.to_string_lossy()) {
                        add(&mut p, format!("{ap}.source"), format!("소재에 오디오 스트림이 없다: {}", src.path));
                    }
                }
                let from = a.in_.unwrap_or(0.0);
                let to = a.out.unwrap_or_else(|| durations.get(&a.source).copied().unwrap_or(from + 1.0));
                if from < 0.0 || to <= from {
                    add(&mut p, format!("{ap}.in/out"), "0 ≤ in < out 이어야 한다".into());
                }
                if let Some(d) = durations.get(&a.source) {
                    if to > *d + 0.05 {
                        add(&mut p, format!("{ap}.out"), format!("소재 길이({d:.2}초)를 넘는다: {to}"));
                    }
                }
                if a.at.unwrap_or(0.0) < 0.0 {
                    add(&mut p, format!("{ap}.at"), "0 이상".into());
                }
                if !(0.0..=4.0).contains(&a.volume.unwrap_or(1.0)) {
                    add(&mut p, format!("{ap}.volume"), "0~4".into());
                }
                if a.fade_in.unwrap_or(0.0) < 0.0 || a.fade_out.unwrap_or(0.0) < 0.0 || a.fade_in.unwrap_or(0.0) + a.fade_out.unwrap_or(0.0) > to - from + 1e-9 {
                    add(&mut p, format!("{ap}.fadeIn/fadeOut"), "0 이상이고 합이 구간 길이를 넘지 않는다".into());
                }
            }
        }
    }
    let mut ids = HashSet::new();
    for (si, s) in doc.scenes.iter().enumerate() {
        let sp = format!("scenes[{si}]");
        if !ids.insert(s.id.clone()) {
            add(&mut p, format!("{sp}.id"), format!("장면 id가 겹친다: {}", s.id));
        }
        if s.seconds.unwrap_or(0.0) <= 0.0 {
            add(&mut p, format!("{sp}.seconds"), "0보다 커야 한다".into());
        }
        if let Some(t) = &s.transition {
            if let Some(sf) = t.softness {
                if t.kind != "wipe" {
                    add(&mut p, format!("{sp}.transition.softness"), "softness는 wipe에만 쓴다".into());
                } else if !(0.0..=1.0).contains(&sf) {
                    add(&mut p, format!("{sp}.transition.softness"), "0~1".into());
                }
            }
            if !["cut", "fade", "flash", "dip", "wipe", "slide", "zoom"].contains(&t.kind.as_str()) {
                add(&mut p, format!("{sp}.transition.kind"), format!("cut|fade|flash|dip|wipe|slide|zoom만 가능: {}", t.kind));
            }
            if let Some(d) = &t.direction {
                if !["left", "right", "up", "down"].contains(&d.as_str()) {
                    add(&mut p, format!("{sp}.transition.direction"), "left|right|up|down".into());
                } else if !["wipe", "slide"].contains(&t.kind.as_str()) {
                    add(&mut p, format!("{sp}.transition.direction"), "direction은 wipe·slide에만 쓴다".into());
                }
            }
            if let Some(c) = &t.color {
                if doc.resolve_color(c).and_then(|x| parse_hex(&x)).is_none() {
                    add(&mut p, format!("{sp}.transition.color"), format!("색을 풀 수 없다: {c}"));
                }
                if !["flash", "dip"].contains(&t.kind.as_str()) {
                    add(&mut p, format!("{sp}.transition.color"), "color는 flash·dip에만 쓴다".into());
                }
            }
            if let Some(i) = t.intensity {
                if !(0.0..=1.0).contains(&i) || t.kind != "flash" {
                    add(&mut p, format!("{sp}.transition.intensity"), "flash 전환에만 쓰고 0~1".into());
                }
            }
            if t.seconds.unwrap_or(0.0) > s.seconds.unwrap_or(0.0) {
                add(&mut p, format!("{sp}.transition.seconds"), "장면 길이보다 길 수 없다".into());
            }
            if si == 0 && t.kind != "cut" {
                add(&mut p, format!("{sp}.transition"), "첫 장면에는 전환을 둘 수 없다(앞 장면이 없다)".into());
            }
        }
        if let Some(bg) = &s.background {
            if let Some(c) = &bg.color {
                if doc.resolve_color(c).and_then(|x| parse_hex(&x)).is_none() {
                    add(&mut p, format!("{sp}.background.color"), format!("색을 풀 수 없다: {c}"));
                }
            }
            if let Some(am) = &bg.ambient {
                let ap = format!("{sp}.background.ambient");
                if am.kind != "drift" {
                    add(&mut p, format!("{ap}.kind"), format!("drift만 가능: {}", am.kind));
                }
                for (n, c) in [("from", Some(&am.from)), ("to", Some(&am.to)), ("glow", am.glow.as_ref())] {
                    if c.is_some_and(|c| doc.resolve_color(c).and_then(|x| parse_hex(&x)).is_none()) {
                        add(&mut p, format!("{ap}.{n}"), format!("색을 풀 수 없다: {}", c.map_or("", |c| c.as_str())));
                    }
                }
                if am.period.is_some_and(|x| x <= 0.0) {
                    add(&mut p, format!("{ap}.period"), "0보다 커야 한다".into());
                }
                if am.glow_opacity.is_some_and(|x| !(0.0..=1.0).contains(&x)) || am.glow_opacity.is_some() && am.glow.is_none() {
                    add(&mut p, format!("{ap}.glowOpacity"), "0~1이고 glow 색과 함께 쓴다".into());
                }
            }
            if let Some(c) = &bg.clip {
                match doc.sources.get(&c.source) {
                    None => add(&mut p, format!("{sp}.background.clip.source"), format!("sources에 없다: {}", c.source)),
                    Some(src) if src.kind != "video" => add(&mut p, format!("{sp}.background.clip.source"), "v1 엔진은 video 소재만 클립으로 쓴다".into()),
                    Some(_) => {
                        let speed = c.speed.unwrap_or(1.0);
                        let secs = s.seconds.unwrap_or(0.0);
                        let mut prev_from = -1.0f64;
                        for (ki, k) in c.speeds.iter().enumerate() {
                            let kp = format!("{sp}.background.clip.speeds[{ki}]");
                            if k.from < 0.0 || (secs > 0.0 && k.from >= secs) {
                                add(&mut p, format!("{kp}.from"), format!("장면 길이({secs}초) 안이어야 한다: {}", k.from));
                            }
                            if k.from <= prev_from {
                                add(&mut p, format!("{kp}.from"), "from은 앞 항목보다 커야 한다(오름차순)".into());
                            }
                            prev_from = k.from;
                            if k.speed < 0.0 || k.speed > 8.0 {
                                add(&mut p, format!("{kp}.speed"), "0 이상 8 이하(0은 정지 프레임)".into());
                            }
                        }
                        // 소재를 쓰는 길이 = 구간별 속도의 적분. 속도 구간이 있으면 out 대신 이것으로 소재 끝을 잰다.
                        let used: f64 = if c.speeds.is_empty() {
                            secs * speed
                        } else {
                            let mut sorted: Vec<(f64, f64)> = c.speeds.iter().map(|k| (k.from.clamp(0.0, secs), k.speed)).collect();
                            sorted.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
                            let (mut t0, mut sp, mut acc) = (0.0, speed, 0.0);
                            for (f, ns) in sorted {
                                acc += (f - t0) * sp;
                                t0 = f;
                                sp = ns;
                            }
                            acc + (secs - t0) * sp
                        };
                        let out = if c.speeds.is_empty() { c.out.unwrap_or(c.in_ + used) } else { c.in_ + used };
                        if out <= c.in_ && c.speeds.is_empty() {
                            add(&mut p, format!("{sp}.background.clip"), "out은 in보다 커야 한다".into());
                        }
                        if let Some(d) = durations.get(&c.source) {
                            if out > *d + 0.05 {
                                add(&mut p, format!("{sp}.background.clip.out"), format!("소재 길이({d:.2}초)를 넘는다: {out}"));
                            }
                        }
                        if speed <= 0.0 || speed > 8.0 {
                            add(&mut p, format!("{sp}.background.clip.speed"), "0 초과 8 이하".into());
                        }
                        if let Some(f) = &c.fit {
                            if f != "cover" && f != "contain" {
                                add(&mut p, format!("{sp}.background.clip.fit"), "cover|contain".into());
                            }
                        }
                    }
                }
            }
        }
        let mut eids = HashSet::new();
        for (ei, e) in s.elements.iter().enumerate() {
            let ep = format!("{sp}.elements[{ei}]");
            if !eids.insert(e.id.clone()) {
                add(&mut p, format!("{ep}.id"), format!("장면 안에서 요소 id가 겹친다: {}", e.id));
            }
            if !["text", "shape", "image", "chart"].contains(&e.kind.as_str()) {
                add(&mut p, format!("{ep}.kind"), format!("text|shape|image|chart만 가능: {}", e.kind));
                continue;
            }
            if e.kind != "text" && (e.count.is_some() || !e.spans.is_empty()) {
                add(&mut p, format!("{ep}.count"), "count·spans는 글자 요소에만 쓴다".into());
            }
            if e.kind != "chart" && e.chart.is_some() {
                add(&mut p, format!("{ep}.chart"), "chart는 chart 요소에만 쓴다".into());
            }
            let b = &e.bx;
            if b.w <= 0.0 || b.h <= 0.0 {
                add(&mut p, format!("{ep}.box"), "w·h는 0보다 커야 한다".into());
            }
            if b.x < 0.0 || b.y < 0.0 || b.x + b.w > doc.width as f32 || b.y + b.h > doc.height as f32 {
                add(&mut p, format!("{ep}.box"), "박스가 화면 밖이다".into());
            }
            if let Some(m) = &e.motion {
                if !["fade-up", "scale-in", "slide-left", "slide-right", "fade", "wipe-in"].contains(&m.preset.as_str()) {
                    add(&mut p, format!("{ep}.motion.preset"), format!("모르는 프리셋: {}", m.preset));
                }
                if let Some(sf) = m.softness {
                    if m.preset != "wipe-in" {
                        add(&mut p, format!("{ep}.motion.softness"), "softness는 wipe-in에만 쓴다".into());
                    } else if !(0.0..=1.0).contains(&sf) {
                        add(&mut p, format!("{ep}.motion.softness"), "0~1".into());
                    }
                }
                if m.stagger.is_some() && e.kind != "text" {
                    add(&mut p, format!("{ep}.motion.stagger"), "stagger는 글자 요소에만 쓴다".into());
                }
            }
            if e.kind != "text" {
                let st = e.style.clone().unwrap_or_default();
                let bad = |c: &str| doc.resolve_color(c).and_then(|x| parse_hex(&x)).is_none();
                if let Some(s) = &st.stroke {
                    if bad(&s.color) {
                        add(&mut p, format!("{ep}.style.stroke.color"), format!("색을 풀 수 없다: {}", s.color));
                    }
                }
                if e.value.is_some() || st.font.is_some() || st.size.is_some() {
                    add(&mut p, format!("{ep}.style"), "shape·image에는 글자 속성(value·font·size)을 쓸 수 없다".into());
                }
                if let Some(sd) = &st.shadow {
                    if e.kind != "shape" || e.shape.as_ref().is_some_and(|x| x.kind == "line") {
                        add(&mut p, format!("{ep}.style.shadow"), "그림자는 글자와 rect·rrect·ellipse 도형에만 쓸 수 있다".into());
                    }
                    if bad(&sd.color) {
                        add(&mut p, format!("{ep}.style.shadow.color"), format!("색을 풀 수 없다: {}", sd.color));
                    }
                }
                if e.kind == "image" {
                    match e.source.as_ref().and_then(|k| doc.sources.get(k).map(|s| (k, s))) {
                        None => add(&mut p, format!("{ep}.source"), "image 요소는 sources에 있는 image 소재를 source로 가리켜야 한다".into()),
                        Some((_, src)) if src.kind != "image" => add(&mut p, format!("{ep}.source"), format!("image 소재가 아니다(kind: {})", src.kind)),
                        _ => {}
                    }
                    if e.shape.is_some() {
                        add(&mut p, format!("{ep}.shape"), "image 요소에는 shape를 쓸 수 없다".into());
                    }
                    if e.fit.as_deref().is_some_and(|f| f != "contain" && f != "cover") {
                        add(&mut p, format!("{ep}.fit"), "contain|cover".into());
                    }
                } else if e.kind == "chart" {
                    if e.source.is_some() || e.fit.is_some() || e.shape.is_some() {
                        add(&mut p, format!("{ep}.chart"), "chart 요소에는 source·fit·shape를 쓸 수 없다".into());
                    }
                    match &e.chart {
                        None => add(&mut p, format!("{ep}.chart"), "chart 요소에는 chart {type, values}가 필요하다".into()),
                        Some(c) => {
                            let cp = format!("{ep}.chart");
                            if c.kind != "line" && c.kind != "bar" {
                                add(&mut p, format!("{cp}.type"), "line|bar".into());
                            }
                            if c.values.is_empty() || c.values.iter().any(|v| !v.is_finite()) {
                                add(&mut p, format!("{cp}.values"), "유한한 숫자가 하나 이상 필요하다".into());
                            }
                            if c.kind == "line" && c.values.len() < 2 {
                                add(&mut p, format!("{cp}.values"), "line은 값이 둘 이상이어야 선이 된다".into());
                            }
                            if let (Some(a), Some(z)) = (c.min, c.max) {
                                if a >= z {
                                    add(&mut p, format!("{cp}.min"), "min은 max보다 작아야 한다".into());
                                }
                            }
                            if c.seconds.is_some_and(|x| x < 0.0) || c.delay.is_some_and(|x| x < 0.0) {
                                add(&mut p, format!("{cp}.seconds"), "seconds·delay는 0 이상".into());
                            }
                            if c.gap.is_some_and(|g| !(0.0..=0.9).contains(&g)) {
                                add(&mut p, format!("{cp}.gap"), "0~0.9".into());
                            }
                            if c.kind == "line" && (c.gap.is_some() || c.radius.is_some() || !c.colors.is_empty()) || c.kind == "bar" && (c.width.is_some() || c.fill.is_some() || c.dot.is_some()) {
                                add(&mut p, format!("{cp}.type"), "line에는 width·fill·dot, bar에는 colors·gap·radius만 쓴다".into());
                            }
                            if !c.colors.is_empty() && c.colors.len() != c.values.len() {
                                add(&mut p, format!("{cp}.colors"), "colors는 값과 같은 개수여야 한다".into());
                            }
                            for (n, col) in c.color.iter().map(|x| ("color".to_string(), x)).chain(c.fill.iter().map(|x| ("fill".to_string(), x))).chain(c.colors.iter().enumerate().map(|(i, x)| (format!("colors[{i}]"), x))) {
                                if bad(col) {
                                    add(&mut p, format!("{cp}.{n}"), format!("색을 풀 수 없다: {col}"));
                                }
                            }
                        }
                    }
                } else {
                    if e.source.is_some() || e.fit.is_some() {
                        add(&mut p, format!("{ep}.source"), "shape 요소에는 source·fit을 쓸 수 없다".into());
                    }
                    match &e.shape {
                        None => add(&mut p, format!("{ep}.shape"), "shape 요소에는 shape {type, fill|gradient}가 필요하다".into()),
                        Some(sh) => {
                            if !["rect", "rrect", "ellipse", "line"].contains(&sh.kind.as_str()) {
                                add(&mut p, format!("{ep}.shape.type"), "rect|rrect|ellipse|line".into());
                            }
                            if sh.kind == "line" {
                                if st.stroke.is_none() {
                                    add(&mut p, format!("{ep}.style.stroke"), "line은 style.stroke {color,width}로 그린다".into());
                                }
                            } else if sh.fill.is_none() && sh.gradient.is_none() && st.stroke.is_none() {
                                add(&mut p, format!("{ep}.shape"), "fill·gradient·style.stroke 중 하나는 있어야 보인다".into());
                            }
                            if sh.radius.is_some() && sh.kind != "rrect" || sh.radius.is_some_and(|r| r < 0.0) {
                                add(&mut p, format!("{ep}.shape.radius"), "radius는 rrect에만, 0 이상".into());
                            }
                            for (n, c) in [("fill", sh.fill.as_deref()), ("gradient.from", sh.gradient.as_ref().map(|g| g.from.as_str())), ("gradient.to", sh.gradient.as_ref().map(|g| g.to.as_str()))] {
                                if c.is_some_and(bad) {
                                    add(&mut p, format!("{ep}.shape.{n}"), format!("색을 풀 수 없다: {}", c.unwrap_or("")));
                                }
                            }
                        }
                    }
                }
                continue;
            }
            if e.shape.is_some() || e.fit.is_some() {
                add(&mut p, format!("{ep}.shape"), "text 요소에는 shape·fit을 쓸 수 없다".into());
            }
            if let Some(c) = &e.count {
                if e.value.as_ref().is_none_or(|v| !v.chars().any(|c| c.is_ascii_digit())) {
                    add(&mut p, format!("{ep}.count"), "count는 value 안에 숫자(0~9)가 있어야 쓸 수 있다".into());
                }
                if c.seconds.is_some_and(|x| x <= 0.0) || c.delay.is_some_and(|x| x < 0.0) || c.from.is_some_and(|x| !x.is_finite()) {
                    add(&mut p, format!("{ep}.count"), "seconds는 0 초과, delay는 0 이상, from은 숫자".into());
                }
            }
            for (si2, sp2) in e.spans.iter().enumerate() {
                let spp = format!("{ep}.spans[{si2}]");
                if sp2.text.is_empty() || e.value.as_ref().is_none_or(|v| !v.contains(&sp2.text)) {
                    add(&mut p, format!("{spp}.text"), format!("value 안에 없는 글자 구간이다: {}", sp2.text));
                }
                if sp2.color.is_none() && sp2.weight.is_none() {
                    add(&mut p, format!("{spp}"), "color나 weight 중 하나는 있어야 한다".into());
                }
                if sp2.color.as_ref().is_some_and(|c| doc.resolve_color(c).and_then(|x| parse_hex(&x)).is_none()) {
                    add(&mut p, format!("{spp}.color"), format!("색을 풀 수 없다: {}", sp2.color.as_deref().unwrap_or("")));
                }
                if sp2.weight.is_some_and(|w| !(100..=900).contains(&w)) {
                    add(&mut p, format!("{spp}.weight"), "100~900".into());
                }
            }
            let st = e.style.clone().unwrap_or_default();
            if let Some(c) = &st.color {
                if doc.resolve_color(c).and_then(|x| parse_hex(&x)).is_none() {
                    add(&mut p, format!("{ep}.style.color"), format!("색을 풀 수 없다: {c}"));
                }
            }
            let fk = st.font.clone().unwrap_or_else(|| "display".into());
            match (e.value.as_ref(), fonts.get(&fk)) {
                (None, _) => add(&mut p, format!("{ep}.value"), "text 요소에는 value가 필요하다".into()),
                (_, None) => add(&mut p, format!("{ep}.style.font"), format!("theme.font에 없다: {fk}")),
                (Some(v), Some(bytes)) => {
                    let f = FontRef::try_from_slice(bytes).unwrap();
                    let miss: String = v.chars().filter(|c| !c.is_whitespace() && f.glyph_id(*c).0 == 0).collect();
                    if !miss.is_empty() {
                        add(&mut p, format!("{ep}.value"), format!("서체에 글리프가 없다: {miss}"));
                    }
                }
            }
        }
        for (xi, ef) in s.effects.iter().enumerate() {
            if !["shake", "flash"].contains(&ef.kind.as_str()) {
                add(&mut p, format!("{sp}.effects[{xi}].kind"), format!("shake|flash만 가능: {}", ef.kind));
            }
            if ef.color.as_ref().is_some_and(|c| doc.resolve_color(c).and_then(|x| parse_hex(&x)).is_none()) || (ef.color.is_some() || ef.intensity.is_some()) && ef.kind != "flash" {
                add(&mut p, format!("{sp}.effects[{xi}].color"), "color·intensity는 flash에만 쓰고 색은 풀 수 있어야 한다".into());
            }
            if ef.intensity.is_some_and(|i| !(0.0..=1.0).contains(&i)) {
                add(&mut p, format!("{sp}.effects[{xi}].intensity"), "0~1".into());
            }
            if ef.at_seconds.unwrap_or(0.0) > s.seconds.unwrap_or(0.0) {
                add(&mut p, format!("{sp}.effects[{xi}].atSeconds"), "장면 길이를 넘는다".into());
            }
        }
    }
    p
}
