//! 하이브 앱 연동 — `HIVE_APP_API`가 있을 때만 쓴다. 앱 → 하이브 알림(`POST $HIVE_APP_API/v1/notify`)과 앱 데이터 폴더.
use crate::httpc;
use serde_json::json;
use std::path::PathBuf;

/// 하이브가 앱으로 띄웠으면 앱 데이터 폴더(`HIVE_APP_DATA`).
pub fn app_data() -> Option<PathBuf> {
    std::env::var("HIVE_APP_DATA").ok().filter(|v| !v.trim().is_empty()).map(PathBuf::from)
}

/// 하이브에 알림을 보낸다. `HIVE_APP_API`가 없으면 아무것도 하지 않고, 실패해도 렌더에 영향을 주지 않는다(로그만).
pub fn notify(title: &str, body: &str, level: &str) {
    let Some(api) = std::env::var("HIVE_APP_API").ok().filter(|v| !v.trim().is_empty()) else { return };
    let token = std::env::var("HIVE_APP_TOKEN").unwrap_or_default();
    let url = format!("{}/v1/notify", api.trim_end_matches('/'));
    let body = json!({"title": title, "body": body, "level": level}).to_string();
    let headers = [("Content-Type", "application/json".to_string()), ("Authorization", format!("Bearer {token}"))];
    match httpc::request("POST", &url, &headers, body.as_bytes(), 5) {
        Ok(r) if r.status >= 300 => eprintln!("하이브 알림 거부({}): {}", r.status, String::from_utf8_lossy(&r.body)),
        Ok(_) => {}
        Err(e) => eprintln!("하이브 알림 실패: {e:#}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn notify_posts_with_bearer_only_when_api_set() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let h = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut buf = [0u8; 4096];
            let n = s.read(&mut buf).unwrap();
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}").unwrap();
            String::from_utf8_lossy(&buf[..n]).to_string()
        });
        std::env::set_var("HIVE_APP_API", format!("http://127.0.0.1:{port}"));
        std::env::set_var("HIVE_APP_TOKEN", "tok");
        notify("렌더 완료", "x", "info");
        let req = h.join().unwrap();
        assert!(req.starts_with("POST /v1/notify"), "{req}");
        assert!(req.to_lowercase().contains("authorization: bearer tok"), "{req}");
        std::env::remove_var("HIVE_APP_API");
        notify("무시", "x", "info"); // 환경이 없으면 조용히 끝난다
    }
}
