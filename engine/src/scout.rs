//! 예고편 구간 고르기 — 영상 전체를 작은 크기로 훑어 "쓸 만한 구간"과 "건너뛸 구간"을 잰 값으로 가른다.
//! 모델이 예고편 내용을 못 보고 `in:0`부터 받아 제작사 로고·검은 도입만 쓰는 일을 막으려는 도구다.
//! 순서: ffmpeg로 4fps 96×54 회색 프레임 + 8kHz 모노 소리를 디코드 → 프레임마다 밝기·평탄도·움직임 →
//! 검정·글자 카드(로고·등급·끝 카드)·어두운 정지 구간을 건너뛸 구간으로 묶음 → 남은 곳을 창으로 훑어 점수 → 겹치지 않게 상위 N개.
//! 접촉 시트(후보별 프레임 줄)는 `contact_sheet`가 그린다.
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use std::io::Read;
use std::process::{Command, Stdio};

/// 분석 표본 간격(초)과 크기.
const FPS: f64 = 4.0;
const W: usize = 96;
const H: usize = 54;
/// 소리 분석 표본 주파수.
const ASR: usize = 8000;
/// 한 프레임 평균 절대 차가 이 값을 넘으면 컷으로 센다.
const CUT_DIFF: f32 = 22.0;

#[derive(Debug, Clone)]
struct Sample {
    mean: f32,
    /// 중앙 밝기 ±10 안 픽셀 비율 — 1에 가까울수록 한 색 배경(로고·글자 카드).
    flat: f32,
    /// 앞 표본과의 평균 절대 차(0~255).
    motion: f32,
    /// 이 표본 시각의 소리 세기(RMS, 0~1).
    rms: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Scene,
    Black,
    Card,
    Dark,
    Still,
}

/// 건너뛸 구간.
#[derive(Debug, Clone)]
pub struct Skip {
    pub start: f64,
    pub end: f64,
    pub kind: &'static str,
    pub reason: String,
}

/// 후보 구간.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub start: f64,
    pub duration: f64,
    pub score: f64,
    pub brightness: f64,
    pub motion: f64,
    pub cuts_per_second: f64,
    pub loudness: f64,
    pub reason: String,
}

pub struct Scout {
    pub duration: f64,
    pub skips: Vec<Skip>,
    pub candidates: Vec<Candidate>,
}

fn decode_frames(path: &str) -> Result<Vec<Vec<u8>>> {
    let vf = format!("fps={FPS},scale={W}:{H}:flags=area,format=gray");
    let mut child = Command::new("ffmpeg")
        .args(["-v", "error", "-i", path, "-an", "-vf", &vf, "-f", "rawvideo", "-pix_fmt", "gray", "-"])
        .stdout(Stdio::piped())
        .stdin(Stdio::null())
        .spawn()
        .context("ffmpeg 실행 실패")?;
    let mut raw = Vec::new();
    child.stdout.take().unwrap().read_to_end(&mut raw)?;
    if !child.wait()?.success() {
        bail!("영상을 디코드하지 못했다: {path}");
    }
    Ok(raw.chunks_exact(W * H).map(|c| c.to_vec()).collect())
}

/// 표본 간격마다의 RMS. 소리가 없으면 빈 벡터.
fn decode_rms(path: &str, n: usize) -> Vec<f32> {
    let Ok(mut child) = Command::new("ffmpeg")
        .args(["-v", "error", "-i", path, "-vn", "-ac", "1", "-ar", &ASR.to_string(), "-f", "f32le", "-"])
        .stdout(Stdio::piped())
        .stdin(Stdio::null())
        .spawn()
    else {
        return vec![];
    };
    let mut raw = Vec::new();
    let _ = child.stdout.take().unwrap().read_to_end(&mut raw);
    let _ = child.wait();
    let pcm: Vec<f32> = raw.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    let per = (ASR as f64 / FPS) as usize;
    (0..n)
        .map(|i| {
            let s = i * per;
            let e = (s + per).min(pcm.len());
            if s >= e {
                return 0.0;
            }
            (pcm[s..e].iter().map(|v| v * v).sum::<f32>() / (e - s) as f32).sqrt()
        })
        .collect()
}

