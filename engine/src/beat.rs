//! 박자 뽑기 — 소재 오디오에서 일정한 박자 격자를 찾는다(자체 구현, 외부 라이브러리 없음).
//! 순서: ffmpeg로 모노 22.05kHz 디코드 → 로그 스펙트럼 flux(onset 세기) → 박자 주기·위상 격자 탐색 → 신뢰도.
//! 신뢰도가 낮으면(대사·효과음·박자 없는 구간) `None`을 돌려주고, 호출한 쪽이 직접 적은 시각으로 떨어진다.
use anyhow::{bail, Context, Result};
use std::io::Read;
use std::process::{Command, Stdio};

const SR: usize = 22050;
const N: usize = 1024;
const HOP: usize = 512;
/// 평균 flux 바닥값 — 사인파 0.0015, 실제 예고편 음원 약 10.
const MIN_FLUX: f32 = 0.1;

#[derive(Debug, Clone)]
pub struct Beats {
    /// 창 시작(소재 `start`)부터 잰 박자 시각(초), 오름차순.
    pub times: Vec<f64>,
    /// grid일 때만.
    pub bpm: Option<f64>,
    /// grid: 강한 타격점 적중률(0~1). onset: 1.
    pub confidence: f64,
    /// "grid" | "onset"
    pub kind: &'static str,
}

/// 소재 `start`부터 `dur`초의 모노 PCM(f32).
fn decode(path: &str, start: f64, dur: f64) -> Result<Vec<f32>> {
    let mut child = Command::new("ffmpeg")
        .args(["-v", "error", "-ss", &start.to_string(), "-t", &dur.to_string(), "-i", path, "-vn", "-ac", "1", "-ar", &SR.to_string(), "-f", "f32le", "-"])
        .stdout(Stdio::piped())
        .stdin(Stdio::null())
        .spawn()
        .context("ffmpeg 오디오 디코드 실행 실패")?;
    let mut raw = Vec::new();
    child.stdout.take().unwrap().read_to_end(&mut raw)?;
    let st = child.wait()?;
    if !st.success() {
        bail!("오디오를 디코드하지 못했다: {path}");
    }
    Ok(raw.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect())
}

/// 제자리 radix-2 FFT.
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * std::f32::consts::PI / len as f32;
        let (wr, wi) = (ang.cos(), ang.sin());
        for s in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0f32, 0.0f32);
            for k in 0..len / 2 {
                let (a, b) = (s + k, s + k + len / 2);
                let (tr, ti) = (re[b] * cr - im[b] * ci, re[b] * ci + im[b] * cr);
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let nr = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = nr;
            }
        }
        len <<= 1;
    }
}

/// onset 세기 곡선(프레임당 하나, 평균 1로 정규화).
fn onset_envelope(pcm: &[f32]) -> Vec<f32> {
    if pcm.len() < N * 4 {
        return vec![];
    }
    let win: Vec<f32> = (0..N).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / N as f32).cos()).collect();
    let frames = (pcm.len() - N) / HOP + 1;
    let bins = 300; // ~6.4kHz까지 — 타악·저음 위주
    let mut prev = vec![0f32; bins];
    let mut env = Vec::with_capacity(frames);
    let (mut re, mut im) = (vec![0f32; N], vec![0f32; N]);
    for f in 0..frames {
        for i in 0..N {
            re[i] = pcm[f * HOP + i] * win[i];
            im[i] = 0.0;
        }
        fft(&mut re, &mut im);
        let mut flux = 0.0;
        for b in 1..bins {
            let l = (1.0 + 100.0 * (re[b] * re[b] + im[b] * im[b]).sqrt() / N as f32).ln();
            flux += (l - prev[b]).max(0.0);
            prev[b] = l;
        }
        env.push(flux);
    }
    env[0] = 0.0;
    // 국소 평균(약 0.5초)을 빼서 지속음·볼륨 변화를 지운다.
    let w = (SR / HOP) / 2;
    let sm: Vec<f32> = (0..env.len())
        .map(|i| {
            let (a, b) = (i.saturating_sub(w), (i + w + 1).min(env.len()));
            env[a..b].iter().sum::<f32>() / (b - a) as f32
        })
        .collect();
    let mut out: Vec<f32> = env.iter().zip(&sm).map(|(e, m)| (e - m).max(0.0)).collect();
    let mean = out.iter().sum::<f32>() / out.len() as f32;
    // 평균 flux가 바닥값 아래면(무음·지속음) 타격이 없는 소리다 — 정규화가 잡음을 키우지 않게 막는다.
    let raw = env.iter().sum::<f32>() / env.len() as f32;
    if mean <= 1e-9 || raw < MIN_FLUX {
        return vec![];
    }
    out.iter_mut().for_each(|v| *v /= mean);
    out
}

