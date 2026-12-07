//! 렌더 완료·실패 알림 — `VIDEO_NOTIFY_URL`이 있을 때만 그 주소로 `POST {title, body, level}`(JSON)을 보낸다. `VIDEO_NOTIFY_TOKEN`이 있으면 `Authorization: Bearer`로 붙인다.
use crate::httpc;
use serde_json::json;

/// 알림을 보낸다. `VIDEO_NOTIFY_URL`이 없으면 아무것도 하지 않고, 실패해도 렌더에 영향을 주지 않는다(로그만).
pub fn notify(title: &str, body: &str, level: &str) {
    let Some(url) = std::env::var("VIDEO_NOTIFY_URL").ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()) else { return };
    let token = std::env::var("VIDEO_NOTIFY_TOKEN").unwrap_or_default();
    let body = json!({"title": title, "body": body, "level": level}).to_string();
    let mut headers = vec![("Content-Type", "application/json".to_string())];
    if !token.is_empty() {
        headers.push(("Authorization", format!("Bearer {token}")));
    }
    match httpc::request("POST", &url, &headers, body.as_bytes(), 5) {
        Ok(r) if r.status >= 300 => eprintln!("알림 거부({}): {}", r.status, String::from_utf8_lossy(&r.body)),
        Ok(_) => {}
        Err(e) => eprintln!("알림 실패: {e:#}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn notify_posts_with_bearer_only_when_url_set() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let h = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = s.read(&mut buf).unwrap();
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}").unwrap();
            String::from_utf8_lossy(&buf[..n]).to_string()
        });
        std::env::set_var("VIDEO_NOTIFY_URL", format!("http://127.0.0.1:{port}/v1/notify"));
        std::env::set_var("VIDEO_NOTIFY_TOKEN", "tok");
        notify("렌더 완료", "x", "info");
        let req = h.join().unwrap();
        assert!(req.starts_with("POST /v1/notify"), "{req}");
        assert!(req.to_lowercase().contains("authorization: bearer tok"), "{req}");
        std::env::remove_var("VIDEO_NOTIFY_URL");
        notify("무시", "x", "info"); // 환경이 없으면 조용히 끝난다
    }
}
