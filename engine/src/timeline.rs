//! 타임라인 요약과 시각별 요소 위치 — 편집기 화면이 읽는다. 입력은 박자까지 풀린 문서다.
//!
//! 요소 주소(`id`)는 `<장면 id>/<요소 id>`이고 문서의 id에서 오므로 문서를 고쳐도(순서·시각·내용) 바뀌지 않는다.
use crate::doc::*;
use crate::resolve::BeatReport;
use serde_json::{json, Value};

/// 장면 시작 시각(초)과 길이(프레임 반올림 규칙 그대로).
fn scene_spans(doc: &VideoDoc) -> Vec<(f64, f64)> {
    let fps = doc.fps as f64;
    let mut acc = 0u32;
    doc.scenes
        .iter()
        .map(|s| {
            let n = doc.scene_frames(s);
            let span = (acc as f64 / fps, (acc + n) as f64 / fps);
            acc += n;
            span
        })
        .collect()
}

/// 요소가 보이는 구간(타임라인 초).
fn visible_span(e: &Element, start: f64, end: f64) -> (f64, f64) {
    let from = start + e.visible.as_ref().and_then(|v| v.from_seconds).unwrap_or(0.0);
    let to = match e.visible.as_ref().and_then(|v| v.seconds) {
        Some(d) => (from + d).min(end),
        None => end,
    };
    (from.min(end), to)
}

fn r3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// 줄별 요소 목록. 줄은 `scenes`(장면·배경 클립) · `elements/<n>`(장면 안 n번째 요소, 겹치지 않게 같은 순번끼리) · `effects` · `audio/<n>`(소리 트랙).
pub fn timeline(doc: &VideoDoc, beats: &BeatReport) -> Value {
    let spans = scene_spans(doc);
    let total = spans.last().map_or(0.0, |s| s.1);
    let mut scene_items = vec![];
    let mut el_lanes: Vec<Vec<Value>> = vec![];
    let mut effect_items = vec![];
    for (si, s) in doc.scenes.iter().enumerate() {
        let (start, end) = spans[si];
        let clip = s.background.as_ref().and_then(|b| b.clip.as_ref());
        scene_items.push(json!({
            "id": s.id, "kind": "scene", "start": r3(start), "end": r3(end),
            "transition": s.transition.as_ref().map(|t| json!({"kind": t.kind, "seconds": t.seconds})),
            "clip": clip.map(|c| json!({"source": c.source, "in": r3(c.in_), "out": c.out.map(r3), "speed": c.speed.unwrap_or(1.0), "speeds": c.speeds.iter().map(|k| json!({"from": k.from, "speed": k.speed})).collect::<Vec<_>>()})),
            "untilBeat": s.until_beat,
        }));
        for (ei, e) in s.elements.iter().enumerate() {
            let (from, to) = visible_span(e, start, end);
            if el_lanes.len() <= ei {
                el_lanes.resize(ei + 1, vec![]);
            }
            el_lanes[ei].push(json!({
                "id": format!("{}/{}", s.id, e.id), "scene": s.id, "element": e.id, "kind": e.kind,
                "start": r3(from), "end": r3(to), "text": e.value,
                "box": {"x": e.bx.x, "y": e.bx.y, "w": e.bx.w, "h": e.bx.h},
                "motion": e.motion.as_ref().map(|m| m.preset.clone()),
            }));
        }
        for (xi, ef) in s.effects.iter().enumerate() {
            let at = start + ef.at_seconds.unwrap_or(0.0);
            let dur = ef.frames.map_or(0.0, |f| f as f64 / doc.fps as f64);
            effect_items.push(json!({"id": format!("{}/effect-{}", s.id, xi), "scene": s.id, "kind": ef.kind, "start": r3(at), "end": r3((at + dur).min(end)), "atBeat": ef.at_beat}));
        }
    }
    let mut lanes = vec![json!({"id": "scenes", "label": "장면", "items": scene_items})];
    for (i, items) in el_lanes.into_iter().enumerate() {
        lanes.push(json!({"id": format!("elements/{i}"), "label": format!("요소 {}", i + 1), "items": items}));
    }
    if !effect_items.is_empty() {
        lanes.push(json!({"id": "effects", "label": "효과", "items": effect_items}));
    }
    for (ti, a) in doc.audio.iter().enumerate() {
        let at = a.at.unwrap_or(0.0);
        let len = a.out.map(|o| o - a.in_.unwrap_or(0.0));
        lanes.push(json!({"id": format!("audio/{ti}"), "label": format!("소리 {}", ti + 1), "items": [{
            "id": format!("audio/{ti}"), "kind": "audio", "source": a.source, "start": r3(at), "end": len.map(|l| r3((at + l).min(total))),
            "in": a.in_, "out": a.out, "volume": a.volume.unwrap_or(1.0)}]}));
    }
    json!({
        "fps": doc.fps, "width": doc.width, "height": doc.height, "seconds": r3(total), "frames": doc.total_frames(),
        "beats": {"source": beats.source, "bpm": beats.bpm, "confidence": beats.confidence, "times": beats.times},
        "lanes": lanes,
    })
}

/// 시각 `at`(초)에 보이는 요소별 화면 위치·크기 — 미리보기에서 눌러 고르게 한다. 위에 그려지는 요소(나중 요소)가 뒤에 온다.
///
/// `x`·`y`·`w`·`h`는 그 시각에 **실제 그려진 자리**(모션의 이동·배율, 글자의 실제 폭·높이, 가림막 등장의 열린 폭 반영 — 렌더와 같은
/// 계산 `Renderer::element_rect`)이고, `box`는 문서의 원래 박스다. 아직 아무것도 안 그려졌으면(`drawn: false`) `x…h`는 `box`와 같다.
/// 서체를 못 읽으면(`base` 기준) 모든 요소가 `drawn: false`·`box` 값으로 나온다.
pub fn elements_at(doc: &VideoDoc, base: &std::path::Path, at: f64) -> Value {
    let spans = scene_spans(doc);
    let fps = doc.fps as f64;
    let frame = (at * fps).round();
    let t = frame / fps;
    let layout = crate::render::Renderer::for_layout(doc.clone(), base).ok();
    let mut out = vec![];
    let mut scene_id = Value::Null;
    for (si, s) in doc.scenes.iter().enumerate() {
        let (start, end) = spans[si];
        if t < start - 1e-9 || t >= end - 1e-9 {
            continue;
        }
        scene_id = json!(s.id);
        for e in &s.elements {
            let (from, to) = visible_span(e, start, end);
            if t + 1e-9 < from || t >= to - 1e-9 {
                continue;
            }
            let local_from = e.visible.as_ref().and_then(|v| v.from_seconds).unwrap_or(0.0);
            let rect = layout.as_ref().and_then(|r| r.element_rect(e, t - start, local_from));
            let (x, y, w, h) = rect.map_or((e.bx.x, e.bx.y, e.bx.w, e.bx.h), |(x, y, w, h)| (x, y, w, h));
            let r1 = |v: f32| (v as f64 * 10.0).round() / 10.0;
            out.push(json!({
                "id": format!("{}/{}", s.id, e.id), "scene": s.id, "element": e.id, "kind": e.kind, "text": e.value,
                "x": r1(x), "y": r1(y), "w": r1(w), "h": r1(h), "drawn": rect.is_some(),
                "box": {"x": e.bx.x, "y": e.bx.y, "w": e.bx.w, "h": e.bx.h},
            }));
        }
    }
    json!({"at": r3(t), "frame": frame as u32, "scene": scene_id, "width": doc.width, "height": doc.height, "elements": out})
}
