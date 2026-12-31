//! 편집기 통합 테스트 — 정적 화면·허용 출처·포트 환경·채팅 반복(가짜 모델 서버)을 서버를 실제로 띄워 확인한다.
//! 모델은 테스트 안의 가짜 Messages 서버로 갈음한다(진짜 모델 API·키를 쓰지 않는다).
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Server {
    child: Child,
    rest: u16,
    dir: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn font() -> String {
    format!("{}/../assets/fonts/NotoSansKR-ksx1001.woff2", env!("CARGO_MANIFEST_DIR"))
}

/// `video serve`를 띄운다. `args`는 포트 인자를 포함하지 않는다 — 포트는 `VIDEO_PORT=0`으로 받는다(환경으로 포트를 받는 길도 함께 확인).
fn start(name: &str, env: &[(&str, &str)]) -> Server {
    let dir = std::env::temp_dir().join(format!("video-editor-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    if !dir.join("clip.mp4").exists() {
        let ok = Command::new("ffmpeg")
            .args(["-y", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=320x568:rate=30:duration=4", "-f", "lavfi", "-i", "sine=frequency=440:duration=4", "-shortest", "-pix_fmt", "yuv420p"])
            .arg(dir.join("clip.mp4"))
            .status()
            .unwrap();
        assert!(ok.success());
    }
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_video"));
    cmd.args(["serve", "--no-mcp", "--base"]).arg(&dir).arg("--data").arg(dir.join("data")).env("VIDEO_PORT", "0").env_remove("ANTHROPIC_API_KEY").env_remove("VIDEO_EDITOR_API_KEY").env_remove("VIDEO_EDITOR_MODEL_PROVIDER").env_remove("VIDEO_ALLOWED_ORIGINS").env_remove("VIDEO_EDITOR_DIR").env_remove("VIDEO_EDITOR_KEY_HELP");
    for (k, v) in env {
        cmd.env(k, v);
    }
    let mut child = cmd.stderr(Stdio::piped()).spawn().unwrap();
    let mut err = BufReader::new(child.stderr.take().unwrap());
    let mut rest = 0u16;
    while rest == 0 {
        let mut l = String::new();
        assert!(err.read_line(&mut l).unwrap() > 0, "서버가 포트를 알리기 전에 끝났다");
        if l.starts_with("REST") {
            rest = l.trim().split("127.0.0.1:").nth(1).unwrap().split('/').next().unwrap().parse().unwrap();
        }
    }
    std::thread::spawn(move || {
        let mut s = String::new();
        while err.read_line(&mut s).unwrap_or(0) > 0 {
            s.clear();
        }
    });
    Server { child, rest, dir }
}

/// (상태, 본문, 헤더 줄들)
fn http(port: u16, method: &str, path: &str, body: Option<&Value>, extra: &[(&str, &str)]) -> (u16, Vec<u8>, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let b = body.map(|b| b.to_string()).unwrap_or_default();
    let host = extra.iter().find(|(k, _)| *k == "Host").map_or("127.0.0.1", |(_, v)| *v);
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n", b.len());
    for (k, v) in extra.iter().filter(|(k, _)| *k != "Host") {
        head += &format!("{k}: {v}\r\n");
    }
    s.write_all(format!("{head}\r\n{b}").as_bytes()).unwrap();
    let mut all = vec![];
    s.read_to_end(&mut all).unwrap();
    let i = all.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
    let heads = String::from_utf8_lossy(&all[..i]).to_string();
    let status = heads.split_whitespace().nth(1).unwrap().parse().unwrap();
    (status, all[i + 4..].to_vec(), heads)
}

fn api(sv: &Server, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
    let (s, b, _) = http(sv.rest, method, &format!("/video/apis{path}"), body, &[]);
    (s, serde_json::from_slice(&b).unwrap_or(Value::Null))
}

fn doc(title: &str) -> Value {
    json!({
        "version": 1, "fps": 30, "width": 320, "height": 568,
        "meta": {"title": title},
        "theme": {"font": {"display": font()}},
        "sources": {"clip": {"kind": "video", "path": "clip.mp4"}},
        "scenes": [{
            "id": "s1", "seconds": 2.0,
            "background": {"clip": {"source": "clip", "in": 0}},
            "elements": [{"id": "t", "kind": "text", "value": title, "box": {"x": 10, "y": 200, "w": 300, "h": 120},
                "style": {"font": "display", "size": 40, "color": "#ffffff", "align": "center"}}]
        }]
    })
}

#[test]
fn 편집기_화면을_엔진이_내고_허용_출처만_받는다() {
    let site = std::env::temp_dir().join(format!("video-editor-site-{}", std::process::id()));
    std::fs::create_dir_all(site.join("assets")).unwrap();
    std::fs::write(site.join("index.html"), "<!doctype html><title>편집기</title><script src=\"./assets/a.js\"></script>").unwrap();
    std::fs::write(site.join("assets/a.js"), "console.log(1)").unwrap();
    std::fs::write(site.join(".secret"), "x").unwrap();
    let sv = start("static", &[("VIDEO_EDITOR_DIR", site.to_str().unwrap()), ("VIDEO_ALLOWED_ORIGINS", "https://proxy.example.com")]);

    // VIDEO_PORT=0으로 포트를 받았다(start가 포트 인자를 안 줬다).
    let (s, b, h) = http(sv.rest, "GET", "/", None, &[]);
    assert_eq!(s, 200);
    assert!(h.to_ascii_lowercase().contains("text/html"), "{h}");
    assert!(String::from_utf8_lossy(&b).contains("./assets/a.js"));
    let (s, _, h) = http(sv.rest, "GET", "/assets/a.js", None, &[]);
    assert_eq!(s, 200);
    assert!(h.to_ascii_lowercase().contains("text/javascript"), "{h}");
    // 폴더 밖·숨김 파일·없는 파일은 내지 않는다.
    for p in ["/assets/../index.html", "/.secret", "/nope.js", "/%2e%2e/etc/passwd"] {
        assert_eq!(http(sv.rest, "GET", p, None, &[]).0, 404, "{p}");
    }
    assert_eq!(http(sv.rest, "POST", "/", Some(&json!({})), &[]).0, 404);

    // 허용 출처가 정해져 있으면 그 Origin만 받는다. 같은 출처(엔진 자신의 화면)도 받고 나머지는 403이다.
    let p = "/video/apis/health";
    assert_eq!(http(sv.rest, "GET", p, None, &[("Origin", "https://proxy.example.com")]).0, 200);
    assert_eq!(http(sv.rest, "GET", p, None, &[("Origin", "https://proxy.example.com/")]).0, 200);
    assert_eq!(http(sv.rest, "GET", p, None, &[("Origin", "https://evil.example")]).0, 403);
    assert_eq!(http(sv.rest, "GET", p, None, &[("Origin", "http://proxy.example.com")]).0, 403);
    assert_eq!(http(sv.rest, "GET", p, None, &[("Origin", "http://127.0.0.1")]).0, 200, "엔진 자신의 화면에서 온 같은 출처");
    // 대신 전달이 허용 출처의 Host를 그대로 넘겨도 받는다. 모르는 Host는 403이다.
    assert_eq!(http(sv.rest, "GET", p, None, &[("Host", "proxy.example.com"), ("Origin", "https://proxy.example.com")]).0, 200);
    assert_eq!(http(sv.rest, "GET", p, None, &[("Host", "evil.example")]).0, 403);
}

#[test]
fn 허용_출처_환경이_없으면_브라우저_출처는_전부_거절한다() {
    let site = std::env::temp_dir().join(format!("video-editor-site2-{}", std::process::id()));
    std::fs::create_dir_all(&site).unwrap();
    std::fs::write(site.join("index.html"), "x").unwrap();
    let sv = start("noorigin", &[("VIDEO_EDITOR_DIR", site.to_str().unwrap())]);
    let p = "/video/apis/health";
    assert_eq!(http(sv.rest, "GET", p, None, &[("Origin", "https://proxy.example.com")]).0, 403);
    assert_eq!(http(sv.rest, "GET", p, None, &[("Origin", "http://localhost:3000")]).0, 403);
    assert_eq!(http(sv.rest, "GET", p, None, &[]).0, 200);
    assert_eq!(http(sv.rest, "GET", p, None, &[("Host", "proxy.example.com")]).0, 403);
}

/// 가짜 모델 서버 — 요청을 기록하고 미리 정한 응답을 차례로 돌려준다.
type Seen = Arc<Mutex<Vec<(String, Value)>>>;

fn fake_model(script: Vec<Value>) -> (u16, Seen) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    (port, serve_model(l, Arc::new(Mutex::new(script))))
}

/// 대본은 도는 중에도 뒤에 더 붙일 수 있다.
fn serve_model(l: TcpListener, script: Arc<Mutex<Vec<Value>>>) -> Seen {
    let seen: Seen = Arc::new(Mutex::new(vec![]));
    let s2 = seen.clone();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut w = s;
            let mut first = String::new();
            r.read_line(&mut first).unwrap();
            let (mut len, mut key) = (0usize, String::new());
            loop {
                let mut h = String::new();
                r.read_line(&mut h).unwrap();
                if h.trim().is_empty() {
                    break;
                }
                let lower = h.to_ascii_lowercase();
                if let Some(v) = lower.strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
                if lower.starts_with("x-api-key:") {
                    key = h.split_once(':').unwrap().1.trim().to_string();
                }
            }
            let mut body = vec![0u8; len];
            r.read_exact(&mut body).unwrap();
            s2.lock().unwrap().push((key, serde_json::from_slice(&body).unwrap_or(Value::Null)));
            let resp = Some(&mut *script.lock().unwrap()).filter(|s| !s.is_empty()).map(|s| s.remove(0)).unwrap_or_else(|| json!({"content": [{"type": "text", "text": "{\"summary\":\"대본 끝\"}"}]}));
            let b = resp.to_string();
            let _ = write!(w, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len());
        }
    });
    seen
}

