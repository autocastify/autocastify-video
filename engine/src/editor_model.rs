//! 편집기 채팅의 모델 한 걸음 — 호출 상대를 설정으로 갈아 끼운다.
//!  ① `autocast`: 오토캐스티파이 AI 앱 `POST /ai/apis/chats/tool-turn`(사용량 기록 이름 「콘솔 영상 편집기」). provider·모델은 그 앱 설정이 정한다.
//!  ② `anthropic`: 모델 API(Messages) 직접. 키는 환경에서만 읽고 코드·문서·로그에 남기지 않는다.
//! 대화는 AI 앱 tool-turn 모양(`role`·`content`·`toolCalls`·`toolCallId`·`images`)으로 들고 다니다가 ②일 때 Messages 모양으로 바꾼다.
use crate::util::{new_id, ApiError, ApiResult};
use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};
use std::io::Write;
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// AI 앱 사용 기록에 남는 이름 — 콘솔 메신저와 가른다.
const ORIGIN_DEFINITION: &str = "콘솔 영상 편집기";
const ORIGIN_STEP: &str = "video-editor";
const ANTHROPIC_VERSION: &str = "2023-06-01";
const TIMEOUT_SECS: u64 = 135;
/// AI 앱에 닿는지 볼 때 기다리는 시간.
const REACH_TIMEOUT: Duration = Duration::from_millis(500);

#[derive(Clone, Debug, PartialEq)]
pub enum Provider {
    /// 오토캐스티파이 AI 앱.
    Autocast,
    /// 모델 API(Messages) 직접.
    Anthropic,
}

/// 모델 호출 설정 — 전부 환경에서 읽는다.
#[derive(Clone)]
pub struct ModelCfg {
    pub provider: Provider,
    /// AI 앱 주소(`AUTOCAST_AI_URL`, 기본 `http://127.0.0.1:3330`).
    pub ai_url: String,
    /// 모델 이름(`VIDEO_EDITOR_MODEL`) — 직접 부를 때만 쓴다.
    pub model: String,
    /// 모델 API 키(`VIDEO_EDITOR_API_KEY`, 없으면 `ANTHROPIC_API_KEY`).
    key: Option<String>,
    /// 키가 없을 때 사용자가 할 일(`VIDEO_EDITOR_KEY_HELP`) — 있으면 환경 변수·AI 앱 안내 대신 이 글을 낸다.
    key_help: Option<String>,
    /// 모델 API 주소(`ANTHROPIC_BASE_URL`, 기본 `https://api.anthropic.com`).
    pub base_url: String,
    /// 상대를 정하지 않았고 키도 없어 AI 앱이 된 경우.
    fallback: bool,
}

impl std::fmt::Debug for ModelCfg {
    // 키는 어디에도 찍지 않는다.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ModelCfg {{ provider: {:?}, model: {}, key: {} }}", self.provider, self.model, if self.key.is_some() { "<설정됨>" } else { "<없음>" })
    }
}

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

impl ModelCfg {
    /// `VIDEO_EDITOR_MODEL_PROVIDER`(`autocast`|`anthropic`)가 없으면 키가 있을 때 직접, 없으면 AI 앱이다.
    pub fn from_env() -> ModelCfg {
        let key = env("VIDEO_EDITOR_API_KEY").or_else(|| env("ANTHROPIC_API_KEY"));
        let chosen = env("VIDEO_EDITOR_MODEL_PROVIDER");
        let fallback = key.is_none() && !matches!(chosen.as_deref(), Some("anthropic" | "autocast"));
        let provider = match chosen.as_deref() {
            Some("anthropic") => Provider::Anthropic,
            Some("autocast") => Provider::Autocast,
            _ if key.is_some() => Provider::Anthropic,
            _ => Provider::Autocast,
        };
        ModelCfg {
            provider,
            ai_url: env("AUTOCAST_AI_URL").unwrap_or_else(|| "http://127.0.0.1:3330".into()).trim_end_matches('/').to_string(),
            model: env("VIDEO_EDITOR_MODEL").unwrap_or_else(|| "claude-sonnet-5-5".into()),
            key,
            key_help: env("VIDEO_EDITOR_KEY_HELP"),
            fallback,
            base_url: env("ANTHROPIC_BASE_URL").unwrap_or_else(|| "https://api.anthropic.com".into()).trim_end_matches('/').to_string(),
        }
    }

