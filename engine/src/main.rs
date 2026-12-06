//! video CLI — validate · frame · render · inspect. 출력은 JSON 한 덩어리(AI가 읽는다).
mod beat;
mod doc;
mod media;
mod render;
mod resolve;
mod validate;

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::time::Instant;

fn arg(args: &[String], flag: &str) -> Option<String> {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1).cloned())
}

fn load(path: &str) -> Result<(doc::VideoDoc, PathBuf)> {
    let text = std::fs::read_to_string(path).with_context(|| format!("문서를 읽을 수 없다: {path}"))?;
    let d = doc::VideoDoc::parse(&text).context("문서 구조 오류")?;
    let base = Path::new(path).parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let base = if base.as_os_str().is_empty() { PathBuf::from(".") } else { base };
    Ok((d, base))
}

/// 읽고 → 박자를 풀고 → 검증한다. 문제는 JSON 목록으로 내고 종료 코드 2.
fn checked(path: &str) -> Result<(doc::VideoDoc, PathBuf, resolve::BeatReport)> {
    let (d, base) = load(path)?;
    match resolve::prepare(d, &base) {
        Ok((d, rep)) => Ok((d, base, rep)),
        Err(probs) => {
            let list: Vec<_> = probs.iter().map(|p| serde_json::json!({"path": p.path, "message": p.message})).collect();
            println!("{}", serde_json::json!({"ok": false, "problems": list}));
            std::process::exit(2);
        }
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(|s| s.as_str()).unwrap_or("");
    match cmd {
        "validate" => {
            let (d, _, rep) = checked(args.get(1).context("문서 경로가 필요하다")?)?;
            println!("{}", serde_json::json!({"ok": true, "frames": d.total_frames(), "seconds": d.total_frames() as f64 / d.fps as f64, "audioTracks": d.audio.len(), "beats": rep}));
        }
        "frame" => {
            let p = args.get(1).context("문서 경로가 필요하다")?;
            let at: f64 = arg(&args, "--at").context("--at <초>")?.parse()?;
            let out = arg(&args, "-o").context("-o <png>")?;
            let (d, base, _) = checked(p)?;
            let n = (at * d.fps as f64).round() as u32;
            let r = render::Renderer::new(d, &base)?;
            r.frame_at(n)?.save_png(&out)?;
            println!("{}", serde_json::json!({"ok": true, "frame": n, "png": out}));
        }
        "render" => {
            let p = args.get(1).context("문서 경로가 필요하다")?;
            let out = arg(&args, "-o").context("-o <mp4>")?;
            let (d, base, rep) = checked(p)?;
            let secs = d.total_frames() as f64 / d.fps as f64;
            let r = render::Renderer::new(d, &base)?;
            let t0 = Instant::now();
            r.render(&out)?;
            let el = t0.elapsed().as_secs_f64();
            println!("{}", serde_json::json!({"ok": true, "mp4": out, "videoSeconds": secs, "renderSeconds": el, "realtimeFactor": secs / el, "beats": rep}));
        }
        "inspect" => {
            let v = media::inspect(args.get(1).context("mp4 경로가 필요하다")?)?;
            println!("{v}");
        }
        "beats" => {
            // video beats <소재> [--start 초] [--dur 초] [--mode auto|grid|onset] [--min-confidence 적중률]: 박자를 뽑아 JSON으로 낸다(못 뽑으면 beats: null).
            let p = args.get(1).context("소재 경로가 필요하다")?;
            let start: f64 = arg(&args, "--start").map(|v| v.parse()).transpose()?.unwrap_or(0.0);
            let dur: f64 = arg(&args, "--dur").map(|v| v.parse()).transpose()?.unwrap_or(60.0);
            let minc: f64 = arg(&args, "--min-confidence").map(|v| v.parse()).transpose()?.unwrap_or(beat::DEFAULT_MIN_CONFIDENCE);
            let mode = arg(&args, "--mode").map(|m| beat::Mode::parse(&m).context("--mode auto|grid|onset")).transpose()?.unwrap_or(beat::Mode::Auto);
            let b = beat::detect(p, start, dur, mode, minc)?;
            println!(
                "{}",
                serde_json::json!({"kind": b.as_ref().map(|b| b.kind), "bpm": b.as_ref().and_then(|b| b.bpm), "confidence": b.as_ref().map(|b| b.confidence),
                    "minConfidence": minc, "beats": b.map(|b| b.times)})
            );
        }
        _ => bail!("쓰는 법: video <validate|frame|render|inspect|beats> …"),
    }
    Ok(())
}