fn at(env: &[f32], x: f64) -> f32 {
    let i = x.floor();
    if i < 0.0 || i as usize + 1 >= env.len() {
        return 0.0;
    }
    let (i, fr) = (i as usize, (x - i) as f32);
    env[i] * (1.0 - fr) + env[i + 1] * fr
}

/// 이 곡선에서 격자 점수가 가장 큰 (주기, 위상)과 신뢰도.
fn best_grid(env: &[f32]) -> Option<(f64, f64, f64)> {
    let rate = SR as f64 / HOP as f64;
    let mut scores: Vec<(f64, f64, f64)> = Vec::new(); // (score, period, phase)
    let mut bpm = 70.0;
    while bpm <= 180.0 {
        let p = rate * 60.0 / bpm;
        // 박자 선호: 100~140 부근을 살짝 우대(옥타브 혼동을 줄인다).
        let prior = (-((bpm / 120.0f64).ln().powi(2)) / (2.0 * 0.45f64.powi(2))).exp();
        let mut ph = 0.0;
        while ph < p {
            let mut sum = 0.0;
            let mut cnt = 0;
            let mut x = ph;
            while x < env.len() as f64 - 1.0 {
                sum += at(env, x) as f64;
                cnt += 1;
                x += p;
            }
            if cnt >= 4 {
                scores.push((sum / cnt as f64 * (0.6 + 0.4 * prior), p, ph));
            }
            ph += 0.5;
        }
        bpm += 0.5;
    }
    if scores.is_empty() {
        return None;
    }
    let n = scores.len() as f64;
    let mean = scores.iter().map(|s| s.0).sum::<f64>() / n;
    let sd = (scores.iter().map(|s| (s.0 - mean).powi(2)).sum::<f64>() / n).sqrt();
    let best = scores.iter().cloned().fold((f64::MIN, 0.0, 0.0), |a, b| if b.0 > a.0 { b } else { a });
    if sd <= 1e-9 {
        return None;
    }
    Some((best.1, best.2, (best.0 - mean) / sd))
}

/// 격자를 받아들이는 최소 적중률 기본값 — 강한 타격점 중 격자 위(±8% 주기)에 놓인 비율. 무작위면 약 0.16.
pub const DEFAULT_MIN_CONFIDENCE: f64 = 0.45;

/// 강한 타격점(onset 곡선의 국소 최대)의 프레임 위치와 세기. 서로 `gap`프레임 이상 떨어진 것만, 세기 `thr` 이상.
fn peaks(env: &[f32], gap: usize, thr: f32) -> Vec<(usize, f32)> {
    let mut cand: Vec<(usize, f32)> = (2..env.len().saturating_sub(2))
        .filter(|&i| env[i] >= thr && env[i] >= env[i - 1] && env[i] > env[i + 1] && env[i] >= env[i - 2] && env[i] > env[i + 2])
        .map(|i| (i, env[i]))
        .collect();
    // 센 것부터 채우고 가까운 약한 것을 버린다.
    cand.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
    let mut kept: Vec<(usize, f32)> = vec![];
    for c in cand {
        if kept.iter().all(|k| k.0.abs_diff(c.0) >= gap) {
            kept.push(c);
        }
    }
    kept.sort_by_key(|k| k.0);
    kept
}

/// 격자가 실제 타격점에 맞는 비율(0~1).
fn grid_hit_ratio(env: &[f32], period: f64, phase: f64) -> f64 {
    let strong = peaks(env, 3, 3.0);
    if strong.len() < 12 {
        return 0.0;
    }
    let hits = strong
        .iter()
        .filter(|(i, _)| {
            let k = ((*i as f64 - phase) / period).round();
            (*i as f64 - (phase + k * period)).abs() <= period * 0.08
        })
        .count();
    hits as f64 / strong.len() as f64
}

/// 뽑는 방식. grid: 일정한 박자 격자(음악) · onset: 강한 타격점 · auto: 격자가 타격점에 맞으면 grid, 아니면 onset.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Auto,
    Grid,
    Onset,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Mode> {
        match s {
            "auto" => Some(Mode::Auto),
            "grid" => Some(Mode::Grid),
            "onset" => Some(Mode::Onset),
            _ => None,
        }
    }
}