fn wait_idle(sv: &Server, thread: &str) -> Value {
    let t0 = Instant::now();
    loop {
        let (s, v) = api(sv, "GET", &format!("/editor/threads/{thread}/messages"), None);
        assert_eq!(s, 200, "{v}");
        if v["running"] == json!(false) {
            return v;
        }
        assert!(t0.elapsed() < Duration::from_secs(120), "AI가 끝나지 않는다: {v}");
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[test]
fn 말_한_줄로_새_영상_문서가_생기고_고른_곳은_그림과_함께_간다() {
    let (mport, seen) = fake_model(vec![
        // 1걸음: 문서를 만든다.
        json!({"content": [{"type": "text", "text": "만들어 본다"}, {"type": "tool_use", "id": "tu1", "name": "create_document", "input": {"name": "모험", "document": doc("안녕 모험")}}]}),
        // 2걸음: 마지막 답(코드 울타리 포함).
        json!({"content": [{"type": "text", "text": "```json\n{\"summary\":\"새 영상을 만들었다\",\"settings\":\"세로 320x568 · 30프레임\",\"items\":[],\"compareAt\":[]}\n```"}]}),
        // 두 번째 말: 고친 곳을 읽고 바로 답한다.
        json!({"content": [{"type": "text", "text": "{\"summary\":\"글자를 확인했다\",\"items\":[{\"n\":1,\"status\":\"done\",\"detail\":\"그대로 둠\"}],\"compareAt\":[]}"}]}),
    ]);
    let url = format!("http://127.0.0.1:{mport}");
    let sv = start("chat", &[("ANTHROPIC_BASE_URL", &url), ("ANTHROPIC_API_KEY", "test-key-not-real"), ("VIDEO_EDITOR_MODEL", "fake-model")]);
    let (s, v) = api(&sv, "GET", "/editor/engine", None);
    assert_eq!(s, 200);
    assert_eq!(v["up"], json!(true));
    assert!(!v.to_string().contains("test-key-not-real"), "키가 응답에 나온다: {v}");

    // 잘못된 요청은 막는다.
    assert_eq!(api(&sv, "POST", "/editor/threads/t1/messages", Some(&json!({}))).0, 400);
    assert_eq!(api(&sv, "POST", "/editor/threads/a.b/messages", Some(&json!({"text": "a"}))).0, 400);
    assert_eq!(api(&sv, "POST", "/editor/threads/..%2Fx/messages", Some(&json!({"text": "a"}))).0, 404);

    let (s, v) = api(&sv, "POST", "/editor/threads/t1/messages", Some(&json!({"text": "게임 소개 영상 만들어줘", "at": 0})));
    assert_eq!((s, &v["accepted"]), (202, &json!(true)), "{v}");
    let list = wait_idle(&sv, "t1");
    let kinds: Vec<String> = list["messages"].as_array().unwrap().iter().map(|m| format!("{}/{}", m["role"].as_str().unwrap(), m["kind"].as_str().unwrap())).collect();
    assert_eq!(kinds, ["user/text", "assistant/status", "assistant/result"], "{list}");
    let doc_id = list["documentId"].as_str().expect("문서 id").to_string();
    assert_eq!(list["version"], json!(1));
    assert_eq!(list["messages"][1]["content"], json!("영상 문서 만들기 ✓"));
    let result = &list["messages"][2];
    assert_eq!(result["content"], json!("새 영상을 만들었다"));
    assert_eq!(result["payload"]["settings"], json!("세로 320x568 · 30프레임"));
    // 엔진에 실제로 문서가 등록됐다.
    let (s, d) = api(&sv, "GET", &format!("/documents/{doc_id}"), None);
    assert_eq!(s, 200, "{d}");
    // after로 이어 읽는다.
    assert_eq!(api(&sv, "GET", "/editor/threads/t1/messages?after=2", None).1["messages"].as_array().unwrap().len(), 1);
    // 줄기 목록
    let threads = api(&sv, "GET", "/editor/threads", None).1;
    assert_eq!(threads[0]["thread"], json!("t1"));
    assert_eq!(threads[0]["documentId"], json!(doc_id));
    assert_eq!(threads[0]["title"], json!("게임 소개 영상 만들어줘"));

    {
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0].0, "test-key-not-real");
        assert_eq!(seen[0].1["model"], json!("fake-model"));
        assert!(seen[0].1["tools"].as_array().unwrap().iter().any(|t| t["name"] == "create_document"));
        assert!(seen[0].1["system"].as_str().unwrap().contains("영상 편집기"));
        // 2걸음에는 도구 결과가 실렸고 거기에 새 문서 id가 있다.
        let last = seen[1].1["messages"].as_array().unwrap().last().unwrap().clone();
        assert_eq!(last["role"], json!("user"));
        assert_eq!(last["content"][0]["type"], json!("tool_result"));
        assert!(last["content"][0]["content"].as_str().unwrap().contains(&doc_id));
    }

    // 두 번째 말 — 고른 곳이 있으면 번호 상자를 얹은 프레임 그림이 함께 간다.
    let sel = json!({"n": 1, "kind": "element", "ref": "s1/t", "elementKind": "text", "at": 1.0, "box": {"x": 10, "y": 200, "w": 300, "h": 120}, "value": "안녕 모험"});
    let (s, v) = api(&sv, "POST", "/editor/threads/t1/messages", Some(&json!({"text": "이 글자 괜찮아?", "at": 1.0, "selections": [sel]})));
    assert_eq!(s, 202, "{v}");
    let list = wait_idle(&sv, "t1");
    let last = list["messages"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last["kind"], json!("result"), "{list}");
    assert_eq!(last["payload"]["items"][0]["status"], json!("done"));
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 3);
    let msgs = seen[2].1["messages"].as_array().unwrap();
    let user = msgs.last().unwrap();
    let blocks = user["content"].as_array().unwrap();
    assert!(blocks.iter().any(|b| b["type"] == "image" && b["source"]["media_type"] == "image/png" && b["source"]["data"].as_str().is_some_and(|d| d.len() > 100)), "그림이 없다");
    let text = blocks.iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join("\n");
    assert!(text.contains("[고른 곳]") && text.contains("① 요소 · id=s1/t") && text.contains("[첨부 그림]") && text.contains(&format!("[영상 문서] id={doc_id}")), "{text}");
    // 앞 대화(사람 말·결과)가 이어서 실렸다.
    assert!(msgs.len() >= 3);
}

