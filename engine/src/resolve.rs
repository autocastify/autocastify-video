//! 박자 해석 — 문서 속 박자 참조(`untilBeat`·`onBeat`·`fromBeat`·`atBeat`·`clip.sync`)를 실제 초·프레임으로 풀어
//! 렌더가 읽는 문서(모든 장면 `seconds` 확정)로 바꾼다. 풀기 전후 모두 같은 `validate`로 검사한다.
use crate::beat;
use crate::doc::*;
use crate::media;
use crate::validate::{self, Problem};
use std::path::Path;

/// 컷 하나가 박자에 얼마나 맞았는지(`untilBeat`로 끝나는 장면마다).
#[derive(Debug, Clone, serde::Serialize)]
pub struct CutCheck {
    pub scene: String,
    #[serde(rename = "beatIndex")]
    pub beat_index: usize,
    #[serde(rename = "beatSeconds")]
    pub beat_seconds: f64,
    #[serde(rename = "cutSeconds")]
    pub cut_seconds: f64,
    #[serde(rename = "diffMs")]
    pub diff_ms: f64,
}

#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct BeatReport {
    /// "detected-grid"(일정한 박자 격자) · "detected-onset"(강한 타격점) · "manual"(문서가 적은 시각) · "none"(박자 안 씀 또는 못 뽑음)
    pub source: String,
    pub bpm: Option<f64>,
    pub confidence: Option<f64>,
    pub times: Vec<f64>,
    pub cuts: Vec<CutCheck>,
}

fn problem(path: impl Into<String>, message: impl Into<String>) -> Problem {
    Problem { path: path.into(), message: message.into() }
}

fn uses_beats(doc: &VideoDoc) -> bool {
    doc.scenes.iter().any(|s| {
        s.until_beat.is_some()
            || s.effects.iter().any(|e| e.at_beat.is_some())
            || s.elements.iter().any(|e| e.motion.as_ref().is_some_and(|m| m.on_beat.is_some()) || e.visible.as_ref().is_some_and(|v| v.from_beat.is_some()))
    })
}

/// 소리에서 박자를 뽑는 함수(`beat::detect`와 같은 인자) — 어디서 뽑을지는 부르는 쪽이 정한다.
pub type Detect<'a> = &'a dyn Fn(&str, f64, f64, beat::Mode, f64) -> anyhow::Result<Option<beat::Beats>>;

/// 박자 시각(타임라인 초)을 구한다. 뽑기 → 안 되면 `times` → 없으면 빈 목록과 까닭.
fn beat_times(doc: &VideoDoc, base: &Path, detect: Detect, out: &mut BeatReport) -> Result<(), Problem> {
    let spec = doc.beats.clone().unwrap_or(BeatsSpec { track: None, min_confidence: None, mode: None, times: None });
    let ti = spec.track.unwrap_or(0);
    let mut detected_note = String::from("beats 항목이 문서에 없다");
    if doc.beats.is_some() || !doc.audio.is_empty() {
        match doc.audio.get(ti) {
            None => return Err(problem("beats.track", format!("{ti}번 소리 트랙이 없다(audio {}개)", doc.audio.len()))),
            Some(tr) => {
                let src = doc.sources.get(&tr.source).ok_or_else(|| problem(format!("audio[{ti}].source"), format!("sources에 없다: {}", tr.source)))?;
                let full = media::resolve_source(&src.path, base).map_err(|e| problem(format!("sources.{}.path", tr.source), format!("소재를 가져오지 못했다: {e}")))?;
                let full = full.to_string_lossy().to_string();
                let from = tr.in_.unwrap_or(0.0);
                let total = media::probe_duration(&full).map_err(|e| problem(format!("audio[{ti}]"), e.to_string()))?;
                // 박자는 트랙 `out`과 관계없이 소재 끝(최대 120초)까지 들어 뽑고, 트랙이 쓰는 구간 안의 박자만 남긴다 —
                // `out`을 바꿔도 같은 격자가 나온다.
                let to = total.min(from + 120.0);
                let used = tr.out.unwrap_or(total) - from;
                let minc = spec.min_confidence.unwrap_or(beat::DEFAULT_MIN_CONFIDENCE);
                let mode = spec.mode.as_deref().and_then(beat::Mode::parse).unwrap_or(beat::Mode::Auto);
                match detect(&full, from, to - from, mode, minc) {
                    Ok(Some(b)) => {
                        let at = tr.at.unwrap_or(0.0);
                        out.bpm = b.bpm;
                        out.confidence = Some(b.confidence);
                        out.times = b.times.iter().filter(|t| **t < used + 0.05).map(|t| at + t).collect();
                        out.source = if b.kind == "grid" { "detected-grid" } else { "detected-onset" }.into();
                        return Ok(());
                    }
                    _ => detected_note = "소리에서 박자도 타격점도 못 뽑았다".into(),
                }
            }
        }
    }
    if let Some(t) = &spec.times {
        if t.windows(2).any(|w| w[1] <= w[0]) || t.iter().any(|x| *x < 0.0) {
            return Err(problem("beats.times", "0 이상의 오름차순 초 목록이어야 한다"));
        }
        out.times = t.clone();
        out.source = "manual".into();
        return Ok(());
    }
    out.source = "none".into();
    out.times.clear();
    // 박자를 쓰는 문서면 호출한 쪽이 이 문장을 문제로 낸다.
    Err(problem("beats", format!("{detected_note} — `video beats <소재>`로 시각을 보고 beats.times(타임라인 초)에 직접 적는다")))
}

