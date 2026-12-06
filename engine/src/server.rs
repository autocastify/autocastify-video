//! HTTP 서버 — 표준 라이브러리만 쓴다. 둘을 연다: REST(기본 3500, `/video/apis/…`)와 MCP(기본 3510, `POST /mcp`). 둘 다 127.0.0.1에만 묶는다.
use crate::ops::{self, Ctx};
use crate::util::{ApiError, ApiResult};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

const MAX_BODY: usize = 64 << 20;
const API: &str = "/video/apis";

struct Req {
    method: String,
    path: String,
    query: Vec<(String, String)>,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Req {
    fn header(&self, k: &str) -> Option<&str> {
        self.headers.iter().find(|(h, _)| h.eq_ignore_ascii_case(k)).map(|(_, v)| v.as_str())
    }
    fn q(&self, k: &str) -> Option<&str> {
        self.query.iter().find(|(h, _)| h == k).map(|(_, v)| v.as_str())
    }
    /// JSON 본문(없으면 빈 객체).
    fn json(&self) -> ApiResult<Value> {
        if self.body.iter().all(|b| b.is_ascii_whitespace()) {
            return Ok(json!({}));
        }
        match serde_json::from_slice::<Value>(&self.body) {
            Ok(v) if v.is_object() => Ok(v),
            Ok(_) => Err(ApiError::bad("INVALID_BODY", "본문은 JSON 객체여야 한다")),
            Err(e) => Err(ApiError::bad("INVALID_JSON", format!("본문이 JSON이 아니다: {e}"))),
        }
    }
}

enum Resp {
    Json(u16, Value),
    File { path: std::path::PathBuf, content_type: &'static str, inline_name: String },
}

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => {
                if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
                out.push(b'%');
                i += 1;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn read_req(r: &mut BufReader<TcpStream>) -> Result<Option<Req>, ApiError> {
    let mut line = String::new();
    if r.read_line(&mut line).map_err(|_| ApiError::bad("BAD_REQUEST", "요청을 읽지 못했다"))? == 0 {
        return Ok(None);
    }
    let mut it = line.split_whitespace();
    let (method, target) = (it.next().unwrap_or("").to_string(), it.next().unwrap_or("").to_string());
    if method.is_empty() || target.is_empty() {
        return Err(ApiError::bad("BAD_REQUEST", "요청 첫 줄이 이상하다"));
    }
    let (path, qs) = target.split_once('?').unwrap_or((&target, ""));
    let query = qs.split('&').filter(|p| !p.is_empty()).map(|p| p.split_once('=').map_or((pct_decode(p), String::new()), |(k, v)| (pct_decode(k), pct_decode(v)))).collect();
    let mut headers = vec![];
    loop {
        line.clear();
        if r.read_line(&mut line).map_err(|_| ApiError::bad("BAD_REQUEST", "헤더를 읽지 못했다"))? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_string(), v.trim().to_string()));
        }
    }
    let len: usize = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("content-length")).and_then(|(_, v)| v.parse().ok()).unwrap_or(0);
    if len > MAX_BODY {
        return Err(ApiError::new(413, "BODY_TOO_LARGE", "본문이 너무 크다(64MiB 한도)"));
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body).map_err(|_| ApiError::bad("BAD_REQUEST", "본문을 끝까지 읽지 못했다"))?;
    Ok(Some(Req { method, path: pct_decode(path), query, headers, body }))
}

/// DNS 리바인딩·CSRF 방어: Host는 루프백 이름만, Origin은 없어야 하며, 본문이 있는 요청은 application/json이어야 한다(브라우저 폼·단순 요청 차단).
fn guard(req: &Req) -> Result<(), ApiError> {
    let host = req.header("host").unwrap_or("");
    let name = if let Some(rest) = host.strip_prefix('[') { rest.split(']').next().unwrap_or("") } else { host.split(':').next().unwrap_or("") };
    if !matches!(name, "127.0.0.1" | "localhost" | "::1") {
        return Err(ApiError::new(403, "FORBIDDEN_HOST", "Host가 루프백 주소가 아니다"));
    }
    if req.header("origin").is_some() {
        return Err(ApiError::new(403, "FORBIDDEN_ORIGIN", "브라우저 출처(Origin) 요청은 받지 않는다"));
    }
    if !req.body.is_empty() && !req.header("content-type").unwrap_or("").to_ascii_lowercase().starts_with("application/json") {
        return Err(ApiError::new(415, "UNSUPPORTED_MEDIA_TYPE", "본문은 Content-Type: application/json이어야 한다"));
    }
    Ok(())
}