#[test]
fn 모델_키가_없으면_말을_받지_않고_이유를_말한다() {
    let sv = start("nokey", &[("VIDEO_EDITOR_MODEL_PROVIDER", "anthropic")]);
    let (s, v) = api(&sv, "POST", "/editor/threads/t1/messages", Some(&json!({"text": "만들어줘"})));
    assert_eq!(s, 400);
    assert_eq!(v["error"]["code"], json!("MODEL_NOT_CONFIGURED"));
    // 말도 남기지 않는다.
    assert_eq!(api(&sv, "GET", "/editor/threads/t1/messages", None).1["messages"].as_array().unwrap().len(), 0);
    let _ = &sv.dir;
}

#[test]
fn 기본_글꼴은_작업_폴더가_달라도_실행_파일_위치_기준으로_찾는다() {
    // 기준 폴더(--base)에는 assets가 없다. 문서는 기본 글꼴 경로(assets/fonts/…)만 적는다.
    let sv = start("font", &[]);
    assert!(!sv.dir.join("assets").exists());
    let mut d = doc("안녕");
    d["theme"]["font"]["display"] = json!("assets/fonts/NotoSansKR-ksx1001.woff2");
    let (s, v) = api(&sv, "POST", "/validations", Some(&json!({"document": d})));
    assert_eq!((s, &v["ok"]), (200, &json!(true)), "{v}");
    let (s, v) = api(&sv, "POST", "/frames", Some(&json!({"document": d, "at": 0.5})));
    assert_eq!(s, 200, "{v}");
}

