//! 콘솔·코어 두 프로세스 시험 — 같은 결과, 취소·끊김·판 다름·목록 밖 파일, 파일을 옮기는 연결 프로그램, `core --job`.
//! 연결 프로그램은 시험 안의 작은 python 스크립트다(파일을 다른 폴더로 옮기고 `path`를 바꾼다).
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const BIN: &str = env!("CARGO_BIN_EXE_video");

fn font() -> String {
    format!("{}/../assets/fonts/NotoSansKR-ksx1001.woff2", env!("CARGO_MANIFEST_DIR"))
}

fn ffmpeg(args: &[&str], dir: &Path) {
    assert!(Command::new("ffmpeg").args(["-y", "-v", "error"]).args(args).current_dir(dir).status().unwrap().success(), "{args:?}");
}

/// 시험마다 따로 쓰는 폴더 — 영상(소리 포함) 4초와 JPG 한 장.
fn workdir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("video-core-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    ffmpeg(&["-f", "lavfi", "-i", "testsrc2=size=320x568:rate=30:duration=4", "-f", "lavfi", "-i", "aevalsrc=0.8*sin(2*PI*440*t)*lt(mod(t\\,0.5)\\,0.05):d=4", "-shortest", "-pix_fmt", "yuv420p", "-movflags", "+faststart", "clip.mp4"], &d);
    ffmpeg(&["-f", "lavfi", "-i", "testsrc=size=64x64", "-frames:v", "1", "pic.jpg"], &d);
    d
}

/// 소재(4초)보다 긴 문서는 느리게 튼다.
fn doc(clip: &str, seconds: f64) -> Value {
    let speed = (3.5 / seconds).min(1.0);
    json!({
        "version": 1, "fps": 30, "width": 320, "height": 568,
        "theme": {"font": {"display": font()}},
        "sources": {"clip": {"kind": "video", "path": clip}, "pic": {"kind": "image", "path": "pic.jpg"}},
        "audio": [{"source": "clip", "out": 1.0}],
        "scenes": [{"id": "s1", "seconds": seconds, "background": {"clip": {"source": "clip", "in": 0, "speed": speed}},
            "elements": [
                {"id": "t", "kind": "text", "value": "두 프로세스", "box": {"x": 10, "y": 200, "w": 300, "h": 120}, "style": {"font": "display", "size": 40, "color": "#ffffff", "align": "center"}},
                {"id": "p", "kind": "image", "source": "pic", "box": {"x": 100, "y": 380, "w": 120, "h": 120}}
            ]}]
    })
}

