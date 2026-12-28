//! video CLI — validate · frame · render · inspect · beats · scout · timeline · settings · formats · files · serve · mcp · core. 출력은 JSON 한 덩어리(AI가 읽는다).
mod beat;
mod core;
mod core_client;
mod doc;
mod editor;
mod editor_frames;
mod editor_model;
mod files;
mod httpc;
mod jobs;
mod mcp;
mod notify;
mod media;
mod ops;
mod render;
mod resolve;
mod rich;
mod scout;
mod server;
mod settings;
mod store;
mod template;
mod timeline;
mod util;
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
    match resolve::prepare(d, &base, &beat::detect) {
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
            let els = timeline::elements_at(&d, &base, at);
            let r = render::Renderer::new(d, &base)?;
            r.frame_at(n)?.save_png(&out)?;
            println!("{}", serde_json::json!({"ok": true, "frame": n, "png": out, "scene": els["scene"], "elements": els["elements"]}));
        }
        "render" => {
            let p = args.get(1).context("문서 경로가 필요하다")?;
            let out = arg(&args, "-o").context("-o <mp4>")?;
            // --quality preview|standard|high, --crf <0-51>, --x264-preset <ultrafast..veryslow> — HTTP·MCP의 quality와 같은 이름.
            let crf = arg(&args, "--crf").map(|v| v.parse::<u32>()).transpose().context("--crf <0-51>")?;
            let q = settings::Quality::build(arg(&args, "--quality").as_deref(), arg(&args, "--x264-preset").as_deref(), crf).map_err(|m| anyhow::anyhow!(m))?;
            let (d, base, rep) = checked(p)?;
            let secs = d.total_frames() as f64 / d.fps as f64;
            let r = render::Renderer::new(d, &base)?;
            let t0 = Instant::now();
            let report = r.render_with(&out, &q, None)?;
            let el = t0.elapsed().as_secs_f64();
            let mut result = serde_json::json!({"ok": true, "mp4": out, "videoSeconds": secs, "renderSeconds": el, "realtimeFactor": secs / el, "quality": q.to_json(), "beats": rep});
            report.add_to(&mut result);
            println!("{result}");
        }
        "files" => {
            // video files <문서>: 그릴 때 쓰는 소재·서체의 {sha256, bytes, path} 목록.
            let (d, base, _) = checked(args.get(1).context("문서 경로가 필요하다")?)?;
            let (_, list) = files::pack(&d, &base, &files::Hashes::new(None))?;
            println!("{}", serde_json::json!({"ok": true, "files": list}));
        }
        "core" => match arg(&args, "--job") {
            // video core [--job <폴더>]: 그리는 쪽만 — 표준 입출력의 JSON 줄, 또는 일 폴더의 렌더 하나(docs/design.md §19).
            Some(dir) => {
                if !core::run_job(Path::new(&dir))? {
                    std::process::exit(1);
                }
            }
            None => core::serve()?,
        },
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
        "scout" => {
            // video scout <소재> [--length 초] [--max 개수] [--sheet 출력.png]: 쓸 만한 구간 후보·건너뛸 구간을 JSON으로, 접촉 시트를 PNG로 낸다.
            let p = args.get(1).context("소재 경로가 필요하다")?;
            let length: f64 = arg(&args, "--length").map(|v| v.parse()).transpose()?.unwrap_or(5.0);
            let max: usize = arg(&args, "--max").map(|v| v.parse()).transpose()?.unwrap_or(5);
            let s = scout::scout(p, length, max)?;
            let mut v = s.to_json();
            if let Some(png) = arg(&args, "--sheet") {
                v["contactSheet"] = serde_json::json!({"png": png, "rows": scout::contact_sheet(p, &s, Path::new(&png))?});
            }
            println!("{v}");
        }
        "timeline" => {
            // video timeline <문서>: 줄별 요소 목록(id·종류·시작·끝·글자)과 박자 시각.
            let (d, _, rep) = checked(args.get(1).context("문서 경로가 필요하다")?)?;
            println!("{}", timeline::timeline(&d, &rep));
        }
        "settings" => {
            // video settings <문서>: 지금 문서의 설정 전부 + 고를 수 있는 화질·규격.
            let (d, _, _) = checked(args.get(1).context("문서 경로가 필요하다")?)?;
            let mut v = settings::summary(&d);
            v["catalog"] = settings::catalog();
            println!("{v}");
        }
        "formats" => println!("{}", settings::catalog()),
        "serve" | "mcp" => {
            // video serve [--port 3500] [--mcp-port 3510 | --no-mcp] [--base <폴더>] [--data <폴더>]
            // video mcp [--with-http [--port 3500]]: 표준입출력 MCP. --with-http면 같은 프로세스에 REST·편집기 화면도 띄운다(stdout은 MCP만, 로그는 stderr).
            let base = arg(&args, "--base").map(PathBuf::from).unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
            let data = arg(&args, "--data")
                .or_else(|| std::env::var("VIDEO_DATA_DIR").ok())
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join(".local/share/video-engine"));
            let integration = std::env::var("AUTOCAST_INTEGRATION_URL").unwrap_or_else(|_| "http://127.0.0.1:3360".into());
            let storage = std::env::var("AUTOCAST_STORAGE_URL").unwrap_or_else(|_| "http://127.0.0.1:3340".into());
            let workers = std::env::var("VIDEO_RENDER_CONCURRENCY").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
            let core = core_client::command_from_env()?;
            let ctx = std::sync::Arc::new(ops::Ctx::new(base, data, integration, storage, workers, core));
            // 포트: --port > VIDEO_PORT > 3500.
            let port: u16 = match arg(&args, "--port") {
                Some(v) => v.parse()?,
                None => std::env::var("VIDEO_PORT").ok().filter(|v| !v.trim().is_empty()).map(|v| v.trim().parse()).transpose().context("VIDEO_PORT는 포트 번호여야 한다")?.unwrap_or(3500),
            };
            if cmd == "mcp" {
                if args.iter().any(|a| a == "--with-http") {
                    server::serve_background(ctx.clone(), port, None)?;
                }
                return mcp::stdio(&ctx);
            }
            let mcp_port: Option<u16> = if args.iter().any(|a| a == "--no-mcp") { None } else { Some(arg(&args, "--mcp-port").map(|v| v.parse()).transpose()?.unwrap_or(3510)) };
            server::serve(ctx, port, mcp_port)?;
        }
        _ => bail!("쓰는 법: video <validate|frame|render|inspect|beats|scout|timeline|settings|formats|files|serve|mcp|core> …"),
    }
    Ok(())
}
