//! HTTP·MCP 통합 테스트 — 서버를 실제로 띄워(포트 0) 검증·프레임·렌더 제출·상태·결과·업로드·문서 판·MCP까지 돈다.
//! 소재는 ffmpeg로 즉석에서 만들고, 파일 저장소는 테스트 안의 가짜 서버로 갈음한다(진짜 저장소를 건드리지 않는다).
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn font() -> String {
    format!("{}/../assets/fonts/NotoSansKR-ksx1001.woff2", env!("CARGO_MANIFEST_DIR"))
}

struct Server {
    child: Child,
    rest: u16,
    mcp: u16,
    dir: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// 가짜 파일 저장소가 받은 업로드: (버킷, objectKey, 파일 바이트 수).
type Uploads = Arc<Mutex<Vec<(String, String, usize)>>>;

fn fake_storage() -> (u16, Uploads) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let ups: Uploads = Arc::new(Mutex::new(vec![]));
    let u2 = ups.clone();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut w = s;
            let mut first = String::new();
            r.read_line(&mut first).unwrap();
            let mut len = 0usize;
            loop {
                let mut h = String::new();
                r.read_line(&mut h).unwrap();
                if h.trim().is_empty() {
                    break;
                }
                if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
            }
            let mut body = vec![0u8; len];
            r.read_exact(&mut body).unwrap();
            let path = first.split_whitespace().nth(1).unwrap().to_string();
            let bucket = path.split('/').nth(4).unwrap_or("").to_string();
            let (status, resp) = if bucket != "ok-bucket" {
                (404, json!({"statusCode": 404, "message": "Bucket not found"}))
            } else if first.starts_with("POST") {
                let text = String::from_utf8_lossy(&body).to_string();
                let key = text.split("name=\"objectKey\"\r\n\r\n").nth(1).and_then(|t| t.split("\r\n").next()).unwrap_or("").to_string();
                u2.lock().unwrap().push((bucket.clone(), key, len));
                (201, json!({"id": "fake-file-id", "contentUrl": format!("/file-storage/apis/buckets/{bucket}/files/fake-file-id/content")}))
            } else {
                (200, json!({"name": bucket}))
            };
            let b = resp.to_string();
            let _ = write!(w, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len());
        }
    });
    (port, ups)
}

fn start(name: &str, storage_port: u16) -> Server {
    start_with(name, storage_port, 1)
}

fn start_with(name: &str, storage_port: u16, integration_port: u16) -> Server {
    let dir = std::env::temp_dir().join(format!("video-engine-http-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ok = Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=320x568:rate=30:duration=4", "-f", "lavfi", "-i", "sine=frequency=440:duration=4", "-shortest", "-pix_fmt", "yuv420p"])
        .arg(dir.join("clip.mp4"))
        .status()
        .unwrap();
    assert!(ok.success());
    let mut child = Command::new(env!("CARGO_BIN_EXE_video"))
        .args(["serve", "--port", "0", "--mcp-port", "0", "--base"])
        .arg(&dir)
        .arg("--data")
        .arg(dir.join("data"))
        .env("AUTOCAST_STORAGE_URL", format!("http://127.0.0.1:{storage_port}"))
        .env("AUTOCAST_INTEGRATION_URL", format!("http://127.0.0.1:{integration_port}"))
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut err = BufReader::new(child.stderr.take().unwrap());
    let (mut rest, mut mcp) = (0u16, 0u16);
    while rest == 0 || mcp == 0 {
        let mut l = String::new();
        assert!(err.read_line(&mut l).unwrap() > 0, "서버가 포트를 알리기 전에 끝났다");
        let port = |l: &str| l.rsplit(['/', ':']).find_map(|p| p.parse::<u16>().ok());
        if l.starts_with("REST") {
            rest = l.trim().split("127.0.0.1:").nth(1).unwrap().split('/').next().unwrap().parse().unwrap();
        } else if l.starts_with("MCP") {
            mcp = l.trim().split("127.0.0.1:").nth(1).unwrap().split('/').next().unwrap().parse().unwrap();
        }
        let _ = port;
    }
    std::thread::spawn(move || {
        let mut s = String::new();
        while err.read_line(&mut s).unwrap_or(0) > 0 {
            s.clear();
        }
    });
    Server { child, rest, mcp, dir }
}

