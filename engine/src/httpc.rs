//! 아주 작은 HTTP/1.1 클라이언트 — 같은 기계의 autocastify API(평문 http)를 부른다. 외부 크레이트 없이 표준 라이브러리만 쓴다.
use anyhow::{anyhow, bail, Context, Result};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

impl Response {
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|_| serde_json::Value::String(String::from_utf8_lossy(&self.body).to_string()))
    }
}

/// `http://host:port/path` → (host:port, path). https는 지원하지 않는다(로컬 연동 전용).
fn split(url: &str) -> Result<(String, String)> {
    let rest = url.strip_prefix("http://").ok_or_else(|| anyhow!("http:// 주소만 쓴다(로컬 연동 전용): {url}"))?;
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let host = if host.contains(':') { host.to_string() } else { format!("{host}:80") };
    Ok((host, path.to_string()))
}

/// 요청 하나를 보내고 응답을 모두 읽는다. `timeout_secs`는 읽기·쓰기 각각의 대기 한도.
pub fn request(method: &str, url: &str, headers: &[(&str, String)], body: &[u8], timeout_secs: u64) -> Result<Response> {
    let (host, path) = split(url)?;
    let bad = |t: &str| t.contains(['\r', '\n']);
    if bad(method) || bad(&host) || bad(&path) || path.contains(' ') || method.contains(' ') || headers.iter().any(|(k, v)| bad(k) || bad(v)) {
        bail!("요청에 줄바꿈·공백이 들어 있다(헤더 주입 거부)");
    }
    use std::net::ToSocketAddrs;
    let addr = host.to_socket_addrs().with_context(|| format!("주소를 풀지 못했다: {host}"))?.next().ok_or_else(|| anyhow!("주소가 없다: {host}"))?;
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).with_context(|| format!("연결하지 못했다: {host}"))?;
    s.set_read_timeout(Some(Duration::from_secs(timeout_secs)))?;
    s.set_write_timeout(Some(Duration::from_secs(timeout_secs)))?;
    let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nAccept: application/json\r\nContent-Length: {}\r\n", body.len());
    for (k, v) in headers {
        head += &format!("{k}: {v}\r\n");
    }
    head += "\r\n";
    s.write_all(head.as_bytes())?;
    s.write_all(body)?;
    let mut r = BufReader::new(s);
    let mut line = String::new();
    r.read_line(&mut line)?;
    let status: u16 = line.split_whitespace().nth(1).and_then(|x| x.parse().ok()).ok_or_else(|| anyhow!("응답 첫 줄을 읽지 못했다: {line:?}"))?;
    let (mut len, mut chunked) = (None, false);
    loop {
        line.clear();
        if r.read_line(&mut line)? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        let l = line.to_ascii_lowercase();
        if let Some(v) = l.strip_prefix("content-length:") {
            len = v.trim().parse::<usize>().ok();
        }
        if l.starts_with("transfer-encoding:") && l.contains("chunked") {
            chunked = true;
        }
    }
    let mut body = Vec::new();
    if chunked {
        loop {
            line.clear();
            r.read_line(&mut line)?;
            let n = usize::from_str_radix(line.trim().split(';').next().unwrap_or("0"), 16).unwrap_or(0);
            if n == 0 {
                break;
            }
            let mut chunk = vec![0u8; n];
            r.read_exact(&mut chunk)?;
            body.extend(chunk);
            let mut crlf = [0u8; 2];
            r.read_exact(&mut crlf)?;
        }
    } else if let Some(n) = len {
        body.resize(n, 0);
        r.read_exact(&mut body)?;
    } else {
        r.read_to_end(&mut body)?;
    }
    Ok(Response { status, body })
}

pub fn get_json(url: &str, timeout_secs: u64) -> Result<Response> {
    request("GET", url, &[], &[], timeout_secs)
}

pub fn post_json(url: &str, body: &serde_json::Value, timeout_secs: u64) -> Result<Response> {
    request("POST", url, &[("Content-Type", "application/json".into())], body.to_string().as_bytes(), timeout_secs)
}

/// multipart/form-data 업로드: 파일 필드 `file` 하나와 글자 필드들.
pub fn post_multipart(url: &str, fields: &[(&str, &str)], file_name: &str, file_type: &str, file: &[u8], timeout_secs: u64) -> Result<Response> {
    let boundary = format!("----video-engine-{:016x}", crate::util::random_u64());
    let mut body: Vec<u8> = Vec::new();
    let bad = |t: &str| t.contains(['\r', '\n', '"']);
    if fields.iter().any(|(k, _)| bad(k)) || bad(file_name) || bad(file_type) || fields.iter().any(|(_, v)| v.contains(&boundary)) {
        bail!("multipart 필드·파일명에 따옴표·줄바꿈을 쓸 수 없다");
    }
    for (k, v) in fields {
        body.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n").as_bytes());
    }
    body.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{file_name}\"\r\nContent-Type: {file_type}\r\n\r\n").as_bytes());
    body.extend(file);
    body.extend(format!("\r\n--{boundary}--\r\n").as_bytes());
    let ct = format!("multipart/form-data; boundary={boundary}");
    if body.len() > 1 << 31 {
        bail!("파일이 너무 크다");
    }
    request("POST", url, &[("Content-Type", ct)], &body, timeout_secs)
}