/// 아무도 듣지 않는 로컬 포트.
fn closed_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

fn tool(name: &str, input: Value) -> Value {
    json!({"content": [{"type": "tool_use", "id": "tu", "name": name, "input": input}]})
}

fn answer() -> Value {
    json!({"content": [{"type": "text", "text": "{\"summary\":\"고쳤다\",\"items\":[],\"compareAt\":[]}"}]})
}

fn thread_rows(sv: &Server, doc_id: &str) -> Vec<Value> {
    let (s, v) = api(sv, "GET", "/editor/threads", None);
    assert_eq!(s, 200, "{v}");
    v.as_array().unwrap().iter().filter(|r| r["documentId"] == doc_id).cloned().collect()
}

fn doc_count(sv: &Server) -> usize {
    api(sv, "GET", "/documents", None).1.as_array().unwrap().len()
}

#[test]
fn 줄기_없이_만든_문서가_목록에_나오고_그_문서에서_이어_고친다() {
    // 문서 id는 만들어 봐야 알므로 대본은 채워 넣는 자리를 두고 나중에 정한다.
    let script: Arc<Mutex<Vec<Value>>> = Arc::default();
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    let seen = serve_model(l, script.clone());
    let sv = start("unbound", &[("ANTHROPIC_BASE_URL", &url), ("ANTHROPIC_API_KEY", "test-key-not-real")]);

    let (s, v) = api(&sv, "POST", "/documents", Some(&json!({"name": "밖에서 만든 영상", "document": doc("하나")})));
    assert_eq!(s, 201, "{v}");
    let id = v["id"].as_str().unwrap().to_string();
    let thread = format!("d-{id}");
    let rows = thread_rows(&sv, &id);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!((&rows[0]["thread"], &rows[0]["title"], &rows[0]["messages"]), (&json!(thread), &json!("밖에서 만든 영상"), &json!(0)));
    assert!(!rows[0]["updatedAt"].as_str().unwrap().is_empty());
    let (s, v) = api(&sv, "GET", &format!("/editor/threads/{thread}/messages"), None);
    assert_eq!((s, &v["documentId"], &v["version"]), (200, &json!(id), &json!(1)), "{v}");

    // 채팅 밖에서 새 판을 쌓는다.
    assert_eq!(api(&sv, "POST", &format!("/documents/{id}/versions"), Some(&json!({"document": doc("둘")}))).0, 201);
    script.lock().unwrap().extend([tool("add_version", json!({"documentId": id, "document": doc("셋")})), answer()]);
    let (s, v) = api(&sv, "POST", &format!("/editor/threads/{thread}/messages"), Some(&json!({"text": "글자를 바꿔줘"})));
    assert_eq!(s, 202, "{v}");
    let list = wait_idle(&sv, &thread);
    assert_eq!((&list["documentId"], &list["version"]), (&json!(id), &json!(3)), "{list}");
    let last = list["messages"].as_array().unwrap().last().unwrap().clone();
    assert_eq!((&last["payload"]["previousVersion"], &last["payload"]["version"]), (&json!(2), &json!(3)), "{last}");
    let sent = seen.lock().unwrap()[0].1.to_string();
    assert!(sent.contains(&format!("[영상 문서] id={id} · 최신 2판")), "{sent}");
    assert_eq!(doc_count(&sv), 1);
    let rows = thread_rows(&sv, &id);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0]["title"], json!("밖에서 만든 영상"));

    // AI가 다른 문서를 만들어도 이 줄기의 문서·판은 그대로이고, 새 문서는 자기 줄로 나온다.
    script.lock().unwrap().extend([tool("create_document", json!({"name": "곁가지", "document": doc("곁")})), answer()]);
    assert_eq!(api(&sv, "POST", &format!("/editor/threads/{thread}/messages"), Some(&json!({"text": "하나 더 만들어줘"}))).0, 202);
    let list = wait_idle(&sv, &thread);
    assert_eq!((&list["documentId"], &list["version"]), (&json!(id), &json!(3)), "{list}");
    assert!(list["messages"].as_array().unwrap().iter().all(|m| m["payload"]["documentId"].is_null() || m["payload"]["documentId"] == json!(id)), "{list}");
    assert_eq!(doc_count(&sv), 2);
    assert_eq!(thread_rows(&sv, &id).len(), 1);
    let all = api(&sv, "GET", "/editor/threads", None).1;
    assert!(all.as_array().unwrap().iter().any(|r| r["title"] == "곁가지" && r["documentId"] != json!(id) && r["messages"] == 0), "{all}");

    // 없는 문서의 문서 줄기는 읽기·보내기 모두 404.
    let (s, v) = api(&sv, "GET", "/editor/threads/d-nope/messages", None);
    assert_eq!((s, &v["error"]["code"]), (404, &json!("DOCUMENT_NOT_FOUND")), "{v}");
    let (s, v) = api(&sv, "POST", "/editor/threads/d-nope/messages", Some(&json!({"text": "a"})));
    assert_eq!((s, &v["error"]["code"]), (404, &json!("DOCUMENT_NOT_FOUND")), "{v}");
}