/// (상태, 본문 바이트, 헤더 줄들)
fn http(port: u16, method: &str, path: &str, body: Option<&Value>, extra: &[(&str, &str)]) -> (u16, Vec<u8>, String) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    let b = body.map(|b| b.to_string()).unwrap_or_default();
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n", b.len());
    for (k, v) in extra {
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

fn doc(title: &str, secs: f64) -> Value {
    json!({
        "version": 1, "fps": 30, "width": 320, "height": 568,
        "meta": {"title": title, "description": "시험", "tags": ["t"]},
        "theme": {"font": {"display": font()}},
        "sources": {"clip": {"kind": "video", "path": "clip.mp4"}},
        "audio": [{"source": "clip", "in": 0, "out": 3, "at": 0}],
        "scenes": [{
            "id": "s1", "seconds": secs,
            "background": {"clip": {"source": "clip", "in": 0}},
            "elements": [{"id": "t", "kind": "text", "value": title, "box": {"x": 10, "y": 200, "w": 300, "h": 120},
                "style": {"font": "display", "size": 40, "color": "#ffffff", "align": "center"}, "visible": {"fromSeconds": 0.5}}]
        }]
    })
}

fn wait_done(sv: &Server, id: &str) -> Value {
    let t0 = Instant::now();
    loop {
        let (s, v) = api(sv, "GET", &format!("/renders/{id}"), None);
        assert_eq!(s, 200);
        if matches!(v["status"].as_str(), Some("COMPLETED" | "FAILED" | "CANCELLED")) {
            return v;
        }
        assert!(t0.elapsed() < Duration::from_secs(120), "렌더가 끝나지 않는다: {v}");
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[test]
fn validate_rejects_and_accepts() {
    let sv = start("validate", 1);
    assert_eq!(api(&sv, "GET", "/health", None).1["ok"], json!(true));
    // 브라우저 출처·낯선 Host·JSON 아닌 본문은 거절한다(CSRF·DNS 리바인딩).
    let p = "/video/apis/health";
    assert_eq!(http(sv.rest, "GET", p, None, &[("Origin", "http://evil.example")]).0, 403);
    let mut raw = TcpStream::connect(("127.0.0.1", sv.rest)).unwrap();
    raw.write_all(format!("GET {p} HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n").as_bytes()).unwrap();
    let mut out = String::new();
    raw.read_to_string(&mut out).unwrap();
    assert!(out.starts_with("HTTP/1.1 403"), "{out}");
    let mut raw = TcpStream::connect(("127.0.0.1", sv.rest)).unwrap();
    raw.write_all(b"POST /video/apis/validations HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}").unwrap();
    let mut out = String::new();
    raw.read_to_string(&mut out).unwrap();
    assert!(out.starts_with("HTTP/1.1 415"), "{out}");
    let (s, v) = api(&sv, "POST", "/validations", Some(&json!({"document": doc("안녕", 3.0)})));
    assert_eq!((s, &v["ok"]), (200, &json!(true)), "{v}");
    assert_eq!(v["frames"], json!(90));
    assert_eq!(v["settings"]["meta"]["title"], json!("안녕"));
    // 서체에 없는 글자·없는 소재·겹친 요소 id는 한꺼번에 거절한다.
    let mut bad = doc("𝕏", 3.0);
    bad["sources"]["clip"]["path"] = json!("nope.mp4");
    let first = bad["scenes"][0]["elements"][0].clone();
    bad["scenes"][0]["elements"].as_array_mut().unwrap().push(first);
    let (s, v) = api(&sv, "POST", "/validations", Some(&json!({"document": bad})));
    assert_eq!((s, &v["ok"]), (200, &json!(false)));
    let paths: Vec<String> = v["problems"].as_array().unwrap().iter().map(|p| p["path"].as_str().unwrap().to_string()).collect();
    assert!(paths.iter().any(|p| p == "sources.clip.path"), "{paths:?}");
    assert!(paths.iter().any(|p| p.ends_with("elements[1].id")), "{paths:?}");
    // 요청 자체가 틀리면 공통 에러 페이로드 400.
    let (s, v) = api(&sv, "POST", "/validations", Some(&json!({})));
    assert_eq!(s, 400);
    assert_eq!(v["error"]["code"], json!("MISSING_DOCUMENT"));
    assert!(v["error"]["timestamp"].is_string());
    assert_eq!(api(&sv, "GET", "/nope", None).0, 404);
    let _ = &sv.dir;
}

#[test]
fn render_submit_status_video_inspection_and_upload() {
    let (sp, ups) = fake_storage();
    let sv = start("render", sp);
    // 검증을 통과하지 못하는 문서는 큐에 넣지 않는다.
    let mut bad = doc("x", 2.0);
    bad["scenes"][0]["seconds"] = json!(-1);
    let (s, v) = api(&sv, "POST", "/renders", Some(&json!({"document": bad})));
    assert_eq!(s, 400);
    assert_eq!(v["error"]["code"], json!("VALIDATION_FAILED"));
    assert!(!v["error"]["details"].as_array().unwrap().is_empty());
    // 없는 버킷은 렌더 전에 저장소의 오류를 그대로 돌려준다.
    let (s, v) = api(&sv, "POST", "/renders", Some(&json!({"document": doc("a", 2.0), "upload": {"bucket": "nope", "objectKey": "a.mp4"}})));
    assert_eq!(s, 404, "{v}");
    assert!(v["error"]["message"].as_str().unwrap().contains("Bucket not found"), "{v}");
    // 화질 이름이 틀리면 400.
    let (s, _) = api(&sv, "POST", "/renders", Some(&json!({"document": doc("a", 2.0), "quality": "ultra"})));
    assert_eq!(s, 400);

    let (s, v) = api(&sv, "POST", "/renders", Some(&json!({"document": doc("렌더", 2.0), "quality": {"name": "preview", "crf": 30},
        "upload": {"bucket": "ok-bucket", "objectKey": "t/a.mp4"}, "sourceRunId": "run-1", "sourceStep": "render"})));
    assert_eq!(s, 202, "{v}");
    assert_eq!(v["status"], json!("QUEUED"));
    assert_eq!(v["quality"], json!({"name": "custom", "x264Preset": "ultrafast", "crf": 30}));
    assert_eq!(v["sourceRunId"], json!("run-1"));
    let id = v["id"].as_str().unwrap().to_string();
    let done = wait_done(&sv, &id);
    assert_eq!(done["status"], json!("COMPLETED"), "{done}");
    assert_eq!(done["progress"], json!(1.0));
    assert!(matches!(done["result"]["encode"]["device"].as_str(), Some("cpu" | "gpu")), "{done}");
    assert!(done["result"]["timings"]["drawSeconds"].as_f64().is_some(), "{done}");
    assert_eq!(done["result"]["file"]["id"], json!("fake-file-id"));
    assert!(done["result"]["file"]["contentUrl"].as_str().unwrap().ends_with("/files/fake-file-id/content"));
    // 끝난 MP4의 이 PC 절대 경로 — 업로드 필드 옆에 합쳐지고, 그 파일이 실제로 열리며 결과 검사·영상 응답과 같은 파일이다.
    let path = std::path::PathBuf::from(done["result"]["file"]["path"].as_str().expect("result.file.path"));
    assert!(path.is_absolute(), "{path:?}");
    assert_eq!(path, sv.dir.join("data").join("renders").join(format!("{id}.mp4")).canonicalize().unwrap());
    let on_disk = std::fs::read(&path).expect("경로의 파일이 열린다");
    assert_eq!(&on_disk[4..8], b"ftyp");
    assert_eq!(done["result"]["file"]["bytes"].as_u64(), Some(on_disk.len() as u64));
    assert_eq!(done["result"]["bytes"], done["result"]["file"]["bytes"]);
    let up = ups.lock().unwrap().clone();
    assert_eq!(up.len(), 1);
    assert_eq!((up[0].0.as_str(), up[0].1.as_str()), ("ok-bucket", "t/a.mp4"));
    assert!(up[0].2 > 1000, "업로드한 파일이 비어 있다");

    // 결과 검사: 해상도·프레임 수·소리.
    let (s, v) = api(&sv, "GET", &format!("/renders/{id}/inspection"), None);
    assert_eq!(s, 200, "{v}");
    assert_eq!((v["streams"][0]["width"].as_u64(), v["streams"][0]["height"].as_u64()), (Some(320), Some(568)));
    assert_eq!(v["frameCountMatches"], json!(true), "{v}");
    assert_eq!(v["audio"][0]["codec_name"], json!("aac"));
    // 영상 파일: 전체와 범위 요청.
    let (s, body, h) = http(sv.rest, "GET", &format!("/video/apis/renders/{id}/video"), None, &[]);
    assert_eq!(s, 200);
    assert!(h.to_ascii_lowercase().contains("video/mp4"));
    assert_eq!(&body[4..8], b"ftyp");
    let (s, part, _) = http(sv.rest, "GET", &format!("/video/apis/renders/{id}/video"), None, &[("Range", "bytes=0-99")]);
    assert_eq!((s, part.len()), (206, 100));
    // 끝난 작업은 취소·삭제하지 않는다.
    assert_eq!(api(&sv, "DELETE", &format!("/renders/{id}"), None).0, 409);
    assert!(path.exists(), "취소 거절 뒤에도 결과 파일이 남아 있다");
    // 업로드하지 않은 작업도 path·bytes가 있다(업로드 필드는 없다). 파일이 사라지면 없는 경로를 알리지 않는다.
    let (s, v) = api(&sv, "POST", "/renders", Some(&json!({"document": doc("로컬", 1.0), "quality": "preview"})));
    assert_eq!(s, 202, "{v}");
    let id2 = v["id"].as_str().unwrap().to_string();
    let done2 = wait_done(&sv, &id2);
    assert_eq!(done2["status"], json!("COMPLETED"), "{done2}");
    let path2 = std::path::PathBuf::from(done2["result"]["file"]["path"].as_str().expect("업로드 없이도 result.file.path"));
    assert!(path2.is_file());
    assert!(done2["result"]["file"].get("contentUrl").is_none());
    assert_ne!(path, path2);
    std::fs::remove_file(&path2).unwrap();
    let (_, gone) = api(&sv, "GET", &format!("/renders/{id2}"), None);
    assert!(gone["result"]["file"].get("path").is_none(), "{gone}");
    assert_eq!(api(&sv, "GET", "/renders/nope", None).0, 404);
    // 완료 목록: 위에서 끝낸 둘(파일이 지워진 둘째도 상태는 COMPLETED로 남는다).
    assert_eq!(api(&sv, "GET", "/renders?status=COMPLETED", None).1.as_array().unwrap().len(), 2);
}

#[test]
fn cancel_queued_and_rendering() {
    let sv = start("cancel", 1);
    // 작업자가 하나라 둘째는 QUEUED로 남는다. 첫째는 길게 그려 진행 중에 취소한다.
    let mut big = doc("긴", 3.9);
    big["width"] = json!(1080);
    big["height"] = json!(1920);
    big["scenes"][0]["elements"][0]["box"] = json!({"x": 10, "y": 200, "w": 1000, "h": 200});
    let (_, a) = api(&sv, "POST", "/renders", Some(&json!({"document": big})));
    let (_, b) = api(&sv, "POST", "/renders", Some(&json!({"document": doc("대기", 1.0)})));
    let (ida, idb) = (a["id"].as_str().unwrap(), b["id"].as_str().unwrap());
    let t0 = Instant::now();
    while api(&sv, "GET", &format!("/renders/{ida}"), None).1["status"] != json!("RENDERING") {
        assert!(t0.elapsed() < Duration::from_secs(10), "첫 작업이 시작하지 않는다");
        std::thread::sleep(Duration::from_millis(20));
    }
    let (s, v) = api(&sv, "DELETE", &format!("/renders/{idb}"), None);
    assert_eq!((s, v["status"].as_str()), (200, Some("CANCELLED")));
    let (s, v) = api(&sv, "DELETE", &format!("/renders/{ida}"), None);
    assert_eq!((s, v["status"].as_str()), (200, Some("CANCELLED")), "{v}");
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(api(&sv, "GET", &format!("/renders/{ida}"), None).1["status"], json!("CANCELLED"));
    assert_eq!(api(&sv, "GET", &format!("/renders/{idb}/video"), None).0, 409);
}

#[test]
fn frames_timeline_settings_and_versions() {
    let sv = start("docs", 1);
    // 문서 등록(규격 이름으로 해상도 채움) → 판 쌓기 → 되돌리기.
    let mut d1 = doc("첫판", 2.0);
    for k in ["width", "height", "fps"] {
        d1.as_object_mut().unwrap().remove(k);
    }
    let (s, idx) = api(&sv, "POST", "/documents", Some(&json!({"name": "시험", "document": d1, "format": "shorts-vertical"})));
    assert_eq!(s, 201, "{idx}");
    let id = idx["id"].as_str().unwrap().to_string();
    let (_, got) = api(&sv, "GET", &format!("/documents/{id}"), None);
    assert_eq!((got["document"]["width"].as_u64(), got["document"]["height"].as_u64(), got["document"]["fps"].as_u64()), (Some(1080), Some(1920), Some(30)));
    // 1080x1920 문서에 320x568 글자 박스는 들어간다. 판 2: 글자와 제목을 바꾼다.
    let mut d2 = got["document"].clone();
    d2["meta"]["title"] = json!("둘째판");
    d2["scenes"][0]["elements"][0]["value"] = json!("둘째 글자");
    let (s, _) = api(&sv, "POST", &format!("/documents/{id}/versions"), Some(&json!({"document": d2, "note": "글자 바꿈"})));
    assert_eq!(s, 201);
    // 잘못된 판은 쌓이지 않는다.
    let mut bad = d2.clone();
    bad["scenes"][0]["effects"] = json!([{"kind": "explode", "atSeconds": 0.1}]);
    assert_eq!(api(&sv, "POST", &format!("/documents/{id}/versions"), Some(&json!({"document": bad}))).0, 400);
    assert_eq!(api(&sv, "GET", &format!("/documents/{id}"), None).1["version"], json!(2));

    // 타임라인: 줄별 요소와 안 바뀌는 요소 주소.
    let (s, tl) = api(&sv, "GET", &format!("/documents/{id}/timeline"), None);
    assert_eq!(s, 200, "{tl}");
    let lane = tl["lanes"].as_array().unwrap().iter().find(|l| l["id"] == json!("elements/0")).unwrap();
    assert_eq!(lane["items"][0]["id"], json!("s1/t"));
    assert_eq!(lane["items"][0]["text"], json!("둘째 글자"));
    assert_eq!((lane["items"][0]["start"].as_f64(), lane["items"][0]["end"].as_f64()), (Some(0.5), Some(2.0)));
    let (_, tl1) = api(&sv, "GET", &format!("/documents/{id}/timeline?version=1"), None);
    assert_eq!(tl1["lanes"][1]["items"][0]["id"], json!("s1/t"));
    assert!(tl["lanes"].as_array().unwrap().iter().any(|l| l["id"] == json!("audio/0")));

    // 설정 한 번에: 규격·길이·제목·화질 선택지.
    let (_, st) = api(&sv, "GET", &format!("/documents/{id}/settings"), None);
    assert_eq!((st["width"].as_u64(), st["height"].as_u64(), st["fps"].as_u64()), (Some(1080), Some(1920), Some(30)));
    assert_eq!(st["format"], json!("shorts-vertical"));
    assert_eq!(st["meta"]["title"], json!("둘째판"));
    assert_eq!(st["quality"], json!({"name": "standard", "x264Preset": "veryfast", "crf": 16}));
    assert_eq!(st["catalog"]["qualities"].as_array().unwrap().len(), 3);

    // 프레임: 0.2초엔 글자가 없고 1초엔 있다. 요소의 화면 위치·크기가 함께 온다.
    let (s, f0) = api(&sv, "POST", "/frames", Some(&json!({"documentId": id, "at": 0.2})));
    assert_eq!(s, 200, "{f0}");
    assert!(f0["elements"].as_array().unwrap().is_empty());
    let (_, f1) = api(&sv, "POST", "/frames", Some(&json!({"documentId": id, "at": 1.0})));
    let e = &f1["elements"][0];
    // box는 문서 원값, x·y·w·h는 실제 그려진 자리(가운데 정렬된 글자 폭이라 박스보다 좁고 안쪽에 있다)
    assert_eq!(e["id"].as_str(), Some("s1/t"));
    assert_eq!(e["box"], json!({"x": 10.0, "y": 200.0, "w": 300.0, "h": 120.0}));
    assert_eq!(e["drawn"], json!(true));
    assert!(e["x"].as_f64().unwrap() > 10.0 && e["w"].as_f64().unwrap() < 300.0 && e["x"].as_f64().unwrap() + e["w"].as_f64().unwrap() < 310.0, "{e}");
    let (s, png, h) = http(sv.rest, "GET", f1["url"].as_str().unwrap(), None, &[]);
    assert_eq!(s, 200);
    assert!(h.contains("image/png"));
    assert_eq!(&png[1..4], b"PNG");
    assert_eq!(api(&sv, "POST", "/frames", Some(&json!({"documentId": id, "at": 99}))).0, 400);

    // 전·후 비교: 두 판의 같은 시각 프레임은 서로 다르다.
    let (s, c) = api(&sv, "POST", &format!("/documents/{id}/comparisons"), Some(&json!({"at": 1.0})));
    assert_eq!(s, 200, "{c}");
    assert_eq!((c["before"]["version"].as_u64(), c["after"]["version"].as_u64()), (Some(1), Some(2)));
    let read = |v: &Value| std::fs::read(v["png"].as_str().unwrap()).unwrap();
    assert_ne!(read(&c["before"]), read(&c["after"]));

    // 되돌리기: 1판 내용이 3판으로 쌓이고 이력은 남는다.
    let (s, rv) = api(&sv, "POST", &format!("/documents/{id}/revert"), Some(&json!({})));
    assert_eq!(s, 201, "{rv}");
    assert_eq!(rv["latest"], json!(3));
    assert_eq!(rv["versions"][2]["revertOf"], json!(1));
    let (_, cur) = api(&sv, "GET", &format!("/documents/{id}"), None);
    assert_eq!(cur["document"]["scenes"][0]["elements"][0]["value"], json!("첫판"));
    assert_eq!(api(&sv, "GET", &format!("/documents/{id}?version=2"), None).1["document"]["meta"]["title"], json!("둘째판"));
    assert_eq!(api(&sv, "GET", "/documents", None).1.as_array().unwrap().len(), 1);
    // 그 판으로 렌더 제출하면 작업에 문서 id·판이 남는다.
    let (_, r) = api(&sv, "POST", "/renders", Some(&json!({"documentId": id, "version": 2, "quality": "preview"})));
    assert_eq!((r["documentId"].as_str(), r["version"].as_u64()), (Some(id.as_str()), Some(2)));
    wait_done(&sv, r["id"].as_str().unwrap());
}

#[test]
fn mcp_tools_over_http() {
    let sv = start("mcp", 1);
    let rpc = |id: u32, method: &str, params: Value| -> Value {
        let (s, b, _) = http(sv.mcp, "POST", "/mcp", Some(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})), &[]);
        assert_eq!(s, 200);
        serde_json::from_slice(&b).unwrap()
    };
    let init = rpc(1, "initialize", json!({}));
    assert!(init["result"]["instructions"].as_str().unwrap().contains("describe_schema"));
    let list = rpc(2, "tools/list", json!({}));
    let names: Vec<&str> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    for n in ["describe_schema", "authoring_guide", "declarative_validate", "render_still", "render_submit", "render_status", "job_status", "render_cancel", "inspect_result", "get_timeline", "get_settings",
        "extract_beats", "find_trailer", "fetch_clip", "create_document", "add_version", "revert_version", "compare_frames", "template_save", "template_list", "template_get", "template_fill", "template_render"] {
        assert!(names.contains(&n), "도구 없음: {n}");
    }
    // 모든 도구에 설명과 입력 스키마가 있다 — AI가 설명만 읽고 쓴다.
    for t in list["result"]["tools"].as_array().unwrap() {
        assert!(t["description"].as_str().unwrap().len() > 30, "{t}");
        assert_eq!(t["inputSchema"]["type"], json!("object"));
    }
    let call = |id: u32, name: &str, args: Value| rpc(id, "tools/call", json!({"name": name, "arguments": args}))["result"].clone();
    let d = call(3, "describe_schema", json!({}));
    let desc: Value = serde_json::from_str(d["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(desc["vocabulary"]["elementKinds"], json!(["text", "shape", "image", "chart"]));
    assert!(desc["vocabulary"]["transitions"].as_array().unwrap().contains(&json!("wipe")));
    assert!(desc["schema"]["properties"]["meta"].is_object());
    // 설명 예시 문서가 실제로 스키마의 키만 쓴다 — 서버가 받아들이는 최소 문서로 검증한다.
    let v = call(4, "declarative_validate", json!({"document": doc("MCP", 2.0)}));
    let vv: Value = serde_json::from_str(v["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(vv["ok"], json!(true), "{vv}");
    // render_still은 JSON과 이미지를 함께 준다.
    let st = call(5, "render_still", json!({"document": doc("MCP", 2.0), "at": 1.0}));
    assert_eq!(st["content"][1]["type"], json!("image"));
    assert!(st["content"][1]["data"].as_str().unwrap().starts_with("iVBOR"));
    // 오류는 isError와 공통 에러 페이로드.
    let e = call(6, "render_status", json!({"id": "nope"}));
    assert_eq!(e["isError"], json!(true));
    assert!(e["content"][0]["text"].as_str().unwrap().contains("RENDER_NOT_FOUND"));
    let job_tool = list["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == json!("job_status")).unwrap();
    assert_eq!(job_tool["annotations"]["readOnlyHint"], json!(true));
    let e = call(12, "job_status", json!({"job_id": "nope"}));
    assert_eq!(e["isError"], json!(true));
    assert!(e["content"][0]["text"].as_str().unwrap().contains("RENDER_NOT_FOUND"));
    // 제출 → 조회까지 MCP만으로.
    let sub = call(7, "render_submit", json!({"document": doc("MCP", 1.0), "quality": "preview"}));
    let job: Value = serde_json::from_str(sub["content"][0]["text"].as_str().unwrap()).unwrap();
    let id = job["id"].as_str().unwrap();
    assert_eq!(job["job_id"], job["id"]);
    let t0 = Instant::now();
    loop {
        let s = call(8, "render_status", json!({"id": id}));
        let j: Value = serde_json::from_str(s["content"][0]["text"].as_str().unwrap()).unwrap();
        if j["status"] == json!("COMPLETED") {
            assert!(j["videoUrl"].as_str().unwrap().ends_with("/video"));
            let p = j["result"]["file"]["path"].as_str().expect("MCP render_status의 result.file.path");
            assert!(std::path::Path::new(p).is_absolute() && std::fs::metadata(p).unwrap().len() > 1000, "{j}");
            let s = call(13, "job_status", json!({"job_id": id}));
            let v: Value = serde_json::from_str(s["content"][0]["text"].as_str().unwrap()).unwrap();
            assert_eq!((v["state"].as_str(), v["job_id"].as_str()), (Some("done"), Some(id)), "{v}");
            assert_eq!(v["result"]["file"]["path"], json!(p));
            break;
        }
        assert_ne!(j["status"], json!("FAILED"), "{j}");
        assert!(t0.elapsed() < Duration::from_secs(60));
        std::thread::sleep(Duration::from_millis(200));
    }
    assert_eq!(rpc(9, "nope/method", json!({}))["error"]["code"], json!(-32601));
    // 소재를 못 받을 때(연동 API 없음)도 공통 오류로 알린다.
    let ft = call(10, "fetch_clip", json!({"videoId": "6XGeJwsUP9c", "duration": 5}));
    assert_eq!(ft["isError"], json!(true));
    assert!(ft["content"][0]["text"].as_str().unwrap().contains("INTEGRATION_UNREACHABLE"));
    // 박자 뽑기 도구는 소재 경로를 받는다.
    let b = call(11, "extract_beats", json!({"source": Path::new(&sv.dir).join("clip.mp4").to_string_lossy(), "duration": 4}));
    assert!(b["isError"].is_null(), "{b}");
}

#[test]
fn inspection_reports_black_and_frozen_segments_and_tells_intent_apart() {
    let (sp, _) = fake_storage();
    let sv = start("anomaly", sp);
    for (name, color) in [("black.mp4", "black"), ("blue.mp4", "0x3366cc")] {
        let ok = Command::new("ffmpeg").args(["-y", "-v", "error", "-f", "lavfi", "-i", &format!("color=c={color}:s=320x568:r=30:d=2"), "-pix_fmt", "yuv420p"]).arg(sv.dir.join(name)).status().unwrap();
        assert!(ok.success());
    }
    let clip_scene = |id: &str, src: &str| json!({"id": id, "seconds": 1.2, "background": {"clip": {"source": src, "in": 0}}});
    let mut d = doc("x", 1.2);
    d["audio"] = json!([]);
    d["sources"]["black"] = json!({"kind": "video", "path": "black.mp4"});
    d["sources"]["blue"] = json!({"kind": "video", "path": "blue.mp4"});
    d["scenes"] = json!([
        clip_scene("motion", "clip"),
        {"id": "dark", "seconds": 1.2, "background": {"color": "#000000"}},
        clip_scene("bluefrozen", "blue"),
        clip_scene("blackclip", "black")
    ]);
    let (s, v) = api(&sv, "POST", "/renders", Some(&json!({"document": d, "quality": "preview"})));
    assert_eq!(s, 202, "{v}");
    let id = v["id"].as_str().unwrap().to_string();
    assert_eq!(wait_done(&sv, &id)["status"], json!("COMPLETED"));
    let (s, v) = api(&sv, "GET", &format!("/renders/{id}/inspection"), None);
    assert_eq!(s, 200, "{v}");
    let an = &v["anomalies"];
    let find = |kind: &str, scene: &str| an[kind].as_array().unwrap().iter().find(|x| x["scene"] == scene).cloned();
    // 검은 구간: 클립 없는 검은 장면은 의도, 검은 소재 클립 장면은 의심 — 시각이 장면 구간 안이다
    let dark = find("black", "dark").unwrap_or_else(|| panic!("dark 장면의 검은 구간이 보고돼야 한다: {an}"));
    assert_eq!(dark["intended"], json!(true), "{dark}");
    assert!(dark["start"].as_f64().unwrap() >= 1.1 && dark["end"].as_f64().unwrap() <= 2.5, "{dark}");
    let bc = find("black", "blackclip").unwrap_or_else(|| panic!("검은 소재 장면이 보고돼야 한다: {an}"));
    assert_eq!(bc["intended"], json!(false), "{bc}");
    assert!(bc["start"].as_f64().unwrap() >= 3.4, "{bc}");
    // 멈춘 구간: 클립 없는 장면은 의도, 멈춘 소재 클립은 의심
    assert_eq!(find("frozen", "dark").unwrap()["intended"], json!(true), "{an}");
    let fz = find("frozen", "bluefrozen").unwrap_or_else(|| panic!("멈춘 소재 장면이 보고돼야 한다: {an}"));
    assert_eq!(fz["intended"], json!(false), "{fz}");
    assert!(fz["start"].as_f64().unwrap() >= 2.3 && fz["end"].as_f64().unwrap() <= 3.7, "{fz}");
    assert!(an["suspicious"].as_u64().unwrap() >= 2, "{an}");
    assert!(find("black", "motion").is_none() && find("frozen", "motion").is_none(), "움직이는 정상 장면은 보고하지 않는다: {an}");

    // 정상 영상(움직이는 소재만)은 아무것도 보고하지 않는다.
    let (s, v) = api(&sv, "POST", "/renders", Some(&json!({"document": doc("정상", 2.0), "quality": "preview"})));
    assert_eq!(s, 202, "{v}");
    let id2 = v["id"].as_str().unwrap().to_string();
    assert_eq!(wait_done(&sv, &id2)["status"], json!("COMPLETED"));
    let (_, v) = api(&sv, "GET", &format!("/renders/{id2}/inspection"), None);
    assert_eq!(v["anomalies"]["black"], json!([]), "{v}");
    assert_eq!(v["anomalies"]["frozen"], json!([]), "{v}");
    assert_eq!(v["anomalies"]["suspicious"], json!(0), "{v}");
}

/// 문서가 정지 프레임(speed 0)으로 적은 구간은 결과 검사가 의도로 보고, 적지 않은 정지 소재는 여전히 의심으로 본다.
#[test]
fn inspection_treats_documented_freeze_frames_as_intended() {
    let (sp, _) = fake_storage();
    let sv = start("freeze-intent", sp);
    let mut d = doc("x", 2.4);
    d["audio"] = json!([]);
    // 소재(testsrc2)는 계속 움직인다. 0.4~1.8초를 정지 프레임으로 적는다.
    d["scenes"][0]["background"]["clip"]["speeds"] = json!([{"from": 0.4, "speed": 0}, {"from": 1.8, "speed": 1}]);
    d["scenes"][0]["elements"] = json!([]);
    let (s, v) = api(&sv, "POST", "/renders", Some(&json!({"document": d, "quality": "preview"})));
    assert_eq!(s, 202, "{v}");
    let id = v["id"].as_str().unwrap().to_string();
    assert_eq!(wait_done(&sv, &id)["status"], json!("COMPLETED"));
    let (s, v) = api(&sv, "GET", &format!("/renders/{id}/inspection"), None);
    assert_eq!(s, 200, "{v}");
    let an = &v["anomalies"];
    let fz = an["frozen"].as_array().unwrap();
    assert!(!fz.is_empty(), "정지 구간이 탐지돼야 한다: {an}");
    assert!(fz.iter().all(|x| x["intended"] == json!(true)), "{an}");
    assert!(fz[0]["reason"].as_str().unwrap().contains("정지 프레임"), "{an}");
    assert_eq!(an["suspicious"], json!(0), "{an}");
    // 같은 정지를 문서에 안 적고 소재 자체가 멈춘 경우(앞 테스트)는 여전히 의심 — 이 문서는 정지 앞 0.4초가 움직여 정상으로 나온다.
    assert_eq!(an["black"], json!([]), "{an}");
}

/// 작성 안내가 돌려준 예시 문서는 자리표시를 바꾸면 검증·렌더를 통과한다 — 안내와 엔진이 어긋나지 않게 하는 회귀 시험이다(예시는 틀이 아니다).
/// 작성 안내는 영상 종류와 무관하고, 일반·상품 소개 본보기는 값만 바꿔 검증·렌더를 통과한다(게임 전제 없음).
#[test]
fn authoring_guide_is_general_and_non_game_examples_render() {
    let sv = start("guide-general", 1);
    let (s, g) = api(&sv, "GET", "/authoring-guide", None);
    assert_eq!(s, 200);
    let guide = g["guide"].as_str().unwrap();
    assert!(guide.starts_with("# 영상 문서 작성 안내\n") && !guide.lines().next().unwrap().contains("게임"));
    // 예시는 고르거나 채워 쓰는 틀이 아니다 — 안내에 고르기·채우기 문구와 기본 예시·fill 칸이 없다.
    assert!(g.get("example").is_none() && g.get("exampleFill").is_none() && g.get("exampleName").is_none() && g.get("examples").is_none());
    assert!(!guide.contains("고른다") && !guide.contains("값만 바꾼다") && guide.contains("시안") && guide.contains("template_save"));
    let ex_all = g["usageExamples"].as_array().unwrap();
    assert_eq!(ex_all.len(), 3);
    assert!(ex_all.iter().all(|e| e.get("fill").is_none() && e["note"].as_str().unwrap().contains("틀이 아니다")));
    let ok = Command::new("ffmpeg").args(["-y", "-v", "error", "-f", "lavfi", "-i", "color=c=#3366ff:s=96x54,format=rgba", "-frames:v", "1"]).arg(sv.dir.join("banner.png")).status().unwrap();
    assert!(ok.success());
    for name in [0usize, 1] {
        let ex = &ex_all[name];
        let mut text = ex["document"].to_string();
        for k in ["__TITLE__", "__SUBTITLE__", "__POINT_TITLE__", "__NUMBER__", "__CTA__", "__PRODUCT_NAME__"] {
            text = text.replace(k, if k == "__NUMBER__" { "$1,234.56" } else { "시험" });
        }
        for n in 1..=5 {
            text = text.replace(&format!("__IMAGE{n}_URL__"), "banner.png").replace(&format!("__CAPTION{n}__"), "한 줄 문구");
        }
        assert!(!text.contains("__"), "{name}: 못 바꾼 자리 {text}");
        let mut doc: Value = serde_json::from_str(&text).unwrap();
        doc["theme"]["font"]["display"] = json!(font());
        let (s, v) = api(&sv, "POST", "/validations", Some(&json!({"document": doc})));
        assert_eq!(s, 200, "{name}: {v}");
        assert_eq!(v["ok"], json!(true), "{name}: {v}");
        let (_, r) = api(&sv, "POST", "/renders", Some(&json!({"document": doc, "quality": "preview"})));
        wait_done(&sv, r["id"].as_str().unwrap());
    }
}

#[test]
fn authoring_guide_example_validates_and_renders() {
    let sv = start("guide", 1);
    let (s, g) = api(&sv, "GET", "/authoring-guide", None);
    assert_eq!(s, 200);
    assert!(g["guide"].as_str().unwrap().contains("cover"));
    let ex = &g["usageExamples"][2];
    let mut text = ex["document"].to_string();
    assert!(["__GAME_NAME__", "__CLIP_URL__", "__CLIP2_URL__", "__CLIP3_URL__", "__LOGO_URL__", "__SHOT1_URL__", "__SHOT2_URL__"].iter().all(|k| text.contains(k)));
    let ok = Command::new("ffmpeg").args(["-y", "-v", "error", "-f", "lavfi", "-i", "color=c=#3366ff:s=96x54,format=rgba", "-frames:v", "1"]).arg(sv.dir.join("banner.png")).status().unwrap();
    assert!(ok.success());
    text = text.replace("__GAME_NAME__", "시험 게임").replace("__CLIP_URL__", "clip.mp4").replace("__CLIP2_URL__", "clip.mp4").replace("__CLIP3_URL__", "clip.mp4").replace("__LOGO_URL__", "banner.png").replace("__SHOT1_URL__", "banner.png").replace("__SHOT2_URL__", "banner.png");
    let mut doc: Value = serde_json::from_str(&text).unwrap();
    // 시험 소재는 4초 사인파라 박자가 없다 — 박자 시각과 소리 길이만 소재에 맞춘다(안내가 일러 준 바꿀 값).
    doc["theme"]["font"]["display"] = json!(font());
    doc["audio"][0]["out"] = json!(4.0);
    doc["beats"] = json!({"track": 0, "mode": "grid", "times": (1..=40).map(|i| i as f64 * 0.1).collect::<Vec<_>>()});
    // 시험 소재의 박자 간격(0.1초)은 장면을 0.3~0.8초로 만든다 — 본보기의 속도 구간(장면 1초 이상 가정)은 시험에서 뺀다(속도 구간은 cli 테스트가 따로 본다).
    for sc in doc["scenes"].as_array_mut().unwrap() {
        if let Some(c) = sc["background"]["clip"].as_object_mut() {
            c.remove("speeds");
        }
    }
    let (s, v) = api(&sv, "POST", "/validations", Some(&json!({"document": doc})));
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["ok"], json!(true), "{v}");
    let (_, r) = api(&sv, "POST", "/renders", Some(&json!({"document": doc, "quality": "preview"})));
    wait_done(&sv, r["id"].as_str().unwrap());
}

/// 가짜 연동 앱 — `POST /integration/apis/game-assets/lookup`에 로고·스크린샷 주소를 돌려주고 그 그림 파일도 직접 서빙한다.
/// 받은 요청 본문은 `reqs`에 쌓는다. `status`가 FOUND가 아닐 때를 위해 `found`로 갈음한다.
fn fake_integration(png: Vec<u8>, found: bool) -> (u16, Arc<Mutex<Vec<Value>>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let reqs: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(vec![]));
    let r2 = reqs.clone();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut w = s;
            let mut first = String::new();
            r.read_line(&mut first).unwrap();
            let mut len = 0usize;
            loop {
                let mut h = String::new();
                r.read_line(&mut h).unwrap();
                if h.trim().is_empty() {
                    break;
                }
                if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
            }
            let mut body = vec![0u8; len];
            r.read_exact(&mut body).unwrap();
            let path = first.split_whitespace().nth(1).unwrap().to_string();
            if first.starts_with("GET /img/") {
                let _ = write!(w, "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", png.len());
                let _ = w.write_all(&png);
                continue;
            }
            let (status, resp) = if first.starts_with("POST") && path == "/integration/apis/game-assets/lookup" {
                r2.lock().unwrap().push(serde_json::from_slice(&body).unwrap_or(Value::Null));
                let base = format!("http://127.0.0.1:{port}/img");
                let asset = |kind: &str, name: &str, alpha: bool| json!({"kind": kind, "url": format!("{base}/{name}.png"), "fileId": name, "objectKey": format!("steam/1/{name}.png"), "sourceUrl": "https://example.invalid/x", "mime": "image/png", "bytes": 1, "width": 96, "height": 54, "hasAlpha": alpha});
                if found {
                    (200, json!({"status": "FOUND", "source": "steam", "appid": "1", "name": "시험 게임", "logo": asset("logo", "logo", true), "banner": asset("banner", "banner", false),
                        "screenshots": [asset("screenshot", "shot-1", false), asset("screenshot", "shot-2", false)], "colors": ["#3366ff"], "missing": [], "cached": false, "notice": "시험"}))
                } else {
                    (200, json!({"status": "NOT_FOUND", "source": "steam", "screenshots": [], "colors": [], "missing": [], "cached": false, "notice": "시험"}))
                }
            } else {
                (404, json!({"statusCode": 404}))
            };
            let b = resp.to_string();
            let _ = write!(w, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len());
        }
    });
    (port, reqs)
}

/// MCP find_game_assets → 돌아온 주소(로고·스크린샷)로 본보기 문서를 채워 validate·렌더까지 — 소재 찾기가 문서 쓰기와 이어진다.
#[test]
fn find_game_assets_over_mcp_feeds_a_document_that_renders() {
    let d = std::env::temp_dir().join(format!("video-engine-assets-png-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let ok = Command::new("ffmpeg").args(["-y", "-v", "error", "-f", "lavfi", "-i", "color=c=#ff00ff@0.6:s=96x54,format=rgba", "-frames:v", "1"]).arg(d.join("a.png")).status().unwrap();
    assert!(ok.success());
    let (ip, reqs) = fake_integration(std::fs::read(d.join("a.png")).unwrap(), true);
    let sv = start_with("assets", 1, ip);
    let call = |id: u32, name: &str, args: Value| -> Value {
        let (s, b, _) = http(sv.mcp, "POST", "/mcp", Some(&json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": args}})), &[]);
        assert_eq!(s, 200);
        serde_json::from_slice::<Value>(&b).unwrap()["result"].clone()
    };
    // 도구 목록에 있고 설명이 쓰는 법을 말한다
    let (_, b, _) = http(sv.mcp, "POST", "/mcp", Some(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}})), &[]);
    let list: Value = serde_json::from_slice(&b).unwrap();
    let t = list["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "find_game_assets").expect("find_game_assets 도구");
    assert!(t["description"].as_str().unwrap().contains("hasAlpha"));
    // 찾기: 인자가 연동 앱 계약대로 간다(appid·screenshotLimit), 결과는 그대로 온다
    let r = call(2, "find_game_assets", json!({"appid": "1145350", "screenshotLimit": 2}));
    assert!(r["isError"].is_null(), "{r}");
    let found: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(found["status"], json!("FOUND"));
    assert_eq!(reqs.lock().unwrap()[0], json!({"appid": "1145350", "screenshotLimit": 2}));
    let url = |v: &Value| v["url"].as_str().unwrap().to_string();
    let (logo, s1, s2) = (url(&found["logo"]), url(&found["screenshots"][0]), url(&found["screenshots"][1]));
    assert_eq!(found["logo"]["hasAlpha"], json!(true));
    // HTTP 경로도 같은 도구다
    let (s, v) = api(&sv, "POST", "/game-assets/lookup", Some(&json!({"name": "시험 게임"})));
    assert_eq!(s, 200, "{v}");
    assert_eq!(reqs.lock().unwrap()[1], json!({"name": "시험 게임"}));
    // 돌아온 주소로 본보기 문서를 채워 검증·렌더한다
    let (_, g) = api(&sv, "GET", "/authoring-guide", None);
    let g = json!({"example": g["usageExamples"][2]["document"]});
    let text = g["example"].to_string().replace("__GAME_NAME__", "시험 게임").replace("__CLIP_URL__", "clip.mp4").replace("__CLIP2_URL__", "clip.mp4").replace("__CLIP3_URL__", "clip.mp4").replace("__LOGO_URL__", &logo).replace("__SHOT1_URL__", &s1).replace("__SHOT2_URL__", &s2);
    let mut doc: Value = serde_json::from_str(&text).unwrap();
    doc["theme"]["font"]["display"] = json!(font());
    doc["audio"][0]["out"] = json!(4.0);
    doc["beats"] = json!({"track": 0, "mode": "grid", "times": (1..=40).map(|i| i as f64 * 0.1).collect::<Vec<_>>()});
    // 시험 소재의 박자 간격(0.1초)은 장면을 0.3~0.8초로 만든다 — 본보기의 속도 구간(장면 1초 이상 가정)은 시험에서 뺀다(속도 구간은 cli 테스트가 따로 본다).
    for sc in doc["scenes"].as_array_mut().unwrap() {
        if let Some(c) = sc["background"]["clip"].as_object_mut() {
            c.remove("speeds");
        }
    }
    let (s, v) = api(&sv, "POST", "/validations", Some(&json!({"document": doc})));
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["ok"], json!(true), "{v}");
    let (_, r) = api(&sv, "POST", "/renders", Some(&json!({"document": doc, "quality": "preview"})));
    let done = wait_done(&sv, r["id"].as_str().unwrap());
    assert_eq!(done["status"], json!("COMPLETED"), "{done}");
    // 소재를 못 찾으면 NOT_FOUND가 그대로 온다. 인자가 없으면 거절한다.
    let e = call(3, "find_game_assets", json!({}));
    assert_eq!(e["isError"], json!(true));
    assert!(e["content"][0]["text"].as_str().unwrap().contains("appid 또는 name"));
}

#[test]
fn find_game_assets_reports_not_found_and_unreachable() {
    let (ip, _) = fake_integration(vec![], false);
    let sv = start_with("assets-nf", 1, ip);
    let (s, v) = api(&sv, "POST", "/game-assets/lookup", Some(&json!({"name": "없는 게임"})));
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["status"], json!("NOT_FOUND"));
    let down = start("assets-down", 1);
    let (s, v) = api(&down, "POST", "/game-assets/lookup", Some(&json!({"appid": "1"})));
    assert_eq!(s, 502, "{v}");
    assert_eq!(v["error"]["code"], json!("INTEGRATION_UNREACHABLE"), "{v}");
}

/// scout_trailer(MCP): 앞의 검은 도입·끝의 검은 화면은 건너뛸 구간으로, 가운데 움직이는 장면은 후보로 — 접촉 시트(그림)가 함께 온다.
#[test]
fn scout_trailer_skips_black_head_and_tail_and_picks_moving_scene() {
    let (sp, _) = fake_storage();
    let sv = start("scout", sp);
    let src = sv.dir.join("scout-src.mp4");
    // 검정 3초 → 움직이는 장면 10초 → 검정 3초(소리는 가운데에만 — 사인파)
    let ok = Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-f", "lavfi", "-i", "color=c=black:s=320x180:r=24:d=3", "-f", "lavfi", "-i", "testsrc2=s=320x180:r=24:d=10", "-f", "lavfi", "-i", "color=c=black:s=320x180:r=24:d=3",
            "-f", "lavfi", "-i", "sine=f=440:d=16", "-filter_complex", "[0:v][1:v][2:v]concat=n=3:v=1:a=0,format=yuv420p[v]", "-map", "[v]", "-map", "3:a", "-shortest"])
        .arg(&src)
        .status()
        .unwrap();
    assert!(ok.success());
    let call = |id: u32, name: &str, args: Value| -> Value {
        let (s, b, _) = http(sv.mcp, "POST", "/mcp", Some(&json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": args}})), &[]);
        assert_eq!(s, 200);
        serde_json::from_slice::<Value>(&b).unwrap()["result"].clone()
    };
    let r = call(1, "scout_trailer", json!({"source": src.to_string_lossy(), "length": 4, "max": 2}));
    assert!(r["isError"].is_null(), "{r}");
    let v: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
    let skips = v["skip"].as_array().unwrap();
    assert!(skips.iter().any(|s| s["start"].as_f64().unwrap() <= 0.25 && s["end"].as_f64().unwrap() >= 2.5 && s["reason"].as_str().unwrap().starts_with("도입")), "{v}");
    assert!(skips.iter().any(|s| s["end"].as_f64().unwrap() >= 15.5 && s["reason"].as_str().unwrap().starts_with("끝")), "{v}");
    let c = v["candidates"].as_array().unwrap();
    assert!(!c.is_empty(), "{v}");
    for x in c {
        let (a, b) = (x["start"].as_f64().unwrap(), x["start"].as_f64().unwrap() + x["duration"].as_f64().unwrap());
        assert!(a >= 2.5 && b <= 13.5, "후보가 검은 구간에 걸쳤다: {x}");
    }
    // 접촉 시트: 주소가 있고 PNG 파일이 실제로 있고 이미지가 응답에 실린다
    assert!(v["contactSheet"]["url"].as_str().unwrap().starts_with("/video/apis/files/frames/"));
    let png = v["contactSheet"]["png"].as_str().unwrap();
    assert!(std::fs::read(png).unwrap().starts_with(&[0x89, b'P', b'N', b'G']));
    assert_eq!(r["content"][1]["type"], json!("image"));
    // videoId만 주고 연동 앱이 없으면 공통 오류로 알린다
    let e = call(2, "scout_trailer", json!({"videoId": "abc"}));
    assert_eq!(e["isError"], json!(true));
    assert!(e["content"][0]["text"].as_str().unwrap().contains("INTEGRATION_UNREACHABLE"));
}

/// 템플릿 — 칫솔 소개: 행 5개(이름·가격·이미지)로 반복 장면을 가진 템플릿을 저장하고, 자료를 넣어 렌더한다.
#[test]
fn template_saves_fills_and_renders_rows() {
    let sv = start("template", 1);
    let ok = Command::new("ffmpeg").args(["-y", "-v", "error", "-f", "lavfi", "-i", "color=c=#3366ff:s=96x54,format=rgba", "-frames:v", "1"]).arg(sv.dir.join("brush.png")).status().unwrap();
    assert!(ok.success());
    let text = |id: &str, y: i32, v: &str, size: i32| json!({"id": id, "kind": "text", "value": v, "box": {"x": 60, "y": y, "w": 200, "h": 80},
        "style": {"font": "display", "size": size, "color": "#ffffff", "align": "center"}});
    let template = json!({
        "version": 1, "fps": 30, "width": 320, "height": 568,
        "meta": {"title": "{{shop}} 칫솔", "description": "시험", "tags": ["t"]},
        "theme": {"font": {"display": font()}},
        "sources": {"img{{_index}}": {"kind": "image", "path": "{{img}}"}},
        "scenes": [
            {"id": "item", "seconds": 1, "elements": [
                {"id": "photo", "kind": "image", "source": "img{{_index}}", "fit": "contain", "box": {"x": 60, "y": 100, "w": 200, "h": 200}},
                text("name", 320, "{{_index}}. {{name}}", 28), text("price", 400, "{{price}}", 28)]},
            {"id": "cta", "seconds": 1, "elements": [text("cta", 200, "{{shop}}", 28)]}
        ]});
    let rows: Vec<Value> = (1..=5).map(|i| json!({"name": format!("칫솔{i}"), "price": format!("{i},900원"), "img": "brush.png"})).collect();
    let sample = json!({"data": {"shop": "칫솔몰"}, "rows": rows});
    // 견본 없이는 저장되지 않는다.
    let (s, _) = api(&sv, "POST", "/templates", Some(&json!({"name": "brush", "document": template, "repeatScene": "item"})));
    assert_eq!(s, 400);
    let (s, t) = api(&sv, "POST", "/templates", Some(&json!({"name": "brush", "document": template, "repeatScene": "item", "sample": sample})));
    assert_eq!(s, 201, "{t}");
    assert_eq!(t["params"], json!(["img", "name", "price", "shop"]));
    let (_, l) = api(&sv, "GET", "/templates", None);
    assert_eq!(l.as_array().unwrap().len(), 1);
    // 자료가 모자라면 빠진 이름을 알린다.
    let (s, e) = api(&sv, "POST", "/templates/brush/fills", Some(&json!({"rows": rows})));
    assert_eq!(s, 400);
    assert!(e["error"]["message"].as_str().unwrap().contains("shop"), "{e}");
    let (s, f) = api(&sv, "POST", "/templates/brush/fills", Some(&sample));
    assert_eq!(s, 200, "{f}");
    assert_eq!(f["validation"]["ok"], json!(true), "{f}");
    assert_eq!(f["document"]["scenes"].as_array().unwrap().len(), 6);
    assert_eq!(f["validation"]["seconds"], json!(6.0));
    let (s, r) = api(&sv, "POST", "/templates/brush/renders", Some(&json!({"data": sample["data"], "rows": rows, "quality": "preview"})));
    assert_eq!(s, 202, "{r}");
    assert_eq!(r["job_id"], r["id"]);
    let done = wait_done(&sv, r["job_id"].as_str().unwrap());
    assert_eq!(done["status"], "COMPLETED", "{done}");
    let (_, insp) = api(&sv, "GET", &format!("/renders/{}/inspection", r["job_id"].as_str().unwrap()), None);
    assert_eq!(insp["frameCountMatches"], json!(true), "{insp}");
}

#[test]
fn finished_render_quality_survives_restart() {
    let name = "quality-restart";
    let sv = start(name, 1);
    let cases = [
        (json!("preview"), json!({"name": "preview", "x264Preset": "ultrafast", "crf": 28})),
        (json!("standard"), json!({"name": "standard", "x264Preset": "veryfast", "crf": 16})),
        (json!("high"), json!({"name": "high", "x264Preset": "slow", "crf": 12})),
        (json!({"x264Preset": "slow", "crf": 20}), json!({"name": "custom", "x264Preset": "slow", "crf": 20})),
    ];
    let ids: Vec<String> = cases
        .iter()
        .map(|(asked, want)| {
            let (s, v) = api(&sv, "POST", "/renders", Some(&json!({"document": doc("화질", 1.0), "quality": asked})));
            assert_eq!(s, 202, "{v}");
            let id = v["id"].as_str().unwrap().to_string();
            let done = wait_done(&sv, &id);
            assert_eq!(done["status"], json!("COMPLETED"), "{done}");
            assert_eq!(&done["quality"], want);
            id
        })
        .collect();
    // quality 칸이 없던 때의 기록.
    let records = sv.dir.join("data/renders");
    let mut old: Value = serde_json::from_slice(&std::fs::read(records.join(format!("{}.json", ids[0]))).unwrap()).unwrap();
    old.as_object_mut().unwrap().remove("quality");
    old["id"] = json!("old-record");
    std::fs::write(records.join("old-record.json"), old.to_string()).unwrap();
    drop(sv);

    let sv = start(name, 1);
    for (id, (_, want)) in ids.iter().zip(&cases) {
        let (s, v) = api(&sv, "GET", &format!("/renders/{id}"), None);
        assert_eq!(s, 200, "{v}");
        assert_eq!(&v["quality"], want);
    }
    let (_, old) = api(&sv, "GET", "/renders/old-record", None);
    assert_eq!(old["quality"], cases[1].1);
}
