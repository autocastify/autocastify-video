//! 콘솔 쪽 — 엔진을 부르는 자리(`Engine`). 설정이 없으면 같은 프로세스에서 하고, 있으면 코어를 띄우는 명령에
//! JSON 줄로 맡긴다(docs/design.md §19). 코어가 어디서 도는지는 모른다.
use crate::beat::{self, Beats, Mode};
use crate::core::{self, MAX_LINE, PROTOCOL, VERSION};
use crate::doc::VideoDoc;
use crate::files::{self, Entry, Hashes};
use crate::media;
use crate::util::{new_id, ApiError, ApiResult};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 마지막 일이 끝나고 이만큼 지나면 코어의 표준 입력을 닫는다. `VIDEO_CORE_IDLE_SECONDS`가 있으면 그 값(시험이 짧게 준다).
const IDLE: Duration = Duration::from_secs(30 * 60);
const HANDSHAKE: Duration = Duration::from_secs(30);

/// 코어에 맡긴 일의 실패.
#[derive(Debug, Clone)]
pub struct Failure {
    pub code: String,
    pub message: String,
}

impl Failure {
    fn new(code: &str, message: impl Into<String>) -> Failure {
        Failure { code: code.into(), message: message.into() }
    }

    /// 한 프로세스일 때와 같은 HTTP 오류로.
    pub fn api(self) -> ApiError {
        match self.code.as_str() {
            "INTERNAL_ERROR" => ApiError::internal(self.message),
            "BEATS_FAILED" | "SCOUT_FAILED" | "INSPECT_FAILED" => ApiError::bad(&self.code, self.message),
            _ => ApiError::new(502, &self.code, self.message),
        }
    }
}

fn local(e: anyhow::Error) -> Failure {
    Failure::new("INTERNAL_ERROR", format!("{e:#}"))
}

struct Conn {
    stdin: Mutex<Option<ChildStdin>>,
    /// 답을 기다리는 일. 코어가 끝났으면 `None`.
    pending: Mutex<Option<HashMap<String, Sender<Value>>>>,
    idle_since: Mutex<Instant>,
}

impl Conn {
    fn send(&self, v: &Value) -> Result<(), Failure> {
        let line = v.to_string();
        if line.len() as u64 >= MAX_LINE {
            return Err(Failure::new("CORE_LINE_TOO_LONG", "코어에 보낼 줄이 1MB를 넘는다"));
        }
        let mut si = self.stdin.lock().unwrap();
        let si = si.as_mut().ok_or_else(|| Failure::new("CORE_EXITED", "코어의 입력이 닫혔다"))?;
        writeln!(si, "{line}").and_then(|_| si.flush()).map_err(|e| Failure::new("CORE_EXITED", format!("코어에 보내지 못했다: {e}")))
    }

    fn alive(&self) -> bool {
        self.pending.lock().unwrap().is_some()
    }
}

/// 코어를 띄우는 명령 하나와 지금 떠 있는 코어.
pub struct Client {
    command: Vec<String>,
    work: PathBuf,
    pub hashes: Hashes,
    conn: Arc<Mutex<Option<Arc<Conn>>>>,
    idle: Duration,
    /// 미리 띄우는 스레드가 이미 있다.
    warming: AtomicBool,
}

/// 맡긴 일 하나 — 버리면 기다림을 그만둔다.
pub struct Call {
    conn: Arc<Conn>,
    pub job: String,
    rx: Receiver<Value>,
}

impl Call {
    /// 다음 줄. 시간 안에 없으면 `None`.
    pub fn recv(&self, wait: Duration) -> Result<Option<Value>, Failure> {
        match self.rx.recv_timeout(wait) {
            Ok(v) => Ok(Some(v)),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(_) => Err(Failure::new("CORE_EXITED", "코어가 끝났다")),
        }
    }

    pub fn send(&self, kind: &str) -> Result<(), Failure> {
        self.conn.send(&json!({"type": kind, "job": self.job}))
    }