fn status_text(s: u16) -> &'static str {
    match s {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        206 => "Partial Content",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        403 => "Forbidden",
        413 => "Payload Too Large",
        415 => "Unsupported Media Type",
        416 => "Range Not Satisfiable",
        502 => "Bad Gateway",
        _ => "Internal Server Error",
    }
}

fn write_json(w: &mut TcpStream, status: u16, v: &Value) -> std::io::Result<()> {
    let body = serde_json::to_vec(v).unwrap_or_default();
    write!(w, "HTTP/1.1 {status} {}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", status_text(status), body.len())?;
    w.write_all(&body)
}

/// 파일을 낸다. `Range: bytes=a-b`(영상 탐색)를 받는다.
fn write_file(w: &mut TcpStream, req: &Req, path: &std::path::Path, ct: &str, name: &str) -> std::io::Result<()> {
    let mut f = std::fs::File::open(path)?;
    let size = f.metadata()?.len();
    let (mut start, mut end, mut status) = (0u64, size.saturating_sub(1), 200u16);
    if let Some(r) = req.header("range").and_then(|r| r.strip_prefix("bytes=")) {
        let (a, b) = r.split_once('-').unwrap_or((r, ""));
        match (a.parse::<u64>(), b.parse::<u64>()) {
            (Ok(a), Ok(b)) => (start, end) = (a, b.min(size.saturating_sub(1))),
            (Ok(a), Err(_)) => start = a,
            (Err(_), Ok(n)) => start = size.saturating_sub(n),
            _ => {}
        }
        if start > end || start >= size {
            return write_json(w, 416, &ApiError::new(416, "RANGE_NOT_SATISFIABLE", "범위가 파일 밖이다").body());
        }
        status = 206;
    }
    let len = end - start + 1;
    let mut head = format!("HTTP/1.1 {status} {}\r\nContent-Type: {ct}\r\nContent-Length: {len}\r\nAccept-Ranges: bytes\r\nContent-Disposition: inline; filename=\"{name}\"\r\nConnection: close\r\n", status_text(status));
    if status == 206 {
        head += &format!("Content-Range: bytes {start}-{end}/{size}\r\n");
    }
    head += "\r\n";
    w.write_all(head.as_bytes())?;
    if req.method == "HEAD" {
        return Ok(());
    }
    f.seek(SeekFrom::Start(start))?;
    std::io::copy(&mut f.take(len), w)?;
    Ok(())
}

fn ok(v: ApiResult<Value>) -> ApiResult<Resp> {
    v.map(|v| Resp::Json(200, v))
}