fn stats(frames: &[Vec<u8>], rms: &[f32]) -> Vec<Sample> {
    let mut out = Vec::with_capacity(frames.len());
    for (i, f) in frames.iter().enumerate() {
        let mean = f.iter().map(|&p| p as f32).sum::<f32>() / f.len() as f32;
        let mut hist = [0u32; 256];
        for &p in f {
            hist[p as usize] += 1;
        }
        let (mut acc, mut med) = (0u32, 0usize);
        for (v, &c) in hist.iter().enumerate() {
            acc += c;
            if acc * 2 >= f.len() as u32 {
                med = v;
                break;
            }
        }
        let near: u32 = hist[med.saturating_sub(10)..=(med + 10).min(255)].iter().sum();
        let motion = if i == 0 { 0.0 } else { f.iter().zip(&frames[i - 1]).map(|(&a, &b)| (a as f32 - b as f32).abs()).sum::<f32>() / f.len() as f32 };
        out.push(Sample { mean, flat: near as f32 / f.len() as f32, motion, rms: rms.get(i).copied().unwrap_or(0.0) });
    }
    out
}

/// 표본 하나의 종류. `Still`은 가만히 선 표본(연속 1초 이상일 때만 건너뛸 구간이 된다 — `settle`이 정한다).
fn classify(s: &Sample) -> Kind {
    if s.mean < 14.0 && s.flat > 0.95 {
        Kind::Black
    } else if s.flat >= 0.75 && s.motion < 12.0 {
        // 한 색 배경 위에 선 글자·로고(나타나고 사라지는 중의 움직임 포함)
        Kind::Card
    } else if s.mean < 30.0 && s.motion < 2.5 {
        Kind::Dark
    } else if s.motion < 4.0 && s.flat >= 0.6 {
        Kind::Still
    } else {
        Kind::Scene
    }
}

/// `Still` 표본은 연속 1초(4표본) 이상일 때만 카드로 인정하고, 아니면 장면으로 돌린다.
fn settle(kinds: &mut [Kind]) {
    let n = kinds.len();
    let mut i = 0;
    while i < n {
        if kinds[i] != Kind::Still {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < n && kinds[j] == Kind::Still {
            j += 1;
        }
        let k = if j - i >= 4 { Kind::Card } else { Kind::Scene };
        kinds[i..j].iter_mut().for_each(|x| *x = k);
        i = j;
    }
}

/// 연속한 건너뛸 표본을 구간으로 묶는다. 중간에 끼는 짧은(0.5초 이하) 장면 표본은 구간을 끊지 않는다.
fn skip_ranges(kinds: &[Kind], total: f64) -> Vec<Skip> {
    let n = kinds.len();
    let dt = 1.0 / FPS;
    let max_gap = 2usize;
    let mut out: Vec<(usize, usize, [usize; 3])> = vec![];
    let mut i = 0;
    while i < n {
        if kinds[i] == Kind::Scene {
            i += 1;
            continue;
        }
        let (start, mut end, mut cnt) = (i, i, [0usize; 3]);
        let mut j = i;
        let mut gap = 0;
        while j < n {
            match kinds[j] {
                Kind::Scene => {
                    gap += 1;
                    if gap > max_gap {
                        break;
                    }
                }
                k => {
                    gap = 0;
                    end = j;
                    cnt[match k { Kind::Black => 0, Kind::Card => 1, _ => 2 }] += 1;
                }
            }
            j += 1;
        }
        out.push((start, end, cnt));
        i = end + 1;
    }
    out.into_iter()
        .filter_map(|(s, e, cnt)| {
            let (a, b) = (s as f64 * dt, (e + 1) as f64 * dt);
            let at_start = a <= 1.0;
            let at_end = b >= total - 1.0;
            // 중간의 1초 미만 어둠·정지는 컷 사이 숨이라 건너뛸 구간으로 치지 않는다.
            if b - a < 1.0 && !at_start && !at_end {
                return None;
            }
            let kind = if cnt[1] >= cnt[0] && cnt[1] >= cnt[2] { "card" } else if cnt[0] >= cnt[2] { "black" } else { "dark" };
            let place = if at_start { "도입" } else if at_end { "끝" } else { "중간" };
            let what = match kind {
                "card" => "가만히 선 글자·그림 카드(제작사 로고·등급 표시·제목·끝 카드)",
                "black" => "거의 검은 화면",
                _ => "어둡고 거의 안 움직이는 장면",
            };
            Some(Skip { start: a, end: b.min(total), kind, reason: format!("{place} {:.1}초: {what}", b - a) })
        })
        .collect()
}

/// 영상을 훑어 건너뛸 구간과 후보 구간을 낸다. `length`는 후보 길이(초), `max`는 후보 수.
pub fn scout(path: &str, length: f64, max: usize) -> Result<Scout> {
    let frames = decode_frames(path)?;
    if frames.len() < 4 {
        bail!("영상이 너무 짧다(표본 {}개)", frames.len());
    }
    let rms = decode_rms(path, frames.len());
    let samples = stats(&frames, &rms);
    let total = samples.len() as f64 / FPS;
    let mut kinds: Vec<Kind> = samples.iter().map(classify).collect();
    settle(&mut kinds);
    let skips = skip_ranges(&kinds, total);
    let in_skip = |t: f64| skips.iter().any(|s| t >= s.start && t < s.end);

    let mut p95 = {
        let mut v: Vec<f32> = samples.iter().map(|s| s.rms).collect();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        v[(v.len() as f64 * 0.95) as usize % v.len()]
    };
    if p95 < 1e-4 {
        p95 = 1.0;
    }

    let win = (length * FPS).round() as usize;
    let step = 2usize;
    let mut cands: Vec<Candidate> = vec![];
    let mut i = 0;
    while i + win <= samples.len() {
        let w = &samples[i..i + win];
        let clean = (i..i + win).filter(|&k| kinds[k] == Kind::Scene && !in_skip(k as f64 / FPS)).count();
        if clean as f64 >= win as f64 * 0.9 && w.iter().map(|s| s.motion).sum::<f32>() / win as f32 >= 8.0 {
            let n = win as f32;
            let brightness = w.iter().map(|s| s.mean).sum::<f32>() / n;
            let motion = w.iter().map(|s| s.motion).sum::<f32>() / n;
            let cuts = w.iter().filter(|s| s.motion > CUT_DIFF).count() as f64 / length;
            let loud = (w.iter().map(|s| s.rms).sum::<f32>() / n / p95).min(1.0);
            let score = 0.4 * (motion.min(30.0) / 30.0) as f64
                + 0.2 * (cuts / 1.5).min(1.0)
                + 0.2 * loud as f64
                + 0.2 * (1.0 - ((brightness - 110.0).abs() / 110.0).min(1.0)) as f64;
            let reason = format!("움직임 {motion:.1}·컷 {cuts:.2}/초·밝기 {brightness:.0}·소리 {:.2} — 장면 표본 {:.0}%", loud, clean as f64 / win as f64 * 100.0);
            cands.push(Candidate { start: i as f64 / FPS, duration: length, score, brightness: brightness as f64, motion: motion as f64, cuts_per_second: cuts, loudness: loud as f64, reason });
        }
        i += step;
    }
    cands.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap());
    let mut picked: Vec<Candidate> = vec![];
    for c in cands {
        if picked.len() >= max {
            break;
        }
        if picked.iter().all(|p| (p.start - c.start).abs() >= length) {
            picked.push(c);
        }
    }
    Ok(Scout { duration: total, skips, candidates: picked })
}