    /// 끝날 때까지 기다린다 — `done` 줄을 돌려준다.
    pub fn finish(&self) -> Result<Value, Failure> {
        loop {
            if let Some(v) = self.recv(Duration::from_secs(1))? {
                if let Some(done) = outcome(v)? {
                    return Ok(done);
                }
            }
        }
    }
}

/// 받은 줄 — `done`이면 그 줄, `progress`면 `None`, 그 밖은 실패다.
pub fn outcome(v: Value) -> Result<Option<Value>, Failure> {
    match v["type"].as_str() {
        Some("done") => Ok(Some(v)),
        Some("progress") => Ok(None),
        Some("failed") => Err(Failure::new(v["code"].as_str().unwrap_or("CORE_FAILED"), v["message"].as_str().unwrap_or("코어가 실패를 알렸다"))),
        other => Err(Failure::new("CORE_PROTOCOL", format!("코어가 모르는 줄을 보냈다: {other:?}"))),
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        // 시각을 먼저 적는다 — 긴 일이 빠진 직후를 쉰 것으로 보지 않게.
        *self.conn.idle_since.lock().unwrap() = Instant::now();
        if let Some(p) = self.conn.pending.lock().unwrap().as_mut() {
            p.remove(&self.job);
        }
    }
}

/// 한 줄 읽기. 끝이면 `None`, 1MB를 넘으면 오류.
fn read_line(r: &mut impl BufRead) -> std::io::Result<Option<String>> {
    let mut line = String::new();
    let n = r.by_ref().take(MAX_LINE + 1).read_line(&mut line)?;
    if n as u64 > MAX_LINE {
        return Err(std::io::Error::other("한 줄이 1MB를 넘었다"));
    }
    Ok((n > 0).then_some(line))
}

impl Client {
    /// `work`는 같은 PC에 뜨는 코어에 주는 일 폴더, `hashes`는 해시 기억 파일.
    pub fn new(command: Vec<String>, work: PathBuf, hashes: PathBuf) -> Client {
        let idle = std::env::var("VIDEO_CORE_IDLE_SECONDS").ok().and_then(|v| v.parse().ok()).map_or(IDLE, Duration::from_secs);
        Client { command, work, hashes: Hashes::new(Some(hashes)), conn: Default::default(), idle, warming: AtomicBool::new(false) }
    }

