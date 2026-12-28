//! 코어 — 소재를 풀어 그리는 일. 한 프로세스는 아래 함수를 바로 부르고, `video core`는 같은 함수를
//! 표준 입출력의 JSON 줄(docs/design.md §19.3)이나 일 폴더(§19.5) 뒤에 세운다. 표준 출력에는 줄 약속만 낸다.
use crate::beat;
use crate::doc::VideoDoc;
use crate::files::{self, Entry};
use crate::media;
use crate::render::{Control, Renderer};
use crate::scout;
use crate::settings::Quality;
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const PROTOCOL: u64 = 1;
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// 한 줄의 상한.
pub const MAX_LINE: u64 = 1 << 20;

/// 렌더 하나 — 작업 `result`에 싣는 값(`beats`는 받은 그대로)을 돌려준다.
pub fn render(doc: VideoDoc, base: &Path, out: &Path, q: &Quality, ctl: &Control, beats: Value) -> Result<Value, String> {
    let secs = doc.total_frames() as f64 / doc.fps as f64;
    let r = Renderer::new(doc, base).map_err(|e| format!("{e:#}"))?;
    let t0 = std::time::Instant::now();
    let report = r.render_with(&out.to_string_lossy(), q, Some(ctl)).map_err(|e| format!("{e:#}"))?;
    let el = t0.elapsed().as_secs_f64();
    let size = std::fs::metadata(out).map(|m| m.len()).unwrap_or(0);
    let mut result = json!({"videoSeconds": secs, "renderSeconds": el, "realtimeFactor": secs / el, "bytes": size, "beats": beats});
    report.add_to(&mut result);
    Ok(result)
}

/// 전체 n번째 프레임을 PNG로 쓴다.
pub fn frame(doc: VideoDoc, base: &Path, n: u32, out: &Path) -> Result<()> {
    Renderer::new(doc, base)?.frame_at(n)?.save_png(out)?;
    Ok(())
}

/// 쓸 만한 구간 — `{scout}`에, `sheet`를 주면 접촉 시트를 그려 `rows`(실패하면 `sheetError`)를 더한다.
pub fn scout(src: &str, length: f64, max: usize, sheet: Option<&Path>) -> Result<Value> {
    let s = scout::scout(src, length, max)?;
    let mut v = json!({"scout": s.to_json()});
    if let Some(png) = sheet {
        match scout::contact_sheet(src, &s, png) {
            Ok(rows) => v["rows"] = json!(rows),
            Err(e) => v["sheetError"] = json!(format!("{e:#}")),
        }
    }
    Ok(v)
}

/// 결과 검사 — 코덱·해상도 등(`info`)과 검은·멈춘 구간(`black`·`frozen`: `[시작, 끝]`).
pub fn inspect(path: &str) -> Result<Value> {
    let info = media::inspect(path)?;
    let dur = info["streams"][0]["duration"].as_str().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
    let (black, frozen) = media::detect_anomalies(path, dur)?;
    Ok(json!({"info": info, "black": black, "frozen": frozen}))
}

pub fn beats_json(b: Option<beat::Beats>) -> Value {
    match b {
        Some(b) => json!({"found": true, "kind": b.kind, "bpm": b.bpm, "confidence": b.confidence, "times": b.times}),
        None => json!({"found": false}),
    }
}