fn route(ctx: &Ctx, req: &Req) -> ApiResult<Resp> {
    let Some(rest) = req.path.strip_prefix(API) else { return Err(ApiError::not_found("NOT_FOUND", format!("없는 경로: {}", req.path))) };
    let parts: Vec<&str> = rest.split('/').filter(|s| !s.is_empty()).collect();
    let m = req.method.as_str();
    match (m, parts.as_slice()) {
        ("GET", ["health"]) => Ok(Resp::Json(200, json!({"ok": true, "service": "autocastify-video", "version": env!("CARGO_PKG_VERSION"), "time": crate::util::now_iso()}))),
        ("GET", ["describe"]) => Ok(Resp::Json(200, ops::describe())),
        ("GET", ["authoring-guide"]) => Ok(Resp::Json(200, ops::authoring_guide())),
        ("GET", ["formats"]) | ("GET", ["settings", "catalog"]) => Ok(Resp::Json(200, crate::settings::catalog())),
        ("POST", ["validations"]) => ok(ops::validate(ctx, &req.json()?)),
        ("POST", ["frames"]) => ops::frame(ctx, &req.json()?).map(|(v, _)| Resp::Json(200, v)),
        ("POST", ["timelines"]) => ok(ops::timeline_of(ctx, &req.json()?)),
        ("POST", ["settings"]) => ok(ops::settings_of(ctx, &req.json()?)),
        ("POST", ["beats"]) => ok(ops::beats(&req.json()?)),
        ("POST", ["trailers", "lookup"]) => ok(ops::find_trailer(ctx, &req.json()?)),
        ("POST", ["game-assets", "lookup"]) => ok(ops::find_game_assets(ctx, &req.json()?)),
        ("POST", ["trailers", "scout"]) => ops::scout_trailer(ctx, &req.json()?).map(|(v, _)| Resp::Json(200, v)),
        ("POST", ["clips"]) => ok(ops::fetch_clip(ctx, &req.json()?)),
        ("GET", ["files", "frames", name]) => {
            if !name.ends_with(".png") || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '.') {
                return Err(ApiError::not_found("NOT_FOUND", "없는 파일"));
            }
            let path = ctx.data.join("frames").join(name);
            if !path.exists() {
                return Err(ApiError::not_found("FILE_NOT_FOUND", "없는 프레임 파일"));
            }
            Ok(Resp::File { path, content_type: "image/png", inline_name: name.to_string() })
        }
        // 렌더 작업
        ("POST", ["renders"]) => ops::submit_render(ctx, &req.json()?).map(|v| Resp::Json(202, v)),
        ("GET", ["renders"]) => Ok(Resp::Json(200, ctx.jobs.list(req.q("status")))),
        ("GET", ["renders", id]) => ok(ctx.jobs.get(id)),
        ("DELETE", ["renders", id]) => ok(ctx.jobs.cancel(id)),
        ("GET", ["renders", id, "video"]) | ("HEAD", ["renders", id, "video"]) => {
            let path = ctx.jobs.video_path(id)?;
            Ok(Resp::File { path, content_type: "video/mp4", inline_name: format!("{id}.mp4") })
        }
        ("GET", ["renders", id, "inspection"]) => ok(ops::inspect_render(ctx, id)),
        // 문서 등록·판
        ("POST", ["documents"]) => ops::document_create(ctx, &req.json()?).map(|v| Resp::Json(201, v)),
        ("GET", ["documents"]) => ok(ops::document_list(ctx)),
        ("GET", ["documents", id]) => ok(ops::document_get(ctx, &json!({"documentId": id, "version": req.q("version").and_then(|v| v.parse::<u64>().ok())}))),
        ("POST", ["documents", id, "versions"]) => {
            let mut b = req.json()?;
            b["documentId"] = json!(id);
            ops::document_add_version(ctx, &b).map(|v| Resp::Json(201, v))
        }
        ("POST", ["documents", id, "revert"]) => {
            let mut b = req.json()?;
            b["documentId"] = json!(id);
            ops::document_revert(ctx, &b).map(|v| Resp::Json(201, v))
        }
        ("GET", ["documents", id, "timeline"]) => ok(ops::timeline_of(ctx, &json!({"documentId": id, "version": req.q("version").and_then(|v| v.parse::<u64>().ok())}))),
        ("GET", ["documents", id, "settings"]) => ok(ops::settings_of(ctx, &json!({"documentId": id, "version": req.q("version").and_then(|v| v.parse::<u64>().ok())}))),
        ("POST", ["documents", id, "comparisons"]) => {
            let mut b = req.json()?;
            b["documentId"] = json!(id);
            ops::compare(ctx, &b).map(|(v, _)| Resp::Json(200, v))
        }
        (_, ["health"] | ["describe"] | ["authoring-guide"] | ["formats"] | ["renders"] | ["renders", _] | ["documents"] | ["documents", _]) => Err(ApiError::new(405, "METHOD_NOT_ALLOWED", format!("{m}는 이 경로에서 쓸 수 없다"))),
        _ => Err(ApiError::not_found("NOT_FOUND", format!("없는 경로: {m} {}", req.path))),
    }
}