    /// 코어를 띄우고 `hello`·`ready`를 맞춘다.
    fn spawn(&self) -> Result<Arc<Conn>, Failure> {
        let start = |e: std::io::Error| Failure::new("CORE_START_FAILED", format!("코어를 띄우지 못했다({}): {e}", self.command[0]));
        let mut cmd = Command::new(&self.command[0]);
        cmd.args(&self.command[1..]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        if std::env::var_os("VIDEO_CORE_WORK").is_none() {
            cmd.env("VIDEO_CORE_WORK", std::path::absolute(&self.work).map_err(start)?);
        }
        let mut child: Child = cmd.spawn().map_err(start)?;
        let (stdin, stdout, stderr) = (child.stdin.take().unwrap(), child.stdout.take().unwrap(), child.stderr.take().unwrap());
        // 코어의 로그는 그대로 흘리고 끝 몇 줄은 죽은 까닭으로 남긴다.
        let tail: Arc<Mutex<VecDeque<String>>> = Default::default();
        let t = tail.clone();
        let logs = std::thread::spawn(move || {
            for line in BufReader::new(stderr).split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8_lossy(&line).into_owned();
                eprintln!("[core] {line}");
                let mut t = t.lock().unwrap();
                t.push_back(line);
                if t.len() > 3 {
                    t.pop_front();
                }
            }
        });
        let conn = Arc::new(Conn { stdin: Mutex::new(Some(stdin)), pending: Mutex::new(Some(HashMap::new())), idle_since: Mutex::new(Instant::now()) });
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        let c = conn.clone();
        std::thread::spawn(move || {
            let mut out = BufReader::new(stdout);
            let first = read_line(&mut out).ok().flatten().and_then(|l| serde_json::from_str::<Value>(&l).ok());
            let greeted = first.is_some();
            let _ = ready_tx.send(first);
            let mut bad = None;
            while greeted {
                let line = match read_line(&mut out) {
                    Ok(Some(l)) => l,
                    Ok(None) => break,
                    Err(e) => {
                        bad = Some(e.to_string());
                        break;
                    }
                };
                let Ok(v) = serde_json::from_str::<Value>(&line) else {
                    bad = Some(format!("줄 약속이 아닌 글: {}", line.trim().chars().take(200).collect::<String>()));
                    break;
                };
                if let Some(tx) = c.pending.lock().unwrap().as_ref().and_then(|p| p.get(v["job"].as_str().unwrap_or_default())) {
                    let _ = tx.send(v);
                }
            }
            c.stdin.lock().unwrap().take();
            if bad.is_some() {
                let _ = child.kill();
            }
            let status = child.wait().map(|s| s.to_string()).unwrap_or_else(|e| e.to_string());
            let t0 = Instant::now();
            while !logs.is_finished() && t0.elapsed() < Duration::from_millis(500) {
                std::thread::sleep(Duration::from_millis(10));
            }
            let why = bad.unwrap_or_else(|| tail.lock().unwrap().iter().cloned().collect::<Vec<_>>().join(" / "));
            let message = format!("코어가 끝났다({status}) {why}");
            for (job, tx) in c.pending.lock().unwrap().take().unwrap_or_default() {
                let _ = tx.send(json!({"type": "failed", "job": job, "code": "CORE_EXITED", "message": message}));
            }
        });
        conn.send(&json!({"type": "hello", "protocol": PROTOCOL, "version": VERSION}))?;
        let refuse = |f: Failure| {
            conn.stdin.lock().unwrap().take();
            Err(f)
        };
        match ready_rx.recv_timeout(HANDSHAKE) {
            Ok(Some(v)) if v["type"] == "ready" && v["protocol"] == PROTOCOL && v["version"] == VERSION => {}
            Ok(Some(v)) => return refuse(Failure::new("CORE_VERSION_MISMATCH", format!("코어의 판이 다르다(콘솔 {PROTOCOL}·{VERSION}, 코어 {}·{})", v["protocol"], v["version"]))),
            _ => return refuse(Failure::new("CORE_START_FAILED", "코어가 ready를 보내지 않았다")),
        }
        self.close_when_idle(&conn);
        Ok(conn)
    }

    fn close_when_idle(&self, conn: &Arc<Conn>) {
        let (slot, conn, limit) = (self.conn.clone(), conn.clone(), self.idle);
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(1));
            let mut slot = slot.lock().unwrap();
            let idle = conn.pending.lock().unwrap().as_ref().map(|p| p.is_empty() && conn.idle_since.lock().unwrap().elapsed() >= limit);
            match idle {
                Some(false) => continue,
                Some(true) => {
                    if slot.as_ref().is_some_and(|c| Arc::ptr_eq(c, &conn)) {
                        slot.take();
                    }
                    conn.stdin.lock().unwrap().take();
                }
                None => {}
            }
            return;
        });
    }

    /// 떠 있는 코어. 없으면 새로 띄워 `slot`에 둔다 — 띄우는 동안 `slot`을 쥐고 있어 코어는 하나다.
    fn running(&self, slot: &mut Option<Arc<Conn>>) -> Result<Arc<Conn>, Failure> {
        if let Some(c) = slot.as_ref().filter(|c| c.alive()) {
            return Ok(c.clone());
        }
        let c = self.spawn()?;
        *slot = Some(c.clone());
        Ok(c)
    }

    /// 일 없이 코어를 띄워 둔다. 이미 떠 있으면 쉰 시간만 다시 센다.
    fn warm(&self) {
        let mut slot = self.conn.lock().unwrap();
        match self.running(&mut slot) {
            Ok(c) => *c.idle_since.lock().unwrap() = Instant::now(),
            Err(f) => eprintln!("코어를 미리 띄우지 못했다({}): {}", f.code, f.message),
        }
    }

    /// 일을 맡긴다. 떠 있는 코어가 없으면 새로 띄운다. `message`에는 `type`과 `job`이 있어야 한다.
    pub fn call(&self, message: Value) -> Result<Call, Failure> {
        let job = message["job"].as_str().unwrap_or_default().to_string();
        let mut slot = self.conn.lock().unwrap();
        let conn = self.running(&mut slot)?;
        let (tx, rx) = std::sync::mpsc::channel();
        match conn.pending.lock().unwrap().as_mut() {
            Some(p) => p.insert(job.clone(), tx),
            None => return Err(Failure::new("CORE_EXITED", "코어가 바로 끝났다")),
        };
        let call = Call { conn: conn.clone(), job, rx };
        drop(slot);
        conn.send(&message)?;
        Ok(call)
    }

    /// 파일 하나를 쓰는 짧은 일(`beats`·`scout`·`inspect`).
    fn on_file(&self, kind: &str, path: &Path, mut extra: Value) -> Result<(Call, Value), Failure> {
        let mut list: Vec<Entry> = Vec::new();
        let source = files::add(&mut list, &self.hashes, path).map_err(local)?;
        extra["type"] = json!(kind);
        extra["job"] = json!(new_id());
        extra["files"] = json!(list);
        extra["source"] = json!(source);
        let call = self.call(extra)?;
        let done = call.finish()?;
        Ok((call, done))
    }
}