/// 일 하나의 실패 — (코드, 글).
type Fail = (&'static str, String);

fn fail(code: &'static str) -> impl Fn(anyhow::Error) -> Fail {
    move |e| (code, format!("{e:#}"))
}

fn arg<T: serde::de::DeserializeOwned>(m: &Value, key: &str) -> Result<T, Fail> {
    serde_json::from_value(m[key].clone()).map_err(|e| ("INVALID_MESSAGE", format!("{key}: {e}")))
}

/// 문서를 읽고 경로를 목록으로 되돌린다.
fn doc_of(m: &Value, list: &[Entry], root: &Path) -> Result<VideoDoc, Fail> {
    let mut doc: VideoDoc = arg(m, "doc")?;
    files::unpack(&mut doc, list, root).map_err(|e| ("FILE_NOT_LISTED", e))?;
    Ok(doc)
}

fn quality_of(m: &Value) -> Result<Quality, Fail> {
    let q = &m["quality"];
    Ok(Quality { name: arg(q, "name")?, x264_preset: arg(q, "x264Preset")?, crf: arg(q, "crf")? })
}

/// 맡은 일 하나를 `dir` 안에서 한다 — (결과 파일, `result`). `files`의 상대 경로는 `root` 기준.
fn work(m: &Value, root: &Path, dir: &Path, ctl: &Control) -> Result<(Vec<PathBuf>, Value), Fail> {
    let list: Vec<Entry> = arg(m, "files")?;
    let source = || files::lookup(&arg::<String>(m, "source")?, &list, root).map(|p| p.to_string_lossy().into_owned()).map_err(|e| ("FILE_NOT_LISTED", e));
    match m["type"].as_str().unwrap_or_default() {
        "render" => {
            let out = dir.join("video.mp4");
            let result = render(doc_of(m, &list, root)?, dir, &out, &quality_of(m)?, ctl, m["beats"].clone()).map_err(|e| ("RENDER_FAILED", e))?;
            Ok((vec![out], result))
        }
        "frame" => {
            let out = dir.join("frame.png");
            frame(doc_of(m, &list, root)?, dir, arg(m, "frame")?, &out).map_err(fail("INTERNAL_ERROR"))?;
            Ok((vec![out], json!({})))
        }
        "beats" => {
            let mode = beat::Mode::parse(&arg::<String>(m, "mode")?).ok_or(("INVALID_MESSAGE", "mode".to_string()))?;
            let b = beat::detect(&source()?, arg(m, "start")?, arg(m, "duration")?, mode, arg(m, "minConfidence")?).map_err(fail("BEATS_FAILED"))?;
            Ok((vec![], beats_json(b)))
        }
        "scout" => {
            let sheet = arg::<bool>(m, "sheet")?.then(|| dir.join("sheet.png"));
            let v = scout(&source()?, arg(m, "length")?, arg(m, "max")?, sheet.as_deref()).map_err(fail("SCOUT_FAILED"))?;
            Ok((sheet.into_iter().filter(|p| p.is_file()).collect(), v))
        }
        "inspect" => Ok((vec![], inspect(&source()?).map_err(fail("INSPECT_FAILED"))?)),
        other => Err(("UNKNOWN_TYPE", format!("모르는 일이다: {other}"))),
    }
}

fn entry_of(p: &Path) -> Result<Entry, Fail> {
    let bytes = std::fs::metadata(p).map(|m| m.len()).map_err(|e| ("OUTPUT_MISSING", e.to_string()))?;
    Ok(Entry { sha256: files::sha256_file(p).map_err(fail("OUTPUT_MISSING"))?, bytes, path: p.to_string_lossy().into_owned() })
}

/// 표준 출력에 한 줄 — 받는 쪽이 사라졌으면 버린다.
fn send(v: Value) {
    let mut o = std::io::stdout().lock();
    let _ = writeln!(o, "{v}").and_then(|_| o.flush());
}

/// `every`마다 진행 프레임을 알리며 `f`를 돈다.
fn with_progress<T>(ctl: &Control, report: impl Fn(u32) + Sync, f: impl FnOnce() -> T) -> T {
    let stop = AtomicBool::new(false);
    std::thread::scope(|s| {
        let reporter = s.spawn(|| {
            let mut last = 0;
            while !stop.load(Ordering::Relaxed) {
                std::thread::park_timeout(Duration::from_millis(200));
                let done = ctl.done.load(Ordering::Relaxed);
                if done != last && !stop.load(Ordering::Relaxed) {
                    report(done);
                    last = done;
                }
            }
        });
        let out = f();
        stop.store(true, Ordering::Relaxed);
        // 다음 차례까지 잠든 채 두면 짧은 일이 그만큼 늦게 끝난다.
        reporter.thread().unpark();
        out
    })
}

fn safe_name(job: &str) -> bool {
    !job.is_empty() && job != "." && job != ".." && job.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// 일 폴더 뿌리 — `VIDEO_CORE_WORK`, 없으면 임시 폴더.
fn work_root() -> Result<PathBuf> {
    let root = std::env::var_os("VIDEO_CORE_WORK").filter(|v| !v.is_empty()).map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join(format!("video-core-{}", std::process::id())));
    std::fs::create_dir_all(&root).with_context(|| format!("일 폴더를 만들지 못했다: {}", root.display()))?;
    Ok(std::path::absolute(root)?)
}

/// `video core` — 표준 입력이 끝나면 맡은 일을 모두 취소하고 일 폴더를 지운 뒤 돌아온다.
pub fn serve() -> Result<()> {
    let root = work_root()?;
    media::warm_device();
    let running: Arc<Mutex<HashMap<String, Arc<Control>>>> = Default::default();
    let mut dirs: HashMap<String, PathBuf> = HashMap::new();
    let mut threads = Vec::new();
    let mut input = std::io::stdin().lock();
    loop {
        let mut line = String::new();
        let n = input.by_ref().take(MAX_LINE + 1).read_line(&mut line)?;
        if n == 0 {
            break;
        }
        anyhow::ensure!(n as u64 <= MAX_LINE, "한 줄이 1MB를 넘었다");
        if line.trim().is_empty() {
            continue;
        }
        let m: Value = serde_json::from_str(&line).context("줄이 JSON이 아니다")?;
        let kind = m["type"].as_str().unwrap_or_default().to_string();
        if kind == "hello" {
            send(json!({"type": "ready", "protocol": PROTOCOL, "version": VERSION}));
            continue;
        }
        let job = m["job"].as_str().unwrap_or_default().to_string();
        let failed = |code: &str, message: &str| send(json!({"type": "failed", "job": job, "code": code, "message": message}));
        match kind.as_str() {
            "cancel" => {
                if let Some(c) = running.lock().unwrap().get(&job) {
                    c.cancel.store(true, Ordering::Relaxed);
                }
            }
            "close" => {
                if !running.lock().unwrap().contains_key(&job) {
                    if let Some(d) = dirs.remove(&job) {
                        let _ = std::fs::remove_dir_all(d);
                    }
                }
            }
            "attach" => failed("JOB_UNKNOWN", "이 코어가 모르는 일이다"),
            _ if !m["target"].is_null() => failed("TARGET_UNKNOWN", "이 코어는 target을 모른다"),
            _ if !safe_name(&job) => failed("INVALID_MESSAGE", "job 이름이 잘못됐다"),
            _ => {
                let dir = root.join(&job);
                if let Err(e) = std::fs::create_dir_all(&dir) {
                    failed("WORK_FAILED", &e.to_string());
                    continue;
                }
                dirs.insert(job.clone(), dir.clone());
                let ctl = Arc::new(Control::default());
                running.lock().unwrap().insert(job.clone(), ctl.clone());
                let (running, root) = (running.clone(), root.clone());
                threads.retain(|t: &std::thread::JoinHandle<()>| !t.is_finished());
                threads.push(std::thread::spawn(move || {
                    let total = serde_json::from_value::<VideoDoc>(m["doc"].clone()).map(|d| d.total_frames()).unwrap_or(0);
                    let res = with_progress(
                        &ctl,
                        |done| send(json!({"type": "progress", "job": job, "done": done, "total": total})),
                        || std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&m, &root, &dir, &ctl))),
                    );
                    let res = res.unwrap_or_else(|_| Err(("INTERNAL_ERROR", "렌더 중 예기치 못한 중단".into())));
                    let res = res.and_then(|(out, result)| Ok((out.iter().map(|p| entry_of(p)).collect::<Result<Vec<_>, _>>()?, result)));
                    let res = if ctl.cancel.load(Ordering::Relaxed) { Err(("CANCELLED", "취소됨".into())) } else { res };
                    if res.is_err() {
                        let _ = std::fs::remove_dir_all(&dir);
                    }
                    // 답을 보낸 뒤 온 `close`가 「도는 중」으로 보이지 않게 먼저 뺀다.
                    running.lock().unwrap().remove(&job);
                    match res {
                        Ok((out, result)) => send(json!({"type": "done", "job": job, "files": out, "result": result})),
                        Err((code, message)) => send(json!({"type": "failed", "job": job, "code": code, "message": message})),
                    }
                }));
            }
        }
    }
    for c in running.lock().unwrap().values() {
        c.cancel.store(true, Ordering::Relaxed);
    }
    for t in threads {
        let _ = t.join();
    }
    for d in dirs.values() {
        let _ = std::fs::remove_dir_all(d);
    }
    let _ = std::fs::remove_dir(&root);
    Ok(())
}