/// 소재 오디오 `[start, start+dur)`에서 박자 시각을 뽑는다. 못 뽑으면 `Ok(None)`(오류 아님 — 호출한 쪽이 시각을 직접 적는 길로 떨어진다).
pub fn detect(path: &str, start: f64, dur: f64, mode: Mode, min_confidence: f64) -> Result<Option<Beats>> {
    let pcm = decode(path, start, dur)?;
    let env = onset_envelope(&pcm);
    if env.is_empty() {
        return Ok(None);
    }
    let rate = SR as f64 / HOP as f64;
    let lead = (N as f64 / 2.0) / SR as f64; // 프레임 i의 flux는 창(길이 N) 중심 부근의 변화다.
    let secs = pcm.len() as f64 / SR as f64;
    if mode != Mode::Onset {
        if let Some((p, ph, _)) = best_grid(&env) {
            let ratio = grid_hit_ratio(&env, p, ph);
            if ratio >= min_confidence {
                let mut times = vec![];
                let mut x = ph;
                while x < env.len() as f64 {
                    let t = x / rate + lead;
                    if t < secs {
                        times.push(t);
                    }
                    x += p;
                }
                return Ok(Some(Beats { times, bpm: Some(rate * 60.0 / p), confidence: ratio, kind: "grid" }));
            }
            if mode == Mode::Grid {
                return Ok(None);
            }
        } else if mode == Mode::Grid {
            return Ok(None);
        }
    }
    // onset: 0.3초 이상 간격의 센 타격점, 길이에 비례해 센 순으로 최대 3개/초.
    let mut pk = peaks(&env, (0.3 * rate) as usize, 2.5);
    let cap = (dur * 3.0) as usize;
    if pk.len() > cap {
        pk.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
        pk.truncate(cap);
        pk.sort_by_key(|k| k.0);
    }
    if pk.len() < 4 {
        return Ok(None);
    }
    let times: Vec<f64> = pk.iter().map(|(i, _)| *i as f64 / rate + lead).filter(|t| *t < secs).collect();
    Ok(Some(Beats { times, bpm: None, confidence: 1.0, kind: "onset" }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clicks(secs: f64, period: f64, offset: f64) -> Vec<f32> {
        let mut pcm = vec![0f32; (SR as f64 * secs) as usize];
        let mut seed = 1u32;
        let mut t = offset;
        while t < secs {
            let s = (t * SR as f64) as usize;
            for i in 0..600 {
                if s + i < pcm.len() {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    let noise = (seed >> 8) as f32 / 8_388_608.0 - 1.0;
                    pcm[s + i] += noise * (-(i as f32) / 120.0).exp();
                }
            }
            t += period;
        }
        pcm
    }

    /// 합성 클릭 트랙(120bpm, 위상 0.13초)에서 격자를 찾고 20ms 안에 맞고, 타격점 적중률이 높다.
    #[test]
    fn click_track_is_a_grid() {
        let env = onset_envelope(&clicks(12.0, 0.5, 0.13));
        let (p, ph, _) = best_grid(&env).unwrap();
        let rate = SR as f64 / HOP as f64;
        assert!((rate * 60.0 / p - 120.0).abs() < 1.5, "bpm {}", rate * 60.0 / p);
        assert!(grid_hit_ratio(&env, p, ph) > 0.8);
        let first = ph / rate + (N as f64 / 2.0) / SR as f64;
        let d = ((first - 0.13) % 0.5 + 0.5) % 0.5;
        assert!(d.min(0.5 - d) < 0.03, "phase off {d}");
    }

    /// 불규칙한 간격의 타격에는 격자가 아니라 타격점(onset)으로 떨어진다.
    #[test]
    fn irregular_hits_fall_to_onsets() {
        let mut pcm = vec![0f32; SR * 12];
        for (k, t) in [0.4, 1.3, 1.9, 3.3, 4.1, 5.7, 6.2, 7.9, 9.4, 10.1, 11.0].iter().enumerate() {
            let s = (*t * SR as f64) as usize;
            for i in 0..800 {
                pcm[s + i] += (((i * 37 + k * 11) % 200) as f32 / 100.0 - 1.0) * (-(i as f32) / 150.0).exp();
            }
        }
        let env = onset_envelope(&pcm);
        let (p, ph, _) = best_grid(&env).unwrap();
        let r = grid_hit_ratio(&env, p, ph); assert!(r < DEFAULT_MIN_CONFIDENCE, "ratio {r} peaks {}", peaks(&env, 3, 3.0).len());
        let pk = peaks(&env, 7, 2.5);
        assert!(pk.len() >= 8, "peaks {}", pk.len());
    }

    /// 균일한 잡음은 격자로 받아들이지 않는다.
    #[test]
    fn noise_is_not_a_grid() {
        let mut seed = 7u32;
        let pcm: Vec<f32> = (0..SR * 12)
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                ((seed >> 8) as f32 / 8_388_608.0 - 1.0) * 0.3
            })
            .collect();
        let env = onset_envelope(&pcm);
        let (p, ph, _) = best_grid(&env).unwrap();
        let r = grid_hit_ratio(&env, p, ph);
        assert!(r < DEFAULT_MIN_CONFIDENCE, "ratio {r}");
    }
}