    /// 지금 모델을 부를 수 있는가. 직접 부를 때는 키가 있는지만, AI 앱은 주소에 TCP로 닿는지만 본다.
    /// 오류 글은 사람이 할 일까지 말하고 키 값을 담지 않는다.
    pub fn ready(&self) -> ApiResult<()> {
        const KEY: &str = "VIDEO_EDITOR_API_KEY(또는 ANTHROPIC_API_KEY)";
        let help = self.key_help.as_ref().map(|h| format!("모델 API 키가 없다 — {h}"));
        match self.provider {
            Provider::Anthropic if self.key.is_none() => Err(ApiError::bad("MODEL_NOT_CONFIGURED", help.unwrap_or_else(|| format!("모델 API 키가 없다 — 환경 변수 {KEY}를 준다")))),
            Provider::Autocast if !reachable(&self.ai_url) => {
                let url = &self.ai_url;
                let why = if self.fallback {
                    help.unwrap_or_else(|| format!("모델 API 키가 없고 AI 앱({url})에도 닿지 않는다 — 환경 변수 {KEY}를 주거나 AI 앱을 띄운다(주소는 AUTOCAST_AI_URL)"))
                } else {
                    format!("AI 앱({url})에 닿지 않는다 — AI 앱을 띄우거나 주소(AUTOCAST_AI_URL)를 고친다")
                };
                Err(ApiError::conflict("MODEL_UNAVAILABLE", why))
            }
            _ => Ok(()),
        }
    }

    /// 설정을 사람이 읽는 한 줄로(키 값은 없다).
    pub fn describe(&self) -> String {
        match self.provider {
            Provider::Autocast => format!("오토캐스티파이 AI 앱({})", self.ai_url),
            Provider::Anthropic => format!("모델 API 직접({}, 모델 {})", self.base_url, self.model),
        }
    }
}

/// `http://host[:port]` 주소에 TCP 연결이 되는가.
fn reachable(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else { return false };
    let host = rest.split('/').next().unwrap_or("");
    let host = if host.contains(':') { host.to_string() } else { format!("{host}:80") };
    host.to_socket_addrs().is_ok_and(|mut a| a.any(|a| TcpStream::connect_timeout(&a, REACH_TIMEOUT).is_ok()))
}

fn pct_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// 모델 한 걸음 — `{text?, toolCalls?, imagesIgnored?}`.
pub fn turn(cfg: &ModelCfg, work_dir: &Path, system: &str, messages: &[Value], tools: &[Value]) -> Result<Value> {
    match cfg.provider {
        Provider::Autocast => turn_autocast(cfg, system, messages, tools),
        Provider::Anthropic => turn_anthropic(cfg, work_dir, system, messages, tools),
    }
}

fn turn_autocast(cfg: &ModelCfg, system: &str, messages: &[Value], tools: &[Value]) -> Result<Value> {
    let body = serde_json::to_vec(&json!({"purpose": "chat", "system": system, "messages": messages, "tools": tools}))?;
    let headers = [("Content-Type", "application/json".to_string()), ("x-autocast-definition", pct_encode(ORIGIN_DEFINITION)), ("x-autocast-step", ORIGIN_STEP.to_string())];
    let r = crate::httpc::request("POST", &format!("{}/ai/apis/chats/tool-turn", cfg.ai_url), &headers, &body, TIMEOUT_SECS)?;
    if !(200..300).contains(&r.status) {
        bail!("AI 앱이 답하지 못했다({}): {}", r.status, String::from_utf8_lossy(&r.body).chars().take(200).collect::<String>());
    }
    serde_json::from_slice(&r.body).context("AI 앱 응답이 JSON이 아니다")
}