/// `video core --job <폴더>` — `input.json`의 렌더 하나를 하고 `out/video.mp4`·`result.json`을 쓴다. 성공했는지를 돌려준다.
pub fn run_job(dir: &Path) -> Result<bool> {
    let dir = std::path::absolute(dir)?;
    let ctl = Control::default();
    let res = (|| -> Result<Value, Fail> {
        let text = std::fs::read_to_string(dir.join("input.json")).map_err(|e| ("INVALID_MESSAGE", format!("input.json: {e}")))?;
        let m: Value = serde_json::from_str(&text).map_err(|e| ("INVALID_MESSAGE", format!("input.json: {e}")))?;
        if m["type"] != "render" {
            return Err(("UNKNOWN_TYPE", "input.json은 render 줄이어야 한다".into()));
        }
        if !m["target"].is_null() {
            return Err(("TARGET_UNKNOWN", "이 코어는 target을 모른다".into()));
        }
        let out = dir.join("out");
        std::fs::create_dir_all(&out).map_err(|e| ("WORK_FAILED", e.to_string()))?;
        let total = serde_json::from_value::<VideoDoc>(m["doc"].clone()).map(|d| d.total_frames()).unwrap_or(0).max(1);
        let (_, result) = with_progress(&ctl, |done| send(json!({"progress": done as f64 / total as f64})), || work(&m, &dir, &out, &ctl))?;
        send(json!({"progress": 1.0}));
        Ok(result)
    })();
    let (ok, body) = match res {
        Ok(v) => (true, v),
        Err((code, message)) => (false, json!({"error": {"code": code, "message": message}})),
    };
    std::fs::write(dir.join("result.json"), serde_json::to_vec_pretty(&body)?).context("result.json을 쓰지 못했다")?;
    Ok(ok)
}