fn handle_rest(ctx: &Ctx, stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
    let mut w = match stream.try_clone() {
        Ok(w) => w,
        Err(_) => return,
    };
    let mut r = BufReader::new(stream);
    let req = match read_req(&mut r) {
        Ok(Some(r)) => r,
        Ok(None) => return,
        Err(e) => {
            let _ = write_json(&mut w, e.status, &e.body());
            return;
        }
    };
    if let Err(e) = guard(&req) {
        let _ = write_json(&mut w, e.status, &e.body());
        return;
    }
    let _ = match route(ctx, &req) {
        Ok(Resp::Json(s, v)) => write_json(&mut w, s, &v),
        Ok(Resp::File { path, content_type, inline_name }) => write_file(&mut w, &req, &path, content_type, &inline_name),
        Err(e) => write_json(&mut w, e.status, &e.body()),
    };
}

fn handle_mcp(ctx: &Ctx, stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
    let mut w = match stream.try_clone() {
        Ok(w) => w,
        Err(_) => return,
    };
    let mut r = BufReader::new(stream);
    let req = match read_req(&mut r) {
        Ok(Some(r)) => r,
        Ok(None) => return,
        Err(e) => {
            let _ = write_json(&mut w, e.status, &e.body());
            return;
        }
    };
    if let Err(e) = guard(&req) {
        let _ = write_json(&mut w, e.status, &e.body());
        return;
    }
    if req.path != "/mcp" {
        let _ = write_json(&mut w, 404, &ApiError::not_found("NOT_FOUND", "MCP 경로는 /mcp").body());
        return;
    }
    if req.method != "POST" {
        let _ = write_json(&mut w, 405, &ApiError::new(405, "METHOD_NOT_ALLOWED", "MCP는 POST /mcp(JSON-RPC)만 받는다").body());
        return;
    }
    let msg: Value = match serde_json::from_slice(&req.body) {
        Ok(v) => v,
        Err(e) => {
            let _ = write_json(&mut w, 400, &json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": format!("JSON 해석 실패: {e}")}}));
            return;
        }
    };
    let out = if let Some(batch) = msg.as_array() {
        let rs: Vec<Value> = batch.iter().filter_map(|m| crate::mcp::handle(ctx, m)).collect();
        if rs.is_empty() { None } else { Some(Value::Array(rs)) }
    } else {
        crate::mcp::handle(ctx, &msg)
    };
    let _ = match out {
        Some(v) => write_json(&mut w, 200, &v),
        None => write!(w, "HTTP/1.1 202 Accepted\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
    };
}

/// REST(`rest_port`)와 MCP(`mcp_port`, None이면 안 연다)를 열고 돌려주지 않는다. 포트 0은 운영체제가 고른다(시작할 때 찍는 주소로 안다).
pub fn serve(ctx: Arc<Ctx>, rest_port: u16, mcp_port: Option<u16>) -> anyhow::Result<()> {
    let rest = TcpListener::bind(("127.0.0.1", rest_port))?;
    eprintln!("REST http://127.0.0.1:{}{}", rest.local_addr()?.port(), API);
    if let Some(mcp_port) = mcp_port {
        let mcp = TcpListener::bind(("127.0.0.1", mcp_port))?;
        eprintln!("MCP  http://127.0.0.1:{}/mcp", mcp.local_addr()?.port());
        let c = ctx.clone();
        std::thread::spawn(move || {
            for s in mcp.incoming().flatten() {
                let c = c.clone();
                std::thread::spawn(move || handle_mcp(&c, s));
            }
        });
    }
    for s in rest.incoming().flatten() {
        let c = ctx.clone();
        std::thread::spawn(move || handle_rest(&c, s));
    }
    Ok(())
}