/// 결과 파일을 크기·해시를 맞춰 보고 `dest`로 옮긴다.
pub fn take_file(done: &Value, dest: &Path) -> Result<(), Failure> {
    let e: Entry = serde_json::from_value(done["files"][0].clone()).map_err(|_| Failure::new("CORE_RESULT_INVALID", "코어의 결과에 파일이 없다"))?;
    let from = Path::new(&e.path);
    let size = std::fs::metadata(from).map(|m| m.len()).map_err(|x| Failure::new("CORE_RESULT_INVALID", format!("결과 파일이 없다: {x}")))?;
    if size != e.bytes || files::sha256_file(from).map_err(local)? != e.sha256 {
        return Err(Failure::new("CORE_RESULT_INVALID", "결과 파일의 크기나 해시가 다르다"));
    }
    if std::fs::rename(from, dest).is_err() {
        std::fs::copy(from, dest).map_err(|x| local(x.into()))?;
    }
    Ok(())
}

/// 소재 주소·경로를 이 PC의 파일로 — 원격은 받아 둔다. 상대 경로는 지금 폴더 기준(한 프로세스일 때와 같다).
fn source_file(src: &str) -> anyhow::Result<PathBuf> {
    if src.starts_with("http://") || src.starts_with("https://") {
        media::resolve_source(src, Path::new("."))
    } else {
        Ok(PathBuf::from(src))
    }
}

/// 엔진을 부르는 자리 — 같은 프로세스이거나 코어.
pub enum Engine {
    Local,
    Core(Box<Client>),
}

impl Engine {
    pub fn is_local(&self) -> bool {
        matches!(self, Engine::Local)
    }

    /// 코어를 뒤에서 미리 띄운다 — 기다리지 않는다. 한 프로세스면 아무것도 하지 않는다.
    pub fn warm(self: &Arc<Self>) {
        let Engine::Core(c) = &**self else { return };
        if c.warming.swap(true, Ordering::AcqRel) {
            return;
        }
        let engine = self.clone();
        std::thread::spawn(move || {
            let Engine::Core(c) = &*engine else { return };
            c.warm();
            c.warming.store(false, Ordering::Release);
        });
    }

    /// 전체 n번째 프레임을 `out`에 PNG로 쓴다.
    pub fn frame(&self, doc: &VideoDoc, base: &Path, n: u32, out: &Path) -> ApiResult<()> {
        let Engine::Core(c) = self else { return core::frame(doc.clone(), base, n, out).map_err(ApiError::internal) };
        let (doc, list) = files::pack(doc, base, &c.hashes).map_err(ApiError::internal)?;
        let call = c.call(json!({"type": "frame", "job": new_id(), "files": list, "doc": doc, "frame": n})).map_err(Failure::api)?;
        let done = call.finish().map_err(Failure::api)?;
        take_file(&done, out).map_err(Failure::api)?;
        let _ = call.send("close");
        Ok(())
    }