/// 박자를 풀고 검증한다. 문제가 있으면 모아서 돌려준다.
pub fn prepare(mut doc: VideoDoc, base: &Path, detect: Detect) -> Result<(VideoDoc, BeatReport), Vec<Problem>> {
    let mut rep = BeatReport { source: "none".into(), ..Default::default() };
    let mut probs: Vec<Problem> = Vec::new();
    let needs = uses_beats(&doc);
    let mut avail = true;
    if needs || doc.beats.is_some() {
        if let Err(p) = beat_times(&doc, base, detect, &mut rep) {
            if needs {
                probs.push(p);
                avail = false;
            }
        }
    }
    let fps = doc.fps as f64;
    let beats = rep.times.clone();
    let mut cursor: u32 = 0;
    let n_scenes = doc.scenes.len();
    for si in 0..n_scenes {
        let sp = format!("scenes[{si}]");
        let start_frame = cursor;
        let start_sec = start_frame as f64 / fps;
        let s = &mut doc.scenes[si];
        match (s.seconds, s.until_beat) {
            (Some(_), Some(_)) => probs.push(problem(format!("{sp}.seconds"), "seconds와 untilBeat는 함께 쓸 수 없다")),
            (None, None) => probs.push(problem(format!("{sp}.seconds"), "seconds 또는 untilBeat가 필요하다")),
            (None, Some(b)) if avail => match beats.get(b) {
                None => probs.push(problem(format!("{sp}.untilBeat"), format!("박자 {b}번이 없다(박자 {}개)", beats.len()))),
                Some(bt) => {
                    let end = (bt * fps).round() as u32;
                    if end <= start_frame {
                        probs.push(problem(format!("{sp}.untilBeat"), format!("박자 {b}번({bt:.3}초)이 장면 시작({start_sec:.3}초)보다 늦지 않다")));
                    } else {
                        s.seconds = Some((end - start_frame) as f64 / fps);
                        rep.cuts.push(CutCheck { scene: s.id.clone(), beat_index: b, beat_seconds: *bt, cut_seconds: end as f64 / fps, diff_ms: (end as f64 / fps - bt) * 1000.0 });
                    }
                }
            },
            _ => {}
        }
        let secs = s.seconds.unwrap_or(0.0);
        cursor += ((secs * fps).round() as u32).max(1);
        if let Some(c) = s.background.as_mut().and_then(|b| b.clip.as_mut()) {
            if c.sync == Some(true) {
                c.in_ += start_sec;
                c.out = c.out.map(|o| o + start_sec);
            }
        }
        let rel = |b: usize, path: String, probs: &mut Vec<Problem>| -> Option<f64> {
            if !avail {
                return None;
            }
            match beats.get(b) {
                None => {
                    probs.push(problem(path, format!("박자 {b}번이 없다(박자 {}개)", beats.len())));
                    None
                }
                Some(bt) if *bt < start_sec - 1e-9 => {
                    probs.push(problem(path, format!("박자 {b}번({bt:.3}초)이 이 장면 시작({start_sec:.3}초)보다 이르다")));
                    None
                }
                Some(bt) => Some(bt - start_sec),
            }
        };
        for (xi, ef) in s.effects.iter_mut().enumerate() {
            if let Some(b) = ef.at_beat {
                if ef.at_seconds.is_some() {
                    probs.push(problem(format!("{sp}.effects[{xi}]"), "atSeconds와 atBeat는 함께 쓸 수 없다"));
                } else if let Some(v) = rel(b, format!("{sp}.effects[{xi}].atBeat"), &mut probs) {
                    ef.at_seconds = Some(v);
                }
            } else if ef.at_seconds.is_none() {
                probs.push(problem(format!("{sp}.effects[{xi}]"), "atSeconds 또는 atBeat가 필요하다"));
            }
        }
        for (ei, e) in s.elements.iter_mut().enumerate() {
            let ep = format!("{sp}.elements[{ei}]");
            let used_on_beat = e.motion.as_ref().is_some_and(|m| m.on_beat.is_some() && m.delay.is_none());
            if let Some(m) = e.motion.as_mut() {
                if let Some(b) = m.on_beat {
                    if m.delay.is_some() {
                        probs.push(problem(format!("{ep}.motion"), "delay와 onBeat는 함께 쓸 수 없다"));
                    } else if let Some(v) = rel(b, format!("{ep}.motion.onBeat"), &mut probs) {
                        m.delay = Some(v);
                    }
                }
            }
            if let Some(v) = e.visible.as_mut() {
                if let Some(b) = v.from_beat {
                    if v.from_seconds.is_some() {
                        probs.push(problem(format!("{ep}.visible"), "fromSeconds와 fromBeat는 함께 쓸 수 없다"));
                    } else if let Some(x) = rel(b, format!("{ep}.visible.fromBeat"), &mut probs) {
                        v.from_seconds = Some(x);
                    }
                }
            }
            // 모션 delay는 요소가 보이기 시작한 시각(visible.from) 기준이다. onBeat는 장면 시작 기준 시각으로 풀렸으니
            // visible 시작을 빼서 둘을 함께 써도 박자에서 한 번만 기다리게 한다.
            if used_on_beat {
                if let (Some(m), Some(f)) = (e.motion.as_mut(), e.visible.as_ref().and_then(|v| v.from_seconds)) {
                    m.delay = Some((m.delay.unwrap_or(0.0) - f).max(0.0));
                }
            }
        }
    }
    if !probs.is_empty() {
        return Err(probs);
    }
    probs.extend(validate::validate(&doc, base));
    if probs.is_empty() {
        Ok((doc, rep))
    } else {
        Err(probs)
    }
}
