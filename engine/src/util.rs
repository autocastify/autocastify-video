//! 작은 도구 — 시각 글자·무작위 id·API 오류 꼴.
use serde_json::{json, Value};
use std::io::Read;

/// OS 난수에서 64비트를 읽는다(없으면 시각으로 대신한다).
pub fn random_u64() -> u64 {
    let mut b = [0u8; 8];
    if std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).is_ok() {
        return u64::from_le_bytes(b);
    }
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64)
}

pub fn new_id() -> String {
    format!("{:016x}", random_u64())
}

/// 지금 시각을 ISO 8601(UTC, 밀리초)로.
pub fn now_iso() -> String {
    let d = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    let (secs, ms) = (d.as_secs() as i64, d.subsec_millis());
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // civil_from_days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{ms:03}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// 공통 에러 페이로드의 원천 — `{ "error": { code, message, timestamp, details? } }`.
#[derive(Debug, Clone)]
pub struct ApiError {
    pub status: u16,
    pub code: String,
    pub message: String,
    pub details: Vec<Value>,
}

impl ApiError {
    pub fn new(status: u16, code: &str, message: impl Into<String>) -> ApiError {
        ApiError { status, code: code.into(), message: message.into(), details: vec![] }
    }
    pub fn bad(code: &str, message: impl Into<String>) -> ApiError {
        ApiError::new(400, code, message)
    }
    pub fn not_found(code: &str, message: impl Into<String>) -> ApiError {
        ApiError::new(404, code, message)
    }
    pub fn conflict(code: &str, message: impl Into<String>) -> ApiError {
        ApiError::new(409, code, message)
    }
    pub fn with_details(mut self, d: Vec<Value>) -> ApiError {
        self.details = d;
        self
    }
    /// 예상 못 한 실패 — 본문은 고정 문구, 원인은 서버 로그에만 남긴다.
    pub fn internal(e: impl std::fmt::Display) -> ApiError {
        eprintln!("내부 오류: {e:#}");
        ApiError::new(500, "INTERNAL_ERROR", "서버 내부 오류가 났다. 서버 로그를 본다.")
    }
    pub fn body(&self) -> Value {
        let mut e = json!({"code": self.code, "message": self.message, "timestamp": now_iso()});
        if !self.details.is_empty() {
            e["details"] = Value::Array(self.details.clone());
        }
        json!({"error": e})
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

pub type ApiResult<T> = Result<T, ApiError>;

impl std::error::Error for ApiError {}