    /// 박자 뽑기(`beat::detect`와 같은 약속).
    pub fn beats(&self, path: &str, start: f64, dur: f64, mode: Mode, min_confidence: f64) -> anyhow::Result<Option<Beats>> {
        let Engine::Core(c) = self else { return beat::detect(path, start, dur, mode, min_confidence) };
        let mode = match mode {
            Mode::Auto => "auto",
            Mode::Grid => "grid",
            Mode::Onset => "onset",
        };
        let file = source_file(path)?;
        anyhow::ensure!(file.is_file(), "오디오를 디코드하지 못했다: {path}");
        let (call, done) = c.on_file("beats", &file, json!({"start": start, "duration": dur, "mode": mode, "minConfidence": min_confidence})).map_err(|f| anyhow::anyhow!(f.message))?;
        let _ = call.send("close");
        let r = &done["result"];
        if r["found"] != true {
            return Ok(None);
        }
        Ok(Some(Beats {
            times: serde_json::from_value(r["times"].clone())?,
            bpm: r["bpm"].as_f64(),
            confidence: r["confidence"].as_f64().unwrap_or(0.0),
            kind: if r["kind"] == "grid" { "grid" } else { "onset" },
        }))
    }

    /// 쓸 만한 구간(`core::scout`와 같은 값). `sheet`에 접촉 시트를 둔다.
    pub fn scout(&self, src: &str, length: f64, max: usize, sheet: Option<&Path>) -> ApiResult<Value> {
        let failed = |e: anyhow::Error| ApiError::bad("SCOUT_FAILED", format!("{e:#}"));
        let Engine::Core(c) = self else { return core::scout(src, length, max, sheet).map_err(failed) };
        let file = source_file(src).map_err(failed)?;
        if !file.is_file() {
            return Err(ApiError::bad("SCOUT_FAILED", format!("파일이 없다: {src}")));
        }
        let (call, done) = c.on_file("scout", &file, json!({"length": length, "max": max, "sheet": sheet.is_some()})).map_err(Failure::api)?;
        let mut v = done["result"].clone();
        if let Some(png) = sheet.filter(|_| v["sheetError"].is_null()) {
            take_file(&done, png).map_err(Failure::api)?;
        }
        let _ = call.send("close");
        if v["rows"].is_null() && sheet.is_some() && v["sheetError"].is_null() {
            v["sheetError"] = json!("시트가 오지 않았다");
        }
        Ok(v)
    }

    /// 결과 검사(`core::inspect`와 같은 값).
    pub fn inspect(&self, path: &Path) -> ApiResult<Value> {
        let Engine::Core(c) = self else { return core::inspect(&path.to_string_lossy()).map_err(|e| ApiError::bad("INSPECT_FAILED", format!("{e:#}"))) };
        let (call, done) = c.on_file("inspect", path, json!({})).map_err(Failure::api)?;
        let _ = call.send("close");
        Ok(done["result"].clone())
    }
}

/// `VIDEO_CORE_COMMAND` — 글자 배열 JSON. 없거나 비었으면 `None`, 꼴이 틀리면 까닭.
pub fn command_from_env() -> anyhow::Result<Option<Vec<String>>> {
    let Some(v) = std::env::var_os("VIDEO_CORE_COMMAND").filter(|v| !v.is_empty()) else { return Ok(None) };
    let list: Vec<String> = v.to_str().and_then(|s| serde_json::from_str(s).ok()).unwrap_or_default();
    anyhow::ensure!(list.first().is_some_and(|p| !p.is_empty()), "VIDEO_CORE_COMMAND는 글자 배열 JSON이어야 한다(예: [\"/path/video\",\"core\"])");
    Ok(Some(list))
}