#[test]
fn 모델을_못_부르면_까닭을_알리고_말을_받지_않으며_닿으면_풀린다() {
    let port = closed_port();
    let url = format!("http://127.0.0.1:{port}");
    let sv = start("noapp", &[("AUTOCAST_AI_URL", &url)]);
    let (s, v) = api(&sv, "GET", "/editor/engine", None);
    assert_eq!((s, &v["up"], &v["modelReady"]), (200, &json!(true), &json!(false)), "{v}");
    let why = v["modelReason"].as_str().unwrap();
    assert!(why.contains(&url) && why.contains("ANTHROPIC_API_KEY"), "{why}");
    let (s, v) = api(&sv, "POST", "/editor/threads/t1/messages", Some(&json!({"text": "만들어줘"})));
    assert_eq!((s, &v["error"]["code"]), (409, &json!("MODEL_UNAVAILABLE")), "{v}");
    assert!(!sv.dir.join("data/editor/threads/t1.jsonl").exists());

    let _app = TcpListener::bind(("127.0.0.1", port)).unwrap();
    let (_, v) = api(&sv, "GET", "/editor/engine", None);
    assert_eq!((&v["modelReady"], &v["modelReason"]), (&json!(true), &Value::Null), "{v}");

    // 상대를 AI 앱으로 정해 두었으면 키가 있어도 까닭과 응답에 키 값이 없다.
    let url = format!("http://127.0.0.1:{}", closed_port());
    let sv = start("noapp2", &[("AUTOCAST_AI_URL", &url), ("VIDEO_EDITOR_MODEL_PROVIDER", "autocast"), ("ANTHROPIC_API_KEY", "test-key-not-real")]);
    let v = api(&sv, "GET", "/editor/engine", None).1;
    assert_eq!(v["modelReady"], json!(false), "{v}");
    assert!(!v.to_string().contains("test-key-not-real"), "{v}");
    let v = api(&sv, "POST", "/editor/threads/t1/messages", Some(&json!({"text": "만들어줘"}))).1;
    assert!(!v.to_string().contains("test-key-not-real"), "{v}");

    // 직접 부르는데 키가 없다 / 있다.
    let sv = start("nokey2", &[("VIDEO_EDITOR_MODEL_PROVIDER", "anthropic")]);
    let v = api(&sv, "GET", "/editor/engine", None).1;
    assert_eq!(v["modelReady"], json!(false), "{v}");
    assert!(v["modelReason"].as_str().unwrap().contains("ANTHROPIC_API_KEY"), "{v}");
    let sv = start("haskey", &[("ANTHROPIC_API_KEY", "test-key-not-real")]);
    let v = api(&sv, "GET", "/editor/engine", None).1;
    assert_eq!((&v["modelReady"], &v["modelReason"]), (&json!(true), &Value::Null), "{v}");
}