/// tool-turn 대화를 Messages 요청 본문으로 바꾼다 — 순수 함수.
pub fn to_anthropic(model: &str, system: &str, messages: &[Value], tools: &[Value]) -> Value {
    // (role, content blocks) — 같은 역할이 이어지면 한 말로 합친다(도구 결과 뒤에 붙는 그림 말 포함).
    let mut out: Vec<(String, Vec<Value>)> = vec![];
    let mut push = |role: &str, blocks: Vec<Value>| {
        if blocks.is_empty() {
            return;
        }
        match out.last_mut() {
            Some((r, b)) if r == role => b.extend(blocks),
            _ => out.push((role.to_string(), blocks)),
        }
    };
    for m in messages {
        let content = m["content"].as_str().unwrap_or("");
        match m["role"].as_str().unwrap_or("") {
            "assistant" => {
                let mut blocks = vec![];
                if !content.is_empty() {
                    blocks.push(json!({"type": "text", "text": content}));
                }
                for c in m["toolCalls"].as_array().into_iter().flatten() {
                    blocks.push(json!({"type": "tool_use", "id": c["id"], "name": c["name"], "input": c["arguments"]}));
                }
                push("assistant", blocks);
            }
            "tool" => push("user", vec![json!({"type": "tool_result", "tool_use_id": m["toolCallId"], "content": if content.is_empty() { "(빈 결과)" } else { content }})]),
            _ => {
                let mut blocks = vec![];
                for img in m["images"].as_array().into_iter().flatten() {
                    if let Some(l) = img["label"].as_str().filter(|l| !l.is_empty()) {
                        blocks.push(json!({"type": "text", "text": l}));
                    }
                    blocks.push(json!({"type": "image", "source": {"type": "base64", "media_type": img["mediaType"], "data": img["data"]}}));
                }
                blocks.push(json!({"type": "text", "text": if content.is_empty() { "(말 없음)" } else { content }}));
                push("user", blocks);
            }
        }
    }
    let tools: Vec<Value> = tools.iter().map(|t| json!({"name": t["name"], "description": t["description"], "input_schema": t["inputSchema"]})).collect();
    let mut req = json!({
        "model": model,
        "max_tokens": 8192,
        "system": system,
        "messages": out.into_iter().map(|(role, content)| json!({"role": role, "content": content})).collect::<Vec<_>>(),
    });
    if !tools.is_empty() {
        req["tools"] = Value::Array(tools);
    }
    req
}

/// Messages 응답을 tool-turn 결과(`{text, toolCalls}`)로 바꾼다 — 순수 함수.
pub fn from_anthropic(resp: &Value) -> Value {
    let mut text = String::new();
    let mut calls = vec![];
    for b in resp["content"].as_array().into_iter().flatten() {
        match b["type"].as_str() {
            Some("text") => text.push_str(b["text"].as_str().unwrap_or("")),
            Some("tool_use") => calls.push(json!({"id": b["id"], "name": b["name"], "arguments": b["input"]})),
            _ => {}
        }
    }
    let mut out = json!({});
    if !text.is_empty() {
        out["text"] = json!(text);
    }
    if !calls.is_empty() {
        out["toolCalls"] = Value::Array(calls);
    }
    out
}