struct Server {
    child: Child,
    port: u16,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// `dir`을 기준·데이터 폴더로 서버를 띄운다. `core`가 있으면 `VIDEO_CORE_COMMAND`.
fn start(dir: &Path, data: &str, core: Option<Value>) -> Server {
    start_with(dir, data, core, &[])
}

fn start_with(dir: &Path, data: &str, core: Option<Value>, env: &[(&str, &str)]) -> Server {
    let mut c = Command::new(BIN);
    c.args(["serve", "--port", "0", "--no-mcp", "--base"]).arg(dir).arg("--data").arg(dir.join(data)).current_dir(dir);
    c.env("VIDEO_FORCE_CPU", "1").env_remove("VIDEO_CORE_COMMAND").env_remove("VIDEO_CORE_WORK").env_remove("VIDEO_DATA_DIR").env_remove("VIDEO_CACHE_DIR");
    c.env_remove("VIDEO_CORE_IDLE_SECONDS").envs(env.iter().copied());
    if let Some(v) = core {
        c.env("VIDEO_CORE_COMMAND", v.to_string());
    }
    let mut child = c.stderr(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap();
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let port = lines.by_ref().map_while(Result::ok).find_map(|l| l.strip_prefix("REST http://127.0.0.1:")?.split('/').next()?.parse().ok()).expect("서버가 뜨지 않았다");
    std::thread::spawn(move || lines.map_while(Result::ok).for_each(|l| eprintln!("{l}")));
    Server { child, port }
}

fn plain() -> Value {
    json!([BIN, "core"])
}

fn api(sv: &Server, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
    let mut s = TcpStream::connect(("127.0.0.1", sv.port)).unwrap();
    let b = body.map(|v| v.to_string()).unwrap_or_default();
    write!(s, "{method} /video/apis{path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len()).unwrap();
    let mut out = Vec::new();
    s.read_to_end(&mut out).unwrap();
    let text = String::from_utf8_lossy(&out);
    let status = text.split_whitespace().nth(1).unwrap().parse().unwrap();
    let body = text.split_once("\r\n\r\n").map(|x| x.1).unwrap_or("");
    (status, serde_json::from_str(body).unwrap_or(Value::Null))
}

fn post(sv: &Server, path: &str, body: Value) -> (u16, Value) {
    api(sv, "POST", path, Some(&body))
}

fn submit(sv: &Server, body: Value) -> String {
    let (s, v) = post(sv, "/renders", body);
    assert_eq!(s, 202, "{v}");
    v["id"].as_str().unwrap().to_string()
}

fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let t0 = Instant::now();
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(t0.elapsed() < Duration::from_secs(120), "기다리다 끝났다: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn job(sv: &Server, id: &str) -> Value {
    api(sv, "GET", &format!("/renders/{id}"), None).1
}

fn wait_done(sv: &Server, id: &str) -> Value {
    until("렌더 끝", || Some(job(sv, id)).filter(|v| matches!(v["status"].as_str(), Some("COMPLETED" | "FAILED" | "CANCELLED"))))
}

fn wait_running(sv: &Server, id: &str) {
    until("렌더 진행", || (job(sv, id)["progress"].as_f64()? > 0.0).then_some(()));
}

/// 살아 있는 프로세스 (pid, 부모, 명령줄).
fn processes() -> Vec<(u32, u32, String)> {
    // /proc은 맥에 없다. `ww`는 긴 명령줄이 잘리지 않게 한다.
    let o = Command::new("ps").args(["-axww", "-o", "pid=,ppid=,state=,command="]).output().unwrap();
    assert!(o.status.success(), "ps: {}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .filter_map(|line| {
            let field = |s: &'_ str| s.trim_start().split_once(' ').map(|(a, b)| (a.to_owned(), b.to_owned()));
            let (pid, rest) = field(line)?;
            let (parent, rest) = field(&rest)?;
            let (state, cmd) = field(&rest)?;
            (!state.starts_with('Z')).then_some((pid.parse().ok()?, parent.parse().ok()?, cmd.trim_start().to_owned()))
        })
        .collect()
}

fn ffmpegs(dir: &Path) -> Vec<String> {
    let d = dir.to_string_lossy().into_owned();
    processes().into_iter().map(|p| p.2).filter(|c| c.contains("ffmpeg") && c.contains(&d)).collect()
}

fn children(pid: u32) -> Vec<u32> {
    processes().into_iter().filter(|p| p.1 == pid).map(|p| p.0).collect()
}

fn framemd5(path: &str) -> String {
    let o = Command::new("ffmpeg").args(["-v", "error", "-i", path, "-map", "0:v", "-f", "framemd5", "-"]).output().unwrap();
    assert!(o.status.success() && !o.stdout.is_empty());
    String::from_utf8(o.stdout).unwrap()
}

#[test]
fn 한_프로세스와_두_프로세스의_결과가_같고_렌더_중에_미리보기가_온다() {
    let d = workdir("same");
    let one = start(&d, "one", None);
    let two = start(&d, "two", Some(plain()));
    let document = doc("clip.mp4", 2.0);

    let png = |sv: &Server| {
        let (s, v) = post(sv, "/frames", json!({"document": document, "at": 1.0}));
        assert_eq!(s, 200, "{v}");
        std::fs::read(v["png"].as_str().unwrap()).unwrap()
    };
    assert!(png(&one) == png(&two), "프레임 PNG가 다르다");

    let render = |sv: &Server| {
        let v = wait_done(sv, &submit(sv, json!({"document": document})));
        assert_eq!(v["status"], "COMPLETED", "{v}");
        v
    };
    let (a, b) = (render(&one), render(&two));
    assert_eq!(framemd5(a["result"]["file"]["path"].as_str().unwrap()), framemd5(b["result"]["file"]["path"].as_str().unwrap()));
    assert_eq!(a["result"]["beats"], b["result"]["beats"]);
    assert_eq!(b["result"]["encode"]["device"], "cpu");

    for (path, body) in [("/beats", json!({"source": "clip.mp4"})), ("/trailers/scout", json!({"source": "clip.mp4", "length": 1, "sheet": false}))] {
        assert_eq!(post(&one, path, body.clone()), post(&two, path, body), "{path}");
    }
    let inspect = |sv: &Server, v: &Value| api(sv, "GET", &format!("/renders/{}/inspection", v["id"].as_str().unwrap()), None);
    assert_eq!(inspect(&one, &a), inspect(&two, &b));
    let missing = json!({"source": "없는.mp4"});
    assert_eq!(post(&one, "/beats", missing.clone()).0, post(&two, "/beats", missing).0);

    let long = submit(&two, json!({"document": doc("clip.mp4", 120.0)}));
    wait_running(&two, &long);
    png(&two);
    assert_eq!(job(&two, &long)["status"], "RENDERING", "미리보기가 렌더를 기다렸다");
    assert_eq!(api(&two, "DELETE", &format!("/renders/{long}"), None).0, 200);
    let folder = d.join("two/core-work").join(&long);
    until("취소 뒤 정리", || (ffmpegs(&d).is_empty() && !folder.exists()).then_some(()));
    assert_eq!(job(&two, &long)["status"], "CANCELLED");

    let (s, v) = post(&one, "/renders", json!({"document": document, "target": "pc2"}));
    assert_eq!((s, v["error"]["code"].as_str()), (400, Some("CORE_TARGET_UNAVAILABLE")), "{v}");
    let v = wait_done(&two, &submit(&two, json!({"document": document, "target": "pc2"})));
    assert!(v["status"] == "FAILED" && v["error"].as_str().unwrap().contains("target"), "{v}");
}

#[test]
fn 콘솔을_죽이면_남는_것이_없고_코어를_죽이면_작업이_실패하고_다음은_새_코어가_한다() {
    let d = workdir("kill");
    let mut sv = start(&d, "data", Some(plain()));
    let id = submit(&sv, json!({"document": doc("clip.mp4", 300.0)}));
    wait_running(&sv, &id);
    let cores = children(sv.child.id());
    assert_eq!(cores.len(), 1, "{cores:?}");
    assert!(Command::new("kill").args(["-9", &cores[0].to_string()]).status().unwrap().success());
    let v = wait_done(&sv, &id);
    assert!(v["status"] == "FAILED" && v["error"].as_str().unwrap().contains("코어가 끝났다"), "{v}");
    let next = wait_done(&sv, &submit(&sv, json!({"document": doc("clip.mp4", 1.0)})));
    assert_eq!(next["status"], "COMPLETED", "{next}");

    let id = submit(&sv, json!({"document": doc("clip.mp4", 300.0)}));
    wait_running(&sv, &id);
    let cores = children(sv.child.id());
    sv.child.kill().unwrap();
    sv.child.wait().unwrap();
    until("코어·ffmpeg 종료", || (processes().iter().all(|p| !cores.contains(&p.0)) && ffmpegs(&d).is_empty()).then_some(()));
    // `video core`는 이어 줄 것이 없다.
    let again = start(&d, "data", Some(plain()));
    let v = wait_done(&again, &id);
    assert!(v["status"] == "FAILED" && v["error"].as_str().unwrap().contains("서버가 다시 떠서"), "{v}");
}

fn python(dir: &Path, name: &str, code: &str) -> String {
    let p = dir.join(name);
    std::fs::write(&p, code).unwrap();
    p.to_string_lossy().into_owned()
}

#[test]
fn 판이_다르거나_결과_해시가_다르면_실패한다() {
    let d = workdir("bad");
    let old = start(&d, "old", Some(json!(["sh", "-c", r#"read x; echo '{"type":"ready","protocol":1,"version":"0.0.0"}'; cat >/dev/null"#])));
    let (s, v) = post(&old, "/frames", json!({"document": doc("clip.mp4", 1.0), "at": 0}));
    assert_eq!(v["error"]["code"], "CORE_VERSION_MISMATCH", "{s} {v}");

    let liar = python(
        &d,
        "liar.py",
        r#"import json, os, sys
size = os.path.getsize(sys.argv[0]) + int(sys.argv[1])
for line in sys.stdin:
    m = json.loads(line)
    if m["type"] == "hello":
        print(json.dumps({"type": "ready", "protocol": m["protocol"], "version": m["version"]}), flush=True)
    elif "doc" in m:
        f = {"sha256": "0" * 64, "bytes": size, "path": sys.argv[0]}
        print(json.dumps({"type": "done", "job": m["job"], "files": [f], "result": {}}), flush=True)
"#,
    );
    // 크기가 틀린 것과, 크기는 맞고 해시만 틀린 것을 따로 본다.
    for (data, off) in [("size", "1"), ("hash", "0")] {
        let sv = start(&d, data, Some(json!(["python3", liar, off])));
        let v = wait_done(&sv, &submit(&sv, json!({"document": doc("clip.mp4", 1.0)})));
        assert!(v["status"] == "FAILED" && v["error"].as_str().unwrap().contains("해시"), "{data}: {v}");
    }
}

/// `video core`에 줄을 넣고 답(진행 제외)을 모은다.
fn talk(lines: &[Value]) -> Vec<Value> {
    let mut c = Command::new(BIN).arg("core").stdin(Stdio::piped()).stdout(Stdio::piped()).env("VIDEO_FORCE_CPU", "1").env_remove("VIDEO_CORE_WORK").spawn().unwrap();
    let mut si = c.stdin.take().unwrap();
    let mut out = BufReader::new(c.stdout.take().unwrap()).lines();
    let mut got = Vec::new();
    for l in lines {
        writeln!(si, "{l}").unwrap();
        let v: Value = serde_json::from_str(&out.next().unwrap().unwrap()).unwrap();
        got.push(v);
    }
    drop(si);
    assert!(c.wait().unwrap().success());
    got
}

#[test]
fn 코어는_목록에_없는_파일과_모르는_일을_거절한다() {
    let d = workdir("listed");
    let clip = d.join("clip.mp4").to_string_lossy().into_owned();
    let mut lines = vec![json!({"type": "hello", "protocol": 1, "version": "0.1.0"})];
    for path in [clip.as_str(), "clip.mp4", "http://127.0.0.1:9/a.mp4", "sha256:00"] {
        let doc = json!({"version": 1, "fps": 30, "width": 64, "height": 64, "sources": {"c": {"kind": "video", "path": path}}, "scenes": [{"id": "s", "seconds": 1}]});
        lines.push(json!({"type": "frame", "job": "a", "files": [], "doc": doc, "frame": 0}));
    }
    lines.push(json!({"type": "beats", "job": "b", "files": [], "source": clip, "start": 0, "duration": 1, "mode": "auto", "minConfidence": 0.5}));
    lines.push(json!({"type": "frame", "job": "c", "target": "x", "files": []}));
    lines.push(json!({"type": "attach", "job": "d"}));
    lines.push(json!({"type": "explode", "job": "e", "files": []}));
    let got = talk(&lines);
    assert_eq!(got[0]["type"], "ready");
    let codes: Vec<&str> = got[1..].iter().map(|v| v["code"].as_str().unwrap_or("-")).collect();
    assert_eq!(codes, ["FILE_NOT_LISTED", "FILE_NOT_LISTED", "FILE_NOT_LISTED", "FILE_NOT_LISTED", "FILE_NOT_LISTED", "TARGET_UNKNOWN", "JOB_UNKNOWN", "UNKNOWN_TYPE"], "{got:?}");
}

/// 파일을 「다른 PC」 폴더로 옮기고 경로를 바꿔 넘기는 연결 프로그램. 렌더는 `core --job`으로 따로 띄워 콘솔이 다시 떠도 이어 준다.
const CONNECTOR: &str = r#"
import hashlib, json, os, shutil, subprocess, sys, threading, time
remote, video = sys.argv[1], sys.argv[2]
lock = threading.Lock()
core = subprocess.Popen([video, "core"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)

def say(m):
    with lock:
        print(json.dumps(m), flush=True)

def saw(text):
    with open(os.path.join(remote, "core-saw.log"), "a") as f:
        f.write(text + "\n")

def bring_back(m):
    for f in m.get("files", []):
        back = os.path.join(remote, "back")
        os.makedirs(back, exist_ok=True)
        to = os.path.join(back, f["sha256"])
        shutil.copyfile(f["path"], to)
        f["path"] = to
    say(m)

def relay():
    for line in core.stdout:
        bring_back(json.loads(line))

def watch(job):
    d = os.path.join(remote, "jobs", job)
    total = json.load(open(os.path.join(d, "total")))
    while True:
        try:
            result = json.load(open(os.path.join(d, "result.json")))
            break
        except (OSError, ValueError):
            pass
        try:
            last = open(os.path.join(d, "progress")).read().split("\n")[-2]
            say({"type": "progress", "job": job, "done": int(json.loads(last)["progress"] * total), "total": total})
        except (OSError, IndexError, ValueError):
            pass
        time.sleep(0.1)
    if "error" in result:
        say({"type": "failed", "job": job, **result["error"]})
        return
    out = os.path.join(d, "out", "video.mp4")
    data = open(out, "rb").read()
    bring_back({"type": "done", "job": job, "result": result,
                "files": [{"sha256": hashlib.sha256(data).hexdigest(), "bytes": len(data), "path": out}]})

threading.Thread(target=relay, daemon=True).start()
for line in sys.stdin:
    m = json.loads(line)
    target = m.pop("target", None)
    if target:
        with open(os.path.join(remote, "targets.log"), "a") as f:
            f.write(m["type"] + " " + target + "\n")
    for f in m.get("files", []):
        os.makedirs(os.path.join(remote, "files"), exist_ok=True)
        to = os.path.join(remote, "files", f["sha256"])
        if not os.path.exists(to):
            shutil.copyfile(f["path"], to)
        f["path"] = os.path.join("..", "..", "files", f["sha256"]) if m["type"] == "render" else to
    d = os.path.join(remote, "jobs", m.get("job", "-"))
    if m["type"] == "render":
        os.makedirs(d)
        saw(json.dumps(m))
        with open(os.path.join(d, "input.json"), "w") as f:
            json.dump(m, f)
        with open(os.path.join(d, "total"), "w") as f:
            json.dump(sum(round(s["seconds"] * m["doc"]["fps"]) for s in m["doc"]["scenes"]), f)
        subprocess.Popen([video, "core", "--job", d], stdout=open(os.path.join(d, "progress"), "w"),
                         stderr=open(os.path.join(d, "log"), "w"), start_new_session=True)
        threading.Thread(target=watch, args=(m["job"],), daemon=True).start()
    elif m["type"] == "attach" and os.path.exists(os.path.join(d, "input.json")):
        threading.Thread(target=watch, args=(m["job"],), daemon=True).start()
    elif m["type"] == "close" and os.path.isdir(d):
        shutil.rmtree(d)
    else:
        saw(json.dumps(m))
        core.stdin.write(json.dumps(m) + "\n")
        core.stdin.flush()
"#;

/// 어떤 GET에도 `file`을 주는 서버.
fn serve_file(file: PathBuf) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let body = std::fs::read(&file).unwrap();
            std::thread::spawn(move || {
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut line = String::new();
                while r.read_line(&mut line).is_ok_and(|n| n > 2) {
                    line.clear();
                }
                let mut w = s;
                let _ = write!(w, "HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).and_then(|_| w.write_all(&body));
            });
        }
    });
    port
}

#[test]
fn 파일을_옮기는_연결_프로그램을_거쳐도_렌더되고_콘솔이_다시_떠도_이어_받는다() {
    let d = workdir("move");
    let remote = d.join("remote");
    std::fs::create_dir_all(&remote).unwrap();
    let port = serve_file(d.join("clip.mp4"));
    let url = format!("http://127.0.0.1:{port}/a.mp4");
    let script = python(&d, "connector.py", CONNECTOR);
    let command = json!(["python3", script, remote, BIN]);

    let mut sv = start(&d, "data", Some(command.clone()));
    let (s, v) = post(&sv, "/frames", json!({"document": doc(&url, 1.0), "at": 0.5}));
    assert_eq!(s, 200, "{v}");
    for clip in ["clip.mp4", url.as_str()] {
        let v = wait_done(&sv, &submit(&sv, json!({"document": doc(clip, 1.0), "target": "pc-2"})));
        assert_eq!(v["status"], "COMPLETED", "{v}");
        assert_eq!(v["result"]["beats"]["source"], "none");
    }
    assert_eq!(std::fs::read_to_string(remote.join("targets.log")).unwrap(), "render pc-2\nrender pc-2\n");

    let id = submit(&sv, json!({"document": doc(&url, 120.0), "target": "pc-2"}));
    wait_running(&sv, &id);
    sv.child.kill().unwrap();
    sv.child.wait().unwrap();
    let again = start(&d, "data", Some(command));
    let v = wait_done(&again, &id);
    assert_eq!(v["status"], "COMPLETED", "{v}");
    assert_eq!(v["frames"], 3600);
    assert!(Path::new(v["result"]["file"]["path"].as_str().unwrap()).is_file());

    let saw = std::fs::read_to_string(remote.join("core-saw.log")).unwrap();
    assert!(!saw.contains("127.0.0.1") && !saw.contains("clip.mp4") && !saw.contains("pic.jpg") && !saw.contains("assets/fonts") && !saw.contains("/data/cache"), "콘솔 쪽 경로가 코어에 갔다: {saw}");
    assert_eq!(std::fs::read_to_string(remote.join("targets.log")).unwrap().lines().last().unwrap(), "attach pc-2");
}

#[test]
fn 일_폴더_코어는_성공과_실패를_파일과_종료_코드로_낸다() {
    let d = workdir("job");
    std::fs::write(d.join("doc.json"), doc("clip.mp4", 1.0).to_string()).unwrap();
    let o = Command::new(BIN).args(["files", "doc.json"]).current_dir(&d).output().unwrap();
    let files: Value = serde_json::from_slice(&o.stdout).unwrap();
    let files = files["files"].as_array().unwrap().clone();
    assert_eq!(files.len(), 3, "서체·영상·PNG로 푼 이미지: {files:?}");
    let name = |end: &str| format!("sha256:{}", files.iter().find(|f| f["path"].as_str().unwrap().ends_with(end)).unwrap()["sha256"].as_str().unwrap());
    let mut document = doc("", 1.0);
    document["theme"]["font"]["display"] = json!(name(".woff2"));
    document["sources"]["clip"]["path"] = json!(name("clip.mp4"));
    document["sources"]["pic"]["path"] = json!(name(".png"));
    let input = json!({"type": "render", "job": "j", "files": files, "doc": document, "quality": {"name": "standard", "x264Preset": "veryfast", "crf": 16}, "beats": null});

    let run = |name: &str, input: &Value| {
        let job = d.join(name);
        std::fs::create_dir_all(&job).unwrap();
        std::fs::write(job.join("input.json"), input.to_string()).unwrap();
        let o = Command::new(BIN).args(["core", "--job"]).arg(&job).env("VIDEO_FORCE_CPU", "1").output().unwrap();
        for line in String::from_utf8_lossy(&o.stdout).lines() {
            let v: Value = serde_json::from_str(line).unwrap();
            assert!(v["progress"].as_f64().is_some() && v.as_object().unwrap().len() == 1, "{line}");
        }
        let result: Value = serde_json::from_str(&std::fs::read_to_string(job.join("result.json")).unwrap()).unwrap();
        (o.status.success(), result, job.join("out/video.mp4"))
    };
    let (ok, result, mp4) = run("ok", &input);
    assert!(ok && mp4.is_file() && result["encode"]["device"] == "cpu", "{result}");
    let mut bad = input.clone();
    bad["files"] = json!([]);
    let (ok, result, mp4) = run("bad", &bad);
    assert!(!ok && !mp4.exists() && result["error"]["code"] == "FILE_NOT_LISTED", "{result}");
}

/// 콘솔·코어를 나누기 전 판이 데이터 폴더에 쓴 파일 모양 그대로.
#[test]
fn 앞_판의_문서_템플릿_렌더_기록을_그대로_연다() {
    let d = workdir("old");
    let at = "2026-12-01T00:00:00.000Z";
    let video = |title: &str| {
        json!({"version": 1, "fps": 30, "width": 320, "height": 568, "theme": {"font": {"display": font()}},
            "sources": {"pic": {"kind": "image", "path": "pic.jpg"}},
            "scenes": [{"id": "s1", "seconds": 1, "elements": [
                {"id": "t", "kind": "text", "value": title, "box": {"x": 10, "y": 200, "w": 300, "h": 120}, "style": {"font": "display", "size": 40, "color": "#ffffff"}},
                {"id": "p", "kind": "image", "source": "pic", "box": {"x": 100, "y": 380, "w": 120, "h": 120}}
            ]}]})
    };
    let put = |path: &str, v: Value| {
        let p = d.join("data").join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, serde_json::to_string_pretty(&v).unwrap()).unwrap();
    };
    let version = |n: u32| json!({"version": n, "createdAt": at, "note": null, "revertOf": null});
    put("documents/d1/index.json", json!({"id": "d1", "name": "앞 판 문서", "latest": 2, "createdAt": at, "updatedAt": at, "versions": [version(1), version(2)]}));
    put("documents/d1/v1.json", video("하나"));
    put("documents/d1/v2.json", video("둘"));
    put("templates/card.json", json!({"name": "card", "description": null, "repeatScene": null, "params": ["title"], "sample": {"data": {"title": "견본"}},
        "createdAt": at, "updatedAt": at, "document": video("{{title}}")}));
    put("renders/abc.json", json!({"id": "abc", "status": "COMPLETED", "progress": 1.0, "error": null, "documentId": "d1", "version": 2,
        "quality": {"name": "standard", "x264Preset": "veryfast", "crf": 16}, "frames": 30, "fps": 30, "timeline": {"fps": 30, "scenes": []},
        "createdAt": at, "updatedAt": at, "result": {"videoSeconds": 1.0}}));
    for core in [None, Some(plain())] {
        let sv = start(&d, "data", core);
        let get = |path: &str| {
            let (s, v) = api(&sv, "GET", path, None);
            assert_eq!(s, 200, "{path}: {v}");
            v
        };
        assert_eq!(get("/documents/d1")["document"], video("둘"));
        assert_eq!(get("/documents/d1?version=1")["document"], video("하나"));
        assert_eq!(get("/templates/card")["document"], video("{{title}}"));
        let v = job(&sv, "abc");
        assert_eq!((v["status"].as_str(), v["result"]["videoSeconds"].as_f64()), (Some("COMPLETED"), Some(1.0)), "{v}");
        let done = wait_done(&sv, &submit(&sv, json!({"documentId": "d1", "version": 1})));
        assert_eq!(done["status"], "COMPLETED", "{done}");
        let (s, v) = post(&sv, "/templates/card/renders", json!({"data": {"title": "새 판"}}));
        assert_eq!(s, 202, "{v}");
        let done = wait_done(&sv, v["id"].as_str().unwrap());
        assert_eq!(done["status"], "COMPLETED", "{done}");
    }
}

/// 콘솔의 자식 가운데 코어(문서를 재는 ffmpeg·ffprobe는 뺀다).
fn cores(sv: &Server) -> Vec<u32> {
    processes().into_iter().filter(|p| p.1 == sv.child.id() && !p.2.contains("ffmpeg") && !p.2.contains("ffprobe")).map(|p| p.0).collect()
}

fn document(sv: &Server) -> String {
    let (s, v) = post(sv, "/documents", json!({"name": "문서", "document": doc("clip.mp4", 1.0)}));
    assert_eq!(s, 201, "{v}");
    v["id"].as_str().unwrap().to_string()
}

fn open_settings(sv: &Server, id: &str) {
    let (s, v) = api(sv, "GET", &format!("/documents/{id}/settings"), None);
    assert_eq!(s, 200, "{v}");
}

/// 띄울 때마다 `log`에 한 줄 적고 `delay`초 뒤에 `ready`를 보낼 수 있게 되는 코어.
fn slow_core(log: &Path, delay: u32) -> Value {
    json!(["sh", "-c", format!("echo start >> '{}'; sleep {delay}; exec '{BIN}' core", log.display())])
}

#[test]
fn 문서를_열면_코어가_하나_미리_뜨고_그_코어가_일한다() {
    let d = workdir("warm");
    let log = d.join("starts");
    let sv = start(&d, "data", Some(slow_core(&log, 2)));
    let id = document(&sv);
    assert!(cores(&sv).is_empty() && !log.exists(), "문서를 열기 전에 떴다");

    let t0 = Instant::now();
    open_settings(&sv, &id);
    open_settings(&sv, &id);
    assert!(t0.elapsed() < Duration::from_secs(2), "설정의 답이 코어를 기다렸다");
    until("미리 띄움", || (cores(&sv).len() == 1).then_some(()));
    let warm = cores(&sv);
    // 띄우는 중에 온 일 여럿.
    std::thread::scope(|sc| {
        for n in 0..3 {
            let sv = &sv;
            sc.spawn(move || {
                let (s, v) = post(sv, "/frames", json!({"document": doc("clip.mp4", 1.0), "at": n as f64 / 10.0}));
                assert_eq!(s, 200, "{v}");
            });
        }
    });
    assert_eq!(cores(&sv), warm);
    assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 1);

    // 도중에 죽으면 다음 일이 새 코어에서 끝난다.
    assert!(Command::new("kill").args(["-9", &warm[0].to_string()]).status().unwrap().success());
    until("죽은 코어", || cores(&sv).is_empty().then_some(()));
    std::thread::sleep(Duration::from_millis(500));
    let (s, v) = post(&sv, "/frames", json!({"document": doc("clip.mp4", 1.0), "at": 0.5}));
    assert_eq!(s, 200, "{v}");
    assert_ne!(cores(&sv), warm);
}

#[test]
fn 화면을_열어_띄운_코어는_쉬면_내려가고_화면의_되읽기는_붙잡지_않는다() {
    let d = workdir("idle");
    std::fs::create_dir_all(d.join("screen")).unwrap();
    std::fs::write(d.join("screen/index.html"), "<p>화면</p>").unwrap();
    std::fs::write(d.join("screen/app.js"), "//").unwrap();
    let screen = d.join("screen").to_string_lossy().into_owned();
    let sv = start_with(&d, "data", Some(plain()), &[("VIDEO_EDITOR_DIR", &screen), ("VIDEO_CORE_IDLE_SECONDS", "3")]);
    let fetch = |line: &str| {
        let mut s = TcpStream::connect(("127.0.0.1", sv.port)).unwrap();
        write!(s, "{line} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").unwrap();
        s.read_to_end(&mut Vec::new()).unwrap();
    };
    fetch("HEAD /");
    fetch("GET /app.js");
    std::thread::sleep(Duration::from_millis(500));
    assert!(cores(&sv).is_empty(), "화면 HTML의 GET이 아닌데 떴다");
    fetch("GET /");
    until("미리 띄움", || (cores(&sv).len() == 1).then_some(()));
    let reread = || {
        for path in ["/editor/engine", "/editor/threads"] {
            assert_eq!(api(&sv, "GET", path, None).0, 200);
        }
    };
    until("쉰 코어가 내려감", || {
        reread();
        cores(&sv).is_empty().then_some(())
    });
    for _ in 0..10 {
        reread();
        std::thread::sleep(Duration::from_millis(100));
        assert!(cores(&sv).is_empty(), "되읽기가 코어를 띄웠다");
    }
}

#[test]
fn 코어를_못_띄워도_설정은_바로_답하고_일은_전과_같이_실패한다() {
    let d = workdir("nocore");
    let sv = start(&d, "data", Some(json!(["sh", "-c", "sleep 3; exit 1"])));
    let id = document(&sv);
    let t0 = Instant::now();
    open_settings(&sv, &id);
    assert!(t0.elapsed() < Duration::from_secs(2), "설정의 답이 코어를 기다렸다");
    let (s, v) = post(&sv, "/frames", json!({"document": doc("clip.mp4", 1.0), "at": 0}));
    assert_eq!((s, v["error"]["code"].as_str()), (502, Some("CORE_START_FAILED")), "{v}");
}

#[test]
fn 미리_띄우는_중에_콘솔이_끝나도_코어가_남지_않는다() {
    let d = workdir("leave");
    let log = d.join("starts");
    let mut sv = start(&d, "data", Some(slow_core(&log, 2)));
    let id = document(&sv);
    open_settings(&sv, &id);
    until("띄우는 중", || (cores(&sv).len() == 1).then_some(()));
    let left = cores(&sv);
    assert!(Command::new("kill").args(["-TERM", &sv.child.id().to_string()]).status().unwrap().success());
    sv.child.wait().unwrap();
    until("코어 종료", || processes().iter().all(|p| !left.contains(&p.0)).then_some(()));
}