#[test]
fn 모델_키가_없을_때_할_일_글을_바깥에서_받는다() {
    const HELP: &str = "설정 화면에서 키를 넣는다";
    const KEY: &str = "VIDEO_EDITOR_API_KEY(또는 ANTHROPIC_API_KEY)";
    let url = format!("http://127.0.0.1:{}", closed_port());
    let reason = |name: &str, env: &[(&str, &str)]| {
        let mut all = vec![("AUTOCAST_AI_URL", url.as_str())];
        all.extend_from_slice(env);
        let sv = start(name, &all);
        let why = api(&sv, "GET", "/editor/engine", None).1["modelReason"].clone();
        let (s, v) = api(&sv, "POST", "/editor/threads/t1/messages", Some(&json!({"text": "만들어줘"})));
        if !why.is_null() {
            assert_eq!(v["error"]["message"], why, "{v}");
        }
        (s, v["error"]["code"].clone(), why)
    };
    let direct = ("VIDEO_EDITOR_MODEL_PROVIDER", "anthropic");
    let help = ("VIDEO_EDITOR_KEY_HELP", HELP);
    let want = json!(format!("모델 API 키가 없다 — {HELP}"));

    // 값을 주면 키가 없어서 나는 두 글이 그 값이 된다. 코드·상태는 그대로.
    assert_eq!(reason("help-direct", &[direct, help]), (400, json!("MODEL_NOT_CONFIGURED"), want.clone()));
    assert_eq!(reason("help-fallback", &[help]), (409, json!("MODEL_UNAVAILABLE"), want));

    // 값이 없거나 빈 글이면 전과 같다.
    let old_direct = json!(format!("모델 API 키가 없다 — 환경 변수 {KEY}를 준다"));
    let old_fallback = json!(format!("모델 API 키가 없고 AI 앱({url})에도 닿지 않는다 — 환경 변수 {KEY}를 주거나 AI 앱을 띄운다(주소는 AUTOCAST_AI_URL)"));
    assert_eq!(reason("nohelp-direct", &[direct]).2, old_direct);
    assert_eq!(reason("nohelp-fallback", &[]).2, old_fallback);
    assert_eq!(reason("blank-direct", &[direct, ("VIDEO_EDITOR_KEY_HELP", "  ")]).2, old_direct);
    assert_eq!(reason("blank-fallback", &[("VIDEO_EDITOR_KEY_HELP", "")]).2, old_fallback);

    // AI 앱을 직접 고른 것은 키 문제가 아니다.
    let chosen = reason("help-chosen", &[("VIDEO_EDITOR_MODEL_PROVIDER", "autocast"), help]).2;
    assert_eq!(chosen, json!(format!("AI 앱({url})에 닿지 않는다 — AI 앱을 띄우거나 주소(AUTOCAST_AI_URL)를 고친다")));

    // 키가 있으면 값이 있어도 이 글이 나오지 않는다.
    let sv = start("help-haskey", &[help, ("ANTHROPIC_API_KEY", "test-key-not-real")]);
    let v = api(&sv, "GET", "/editor/engine", None).1;
    assert_eq!((&v["modelReady"], &v["modelReason"]), (&json!(true), &Value::Null), "{v}");
}