fn turn_anthropic(cfg: &ModelCfg, work_dir: &Path, system: &str, messages: &[Value], tools: &[Value]) -> Result<Value> {
    let key = cfg.key.as_deref().ok_or_else(|| anyhow!("모델 API 키가 없다"))?;
    if key.contains(['"', '\\', '\r', '\n']) {
        bail!("모델 API 키에 쓸 수 없는 글자가 있다");
    }
    let body = serde_json::to_vec(&to_anthropic(&cfg.model, system, messages, tools))?;
    // 키가 프로세스 목록(ps)에 보이지 않게 curl 설정을 표준입력으로 넘기고, 본문은 임시 파일로 준다.
    std::fs::create_dir_all(work_dir)?;
    let body_path: PathBuf = work_dir.join(format!(".req-{}.json", new_id()));
    std::fs::write(&body_path, &body)?;
    let result = (|| -> Result<Value> {
        let conf = format!(
            "url = \"{}/v1/messages\"\nrequest = \"POST\"\nheader = \"x-api-key: {key}\"\nheader = \"anthropic-version: {ANTHROPIC_VERSION}\"\nheader = \"content-type: application/json\"\ndata-binary = \"@{}\"\nmax-time = {TIMEOUT_SECS}\nsilent\nshow-error\nwrite-out = \"\\n%{{http_code}}\"\n",
            cfg.base_url,
            body_path.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"")
        );
        let mut child = Command::new("curl").args(["-K", "-"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().context("curl를 실행하지 못했다")?;
        child.stdin.take().ok_or_else(|| anyhow!("curl 표준입력"))?.write_all(conf.as_bytes())?;
        let out = child.wait_with_output()?;
        if !out.status.success() {
            bail!("모델 API 호출 실패: {}", String::from_utf8_lossy(&out.stderr).chars().take(200).collect::<String>());
        }
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let (resp_body, code) = text.rsplit_once('\n').ok_or_else(|| anyhow!("모델 API 응답을 읽지 못했다"))?;
        let status: u16 = code.trim().parse().unwrap_or(0);
        if !(200..300).contains(&status) {
            let detail = serde_json::from_str::<Value>(resp_body).ok().and_then(|v| v["error"]["message"].as_str().map(String::from)).unwrap_or_else(|| resp_body.chars().take(200).collect());
            bail!("모델 API가 답하지 못했다({status}): {detail}");
        }
        Ok(from_anthropic(&serde_json::from_str::<Value>(resp_body).context("모델 API 응답이 JSON이 아니다")?))
    })();
    let _ = std::fs::remove_file(&body_path);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 대화를_메시지_모양으로_바꾼다() {
        let msgs = vec![
            json!({"role": "user", "content": "만들어줘", "images": [{"mediaType": "image/png", "data": "AAA", "label": "프레임 1.00초"}]}),
            json!({"role": "assistant", "content": "", "toolCalls": [{"id": "t1", "name": "describe_schema", "arguments": {}}]}),
            json!({"role": "tool", "toolCallId": "t1", "name": "describe_schema", "content": "{}"}),
            json!({"role": "user", "content": "[첨부 그림] 시트"}),
        ];
        let tools = vec![json!({"name": "describe_schema", "description": "d", "inputSchema": {"type": "object"}})];
        let r = to_anthropic("m", "sys", &msgs, &tools);
        assert_eq!(r["system"], "sys");
        let m = r["messages"].as_array().unwrap();
        assert_eq!(m.len(), 3); // 도구 결과와 뒤따르는 사람 말은 한 말로 합친다
        assert_eq!(m[0]["content"][0]["text"], "프레임 1.00초");
        assert_eq!(m[0]["content"][1]["type"], "image");
        assert_eq!(m[1]["content"][0]["type"], "tool_use");
        assert_eq!(m[2]["content"][0]["type"], "tool_result");
        assert_eq!(m[2]["content"][1]["text"], "[첨부 그림] 시트");
        assert_eq!(r["tools"][0]["input_schema"]["type"], "object");
    }

    #[test]
    fn 응답을_도구_호출과_글로_나눈다() {
        let r = from_anthropic(&json!({"content": [{"type": "text", "text": "봅니다"}, {"type": "tool_use", "id": "x", "name": "get_timeline", "input": {"documentId": "d"}}]}));
        assert_eq!(r["text"], "봅니다");
        assert_eq!(r["toolCalls"][0]["arguments"]["documentId"], "d");
        assert!(from_anthropic(&json!({"content": []})).get("text").is_none());
    }

    #[test]
    fn 키는_디버그_출력에_없다() {
        let cfg = ModelCfg { provider: Provider::Anthropic, ai_url: String::new(), model: "m".into(), key: Some("sk-secret".into()), key_help: None, base_url: String::new(), fallback: false };
        assert!(!format!("{cfg:?}").contains("sk-secret"));
        assert!(cfg.ready().is_ok());
        let none = ModelCfg { key: None, ..cfg };
        assert!(none.ready().is_err());
    }
}