impl Scout {
    pub fn to_json(&self) -> Value {
        json!({
            "duration": round2(self.duration),
            "skip": self.skips.iter().map(|s| json!({"start": round2(s.start), "end": round2(s.end), "kind": s.kind, "reason": s.reason})).collect::<Vec<_>>(),
            "candidates": self.candidates.iter().enumerate().map(|(i, c)| json!({
                "rank": i + 1, "start": round2(c.start), "duration": c.duration, "score": round2(c.score),
                "measures": {"brightness": round2(c.brightness), "motion": round2(c.motion), "cutsPerSecond": round2(c.cuts_per_second), "loudness": round2(c.loudness)},
                "reason": c.reason,
            })).collect::<Vec<_>>(),
        })
    }
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

/// 접촉 시트: 후보마다 한 줄(구간을 4등분한 지점의 프레임), 마지막 줄은 건너뛸 구간 대표 프레임(빨간 테두리).
/// 후보 줄 왼쪽 위의 흰 네모 개수가 순위다. 반환은 줄 설명(위에서부터).
pub fn contact_sheet(path: &str, s: &Scout, out_png: &std::path::Path) -> Result<Vec<Value>> {
    use tiny_skia::{Color, IntSize, Paint, Pixmap, PixmapPaint, Rect, Transform};
    const CW: usize = 240;
    const CH: usize = 135;
    const COLS: usize = 4;
    const GAP: usize = 4;
    let skip_cells: Vec<&Skip> = s.skips.iter().take(COLS).collect();
    let mut rows: Vec<(Vec<f64>, bool)> = s
        .candidates
        .iter()
        .map(|c| ((0..COLS).map(|k| c.start + c.duration * (k as f64 + 0.5) / COLS as f64).collect(), false))
        .collect();
    if !skip_cells.is_empty() {
        rows.push((skip_cells.iter().map(|k| (k.start + k.end) / 2.0).collect(), true));
    }
    if rows.is_empty() {
        bail!("그릴 줄이 없다");
    }
    let wpx = COLS * CW + (COLS + 1) * GAP;
    let hpx = rows.len() * CH + (rows.len() + 1) * GAP;
    let mut sheet = Pixmap::new(wpx as u32, hpx as u32).context("시트 크기")?;
    sheet.fill(Color::from_rgba8(20, 20, 24, 255));
    let mut white = Paint::default();
    white.set_color(Color::from_rgba8(255, 255, 255, 255));
    let mut red = Paint::default();
    red.set_color(Color::from_rgba8(230, 40, 40, 255));
    let mut desc = vec![];
    for (r, (times, is_skip)) in rows.iter().enumerate() {
        let y = GAP + r * (CH + GAP);
        for (c, &t) in times.iter().enumerate() {
            let x = GAP + c * (CW + GAP);
            let out = Command::new("ffmpeg")
                .args(["-v", "error", "-ss", &format!("{t:.2}"), "-i", path, "-frames:v", "1", "-an",
                    "-vf", &format!("scale={CW}:{CH}:force_original_aspect_ratio=decrease,pad={CW}:{CH}:(ow-iw)/2:(oh-ih)/2,format=rgba"),
                    "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
                .stdin(Stdio::null())
                .output()
                .context("ffmpeg 프레임 추출 실패")?;
            if out.stdout.len() != CW * CH * 4 {
                continue;
            }
            let pm = Pixmap::from_vec(out.stdout, IntSize::from_wh(CW as u32, CH as u32).unwrap()).context("프레임 변환")?;
            sheet.draw_pixmap(x as i32, y as i32, pm.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
            if *is_skip {
                for (rx, ry, rw, rh) in [(0, 0, CW, 3), (0, CH - 3, CW, 3), (0, 0, 3, CH), (CW - 3, 0, 3, CH)] {
                    sheet.fill_rect(Rect::from_xywh((x + rx) as f32, (y + ry) as f32, rw as f32, rh as f32).unwrap(), &red, Transform::identity(), None);
                }
            }
        }
        if *is_skip {
            desc.push(json!({"row": r + 1, "kind": "skip", "cells": skip_cells.iter().map(|k| json!({"start": round2(k.start), "end": round2(k.end), "skipKind": k.kind})).collect::<Vec<_>>()}));
        } else {
            for n in 0..=r.min(9) {
                sheet.fill_rect(Rect::from_xywh((GAP + 6 + n * 12) as f32, (y + 6) as f32, 8.0, 8.0).unwrap(), &white, Transform::identity(), None);
            }
            let c = &s.candidates[r];
            desc.push(json!({"row": r + 1, "kind": "candidate", "rank": r + 1, "start": round2(c.start), "duration": c.duration, "frameTimes": times.iter().map(|t| round2(*t)).collect::<Vec<_>>()}));
        }
    }
    sheet.save_png(out_png).context("시트 저장")?;
    Ok(desc)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(mean: f32, flat: f32, motion: f32) -> Sample {
        Sample { mean, flat, motion, rms: 0.0 }
    }

    #[test]
    fn classifies_black_card_dark_and_scene() {
        assert_eq!(classify(&s(3.0, 0.99, 0.0)), Kind::Black);
        assert_eq!(classify(&s(25.0, 0.92, 0.5)), Kind::Card);
        assert_eq!(classify(&s(49.0, 0.73, 0.0)), Kind::Still);
        let mut k = vec![Kind::Still; 3];
        k.extend(vec![Kind::Scene; 2]);
        k.extend(vec![Kind::Still; 4]);
        settle(&mut k);
        assert_eq!(&k[..3], &[Kind::Scene; 3]);
        assert_eq!(&k[5..], &[Kind::Card; 4]);
        assert_eq!(classify(&s(22.0, 0.5, 1.0)), Kind::Dark);
        assert_eq!(classify(&s(90.0, 0.4, 12.0)), Kind::Scene);
        // 움직이는 어두운 장면은 건너뛰지 않는다
        assert_eq!(classify(&s(20.0, 0.5, 9.0)), Kind::Scene);
    }

    #[test]
    fn short_dips_inside_do_not_become_skips_but_head_and_tail_do() {
        let mut k = vec![Kind::Black; 6]; // 도입 1.5초
        k.extend(vec![Kind::Scene; 20]);
        k.extend(vec![Kind::Black; 2]); // 중간 0.5초 어둠 — 무시
        k.extend(vec![Kind::Scene; 20]);
        k.extend(vec![Kind::Card; 8]); // 끝 카드 2초
        let total = k.len() as f64 / FPS;
        let r = skip_ranges(&k, total);
        assert_eq!(r.len(), 2, "{r:?}");
        assert!(r[0].start == 0.0 && r[0].reason.starts_with("도입"));
        assert!(r[1].kind == "card" && r[1].reason.starts_with("끝"));
    }
}
