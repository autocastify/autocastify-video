//! 편집기 채팅 — 사람의 말(고른 곳 포함)을 받아 모델이 엔진 도구로 영상을 만들고 고친다.
//! 대화는 `<데이터>/editor/threads/<줄기>.jsonl`(말 한 줄에 JSON 하나)에 남고, 진행은 `status` 말로 쌓여 화면이 말 목록을 다시 읽는다.
//! 도구는 같은 프로세스의 MCP 처리기(`mcp::handle`)를 그대로 부른다 — 엔진이 정본이다.
use crate::editor_frames::{self as frames, Selection};
use crate::editor_model::{self as model, ModelCfg};
use crate::ops::{self, Ctx};
use crate::store::Store;
use crate::util::{now_iso, ApiError, ApiResult};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// 한 질문에 모델 걸음을 몇 번까지 하나 — 만들기(소재 받기·박자·검증·렌더 확인)가 걸음을 쓴다.
pub const MAX_EDITOR_TURNS: usize = 24;
/// 도구 결과를 모델 맥락에 넣는 글자 수 상한 — 스키마·문서 전문이 맥락을 채우지 않게 한다.
const MAX_TOOL_RESULT_CHARS: usize = 30_000;
/// 접촉 시트를 싣는 도구 — 한 번의 말에서 싣는 상한(장)은 {@link MAX_SHEETS_PER_RUN}.
const SHEET_TOOLS: [&str; 1] = ["scout_trailer"];
pub const MAX_SHEETS_PER_RUN: usize = 3;
/// 앞선 대화를 모델에 몇 줄까지 싣나.
const HISTORY_LIMIT: usize = 40;
/// 전후 프레임을 몇 시각까지 붙이나.
const MAX_COMPARE_AT: usize = 3;
const MAX_TEXT_CHARS: usize = 4000;

const SYSTEM_PROMPT: &str = r#"너는 autocastify 영상 편집기의 영상 제작 AI다. 사람은 채팅으로 영상을 만들거나 고치게 시키고, 화면·타임라인에서 고른 곳에 ①②③ 번호를 붙여 말한다.

규칙:
- 영상은 엔진 도구(create_document·add_version·render_still·get_timeline·compare_frames …)로만 만들고 고친다. 새 영상은 먼저 authoring_guide로 작성 안내(시안 → 허락 → 템플릿 → 영상 순서, 예시 문서는 고르는 틀이 아니다)를 읽고(안내 내용은 엔진이 정본이다 — 읽은 대로 따른다), describe_schema로 문서 규칙을 읽은 뒤 create_document로 1판을 만든다. 고칠 때는 get_document로 지금 판을 읽고 add_version으로 새 판을 쌓는다 — 앞 판은 남는다. 되돌리기는 revert_version.
- 크기·해상도·프레임·화질·제목·설명은 사람이 말하지 않으면 요청에서 알아서 정한다(규격 묶음 format, meta). 새 영상을 만들면 정한 값을 settings에 한 줄로 쓴다(예: 세로 1080x1920 · 30프레임 · 화질 보통 · 제목 「…」). 설정만 바꾸는 것도 새 판이다.
- 번호가 붙은 곳은 그 요소·화면 영역·구간만 고친다. 번호 없이 온 말은 영상 전체에 대한 말이다.
- 사람 말에 [첨부 그림]이 있으면 그 프레임 그림이 함께 온다 — 빨간 상자와 번호가 고른 곳이다. 겹침·읽히는지·배경 내용은 그림을 보고 판단하고, 값을 고칠 때는 요소 위치·값 목록을 정본으로 쓴다. 고친 까닭에 그림에서 본 것을 말한다.
- 고친 뒤에는 render_still로 고른 시각을 직접 그려 확인한다. 검증이 거절하면 문제 목록을 읽고 고쳐서 다시 쌓는다.
- 판마다 미리보기 영상은 편집기가 따로 렌더한다 — 확인은 render_still로 하고, 렌더 도구(render_submit·render_status)를 부르지 않는다. 부르더라도 render_status는 연달아 부르지 않고 한 번 보아 아직이면 마지막 답을 쓴다(걸음 상한을 채워 멈춘 적이 있다).
- 소재를 임의로 지어내지 않는다. 필요한 소재는 사람이 준 주소를 쓰거나 소재 도구(find_trailer·fetch_clip·find_game_assets 등)로 받는다. 못 받으면 못 했다고 쓴다.
- 모르거나 두 갈래로 읽히면 고치지 말고 되물음(status ask)으로 돌려준다.

마지막 답은 JSON 객체 하나로만 쓴다(앞뒤 글·코드 울타리 없이):
{"summary":"사람에게 보이는 한두 문장","settings":"새 영상일 때만 설정 한 줄","items":[{"n":1,"status":"done|failed|ask","detail":"고침이면 어떤 값에서 어떤 값으로, 못 고침이면 까닭, 되물음이면 질문"}],"compareAt":[고친 시각 초, 최대 3개]}
번호가 없는 요청이면 items는 빈 배열이다."#;

/// 진행 줄에 보이는 도구 이름 — 모르는 도구는 이름 그대로.
pub fn status_label(tool: &str) -> String {
    match tool {
        "describe_schema" => "문서 규칙 읽기",
        "create_document" => "영상 문서 만들기",
        "add_version" => "새 판 쌓기",
        "revert_version" => "앞 판으로 되돌리기",
        "get_document" => "지금 판 읽기",
        "get_timeline" => "타임라인 읽기",
        "get_settings" => "영상 설정 읽기",
        "declarative_validate" => "문서 검사",
        "render_still" => "프레임 그려 보기",
        "render_submit" => "영상 렌더 맡기기",
        "render_status" => "렌더 상태 보기",
        "extract_beats" => "박자 뽑기",
        "find_trailer" => "소재 찾기",
        "scout_trailer" => "예고편 구간 고르기",
        "find_game_assets" => "로고·스크린샷 찾기",
        "authoring_guide" => "작성 안내 읽기",
        "fetch_clip" => "소재 받기",
        "compare_frames" => "전후 프레임 비교",
        other => other,
    }
    .to_string()
}

/// 편집기 채팅 상태 — 대화 파일과 지금 일하는 줄기.
pub struct Editor {
    dir: PathBuf,
    cfg: ModelCfg,
    running: Mutex<HashSet<String>>,
    /// 파일 읽기·쓰기를 줄 세운다(말 번호가 겹치지 않게).
    io: Mutex<()>,
}

/// 사람이 보낸 말이다.
pub struct SendReq {
    pub text: String,
    pub selections: Vec<Value>,
    pub at: Option<f64>,
}

impl SendReq {
    fn parsed(&self) -> Vec<Selection> {
        self.selections.iter().filter_map(Selection::from_json).collect()
    }

    /// 요청 본문을 읽고 검증한다.
    pub fn from_body(b: &Value) -> ApiResult<SendReq> {
        let text = b.get("text").and_then(|t| t.as_str()).unwrap_or("").trim().to_string();
        if text.is_empty() {
            return Err(ApiError::bad("MISSING_ARGUMENT", "text(말)가 필요하다"));
        }
        if text.chars().count() > MAX_TEXT_CHARS {
            return Err(ApiError::bad("INVALID_ARGUMENT", format!("text는 {MAX_TEXT_CHARS}자까지")));
        }
        let selections = match b.get("selections") {
            None | Some(Value::Null) => vec![],
            Some(Value::Array(a)) => a.clone(),
            Some(_) => return Err(ApiError::bad("INVALID_ARGUMENT", "selections는 배열이어야 한다")),
        };
        if selections.len() > 10 || selections.iter().any(|s| Selection::from_json(s).is_none()) {
            return Err(ApiError::bad("INVALID_ARGUMENT", "고른 곳(selections)은 번호 1~10·종류(element|region|range)를 갖춘 10개 이하여야 한다"));
        }
        let at = match b.get("at") {
            None | Some(Value::Null) => None,
            Some(v) => Some(v.as_f64().filter(|x| *x >= 0.0).ok_or_else(|| ApiError::bad("INVALID_ARGUMENT", "at은 0 이상의 숫자"))?),
        };
        Ok(SendReq { text, selections, at })
    }
}

fn valid_thread(t: &str) -> ApiResult<()> {
    if t.is_empty() || t.len() > 100 || !t.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(ApiError::bad("INVALID_THREAD", "대화 줄기 id는 영문·숫자·-·_ 100자까지"));
    }
    Ok(())
}

/// 문서 줄기(`d-<문서 id>`)가 묶인 문서 — 파일이 없어도 읽을 수 있고, AI가 다른 문서를 만들어도 바뀌지 않는다.
fn bound_doc(thread: &str) -> Option<&str> {
    thread.strip_prefix("d-")
}

impl Editor {
    pub fn new(data: &Path) -> Editor {
        let dir = data.join("editor");
        let _ = std::fs::create_dir_all(dir.join("threads"));
        Editor { dir, cfg: ModelCfg::from_env(), running: Mutex::new(HashSet::new()), io: Mutex::new(()) }
    }

    pub fn cfg(&self) -> &ModelCfg {
        &self.cfg
    }

    fn thread_file(&self, thread: &str) -> ApiResult<PathBuf> {
        valid_thread(thread)?;
        Ok(self.dir.join("threads").join(format!("{thread}.jsonl")))
    }

    fn read(&self, thread: &str) -> ApiResult<Vec<Value>> {
        let _g = self.io.lock().unwrap();
        let text = std::fs::read_to_string(self.thread_file(thread)?).unwrap_or_default();
        Ok(text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect())
    }

    /// 말 하나를 덧붙인다 — 번호는 줄기 안에서 1부터 이어진다.
    fn save(&self, thread: &str, document_id: Option<&str>, role: &str, kind: &str, content: &str, payload: Value) -> ApiResult<Value> {
        use std::io::Write;
        let path = self.thread_file(thread)?;
        let _g = self.io.lock().unwrap();
        let n = std::fs::read_to_string(&path).map(|t| t.lines().filter(|l| !l.trim().is_empty()).count()).unwrap_or(0) as u64 + 1;
        let row = json!({"id": n, "thread": thread, "documentId": document_id, "role": role, "kind": kind, "content": content, "payload": payload, "createdAt": now_iso()});
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path).map_err(ApiError::internal)?;
        writeln!(f, "{row}").map_err(ApiError::internal)?;
        Ok(row)
    }

    fn is_running(&self, thread: &str) -> bool {
        self.running.lock().unwrap().contains(thread)
    }

    /// 대화 줄기 목록 — 말이 있는 줄기에, 어느 줄기의 지금 문서도 아닌 문서를 더해 최근 순으로.
    pub fn threads(&self, store: &Store) -> ApiResult<Value> {
        let docs = store.list()?.as_array().cloned().unwrap_or_default();
        let mut rows: Vec<Value> = vec![];
        let mut shown: HashSet<String> = HashSet::new();
        for e in std::fs::read_dir(self.dir.join("threads")).map_err(ApiError::internal)?.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("jsonl") {
                continue;
            }
            let Some(thread) = p.file_stem().and_then(|s| s.to_str()).map(String::from) else { continue };
            let msgs = self.read(&thread)?;
            if msgs.is_empty() {
                continue;
            }
            let (document_id, title) = match bound_doc(&thread) {
                Some(id) => {
                    let Some(doc) = docs.iter().find(|d| d["id"] == id) else { continue };
                    (Some(id.to_string()), doc["name"].as_str().unwrap_or(id).to_string())
                }
                None => (
                    msgs.iter().rev().find_map(|m| m["documentId"].as_str().map(String::from)),
                    msgs.iter().find(|m| m["role"] == "user" && m["kind"] == "text").and_then(|m| m["content"].as_str()).unwrap_or("").chars().take(60).collect(),
                ),
            };
            let updated = msgs.last().and_then(|m| m["createdAt"].as_str()).unwrap_or("").to_string();
            shown.extend(document_id.clone());
            rows.push(json!({"thread": thread, "documentId": document_id, "title": title, "messages": msgs.len(), "updatedAt": updated}));
        }
        for d in &docs {
            let Some(id) = d["id"].as_str().filter(|id| !shown.contains(*id)) else { continue };
            rows.push(json!({"thread": format!("d-{id}"), "documentId": id, "title": d["name"], "messages": 0, "updatedAt": d["updatedAt"]}));
        }
        rows.sort_by(|a, b| b["updatedAt"].as_str().cmp(&a["updatedAt"].as_str()));
        Ok(Value::Array(rows))
    }

    /// 대화 줄기의 말 — `after`보다 나중 것만. `version`은 저장소의 최신 판이고, 문서를 못 읽을 때만 마지막 결과 말의 판이다.
    pub fn list(&self, store: &Store, thread: &str, after: u64) -> ApiResult<Value> {
        let rows = self.read(thread)?;
        let document_id = match bound_doc(thread) {
            Some(id) => {
                store.history(id)?;
                Some(id.to_string())
            }
            None => rows.iter().rev().find_map(|m| m["documentId"].as_str().map(String::from)),
        };
        let version = document_id
            .as_deref()
            .and_then(|d| store.history(d).ok())
            .and_then(|h| h["latest"].as_u64())
            .or_else(|| rows.iter().rev().find(|m| m["kind"] == "result").and_then(|m| m["payload"]["version"].as_u64()));
        let messages: Vec<Value> = rows.into_iter().filter(|m| m["id"].as_u64().unwrap_or(0) > after).collect();
        Ok(json!({"running": self.is_running(thread), "documentId": document_id, "version": version, "messages": messages}))
    }
}

/// 사람의 말을 받아 AI가 일하게 한다 — 받자마자 돌아오고 진행은 말 목록으로 본다.
pub fn send(ctx: &Arc<Ctx>, thread: &str, req: SendReq) -> ApiResult<Value> {
    let ed = &ctx.editor;
    valid_thread(thread)?;
    // 없는 문서의 문서 줄기는 여기서 404다.
    let start_doc = ed.list(&ctx.store, thread, 0)?["documentId"].as_str().map(String::from);
    ed.cfg.ready()?;
    if !ed.running.lock().unwrap().insert(thread.to_string()) {
        return Err(ApiError::conflict("EDITOR_BUSY", "이 영상은 AI가 아직 일하는 중이다"));
    }
    let saved = match ed.save(thread, start_doc.as_deref(), "user", "text", &req.text, json!({"selections": req.selections, "at": req.at})) {
        Ok(s) => s,
        Err(e) => {
            ed.running.lock().unwrap().remove(thread);
            return Err(e);
        }
    };
    let (ctx, thread) = (ctx.clone(), thread.to_string());
    std::thread::spawn(move || {
        if let Err(e) = run(&ctx, &thread, start_doc.as_deref(), &req) {
            eprintln!("영상 편집 AI 실패({thread}): {e:#}");
            let _ = ctx.editor.save(&thread, start_doc.as_deref(), "assistant", "error", &format!("AI가 끝내지 못했다 — {e:#}"), Value::Null);
        }
        ctx.editor.running.lock().unwrap().remove(&thread);
    });
    Ok(json!({"accepted": true, "messageId": saved["id"]}))
}

const CIRCLED: [&str; 10] = ["①", "②", "③", "④", "⑤", "⑥", "⑦", "⑧", "⑨", "⑩"];

/// 모델이 읽는 사람 말 — 고른 곳마다 번호·요소 id·종류·시각·위치·지금 값을 채운다.
pub fn compose_user_text(req: &SendReq, document_id: Option<&str>, version: Option<u64>, frame_lines: &[String]) -> String {
    let mut lines = vec![req.text.trim().to_string()];
    if let Some(d) = document_id {
        lines.push(format!("\n[영상 문서] id={d}{}", version.map(|v| format!(" · 최신 {v}판")).unwrap_or_default()));
    }
    if let Some(at) = req.at {
        lines.push(format!("[지금 시각] {at:.2}초"));
    }
    let sels = req.parsed();
    if !sels.is_empty() {
        lines.push("[고른 곳]".into());
        for s in &sels {
            let kind = match s.kind.as_str() {
                "element" => "요소",
                "region" => "화면 영역",
                _ => "구간",
            };
            let mut parts = vec![format!("{} {kind}", CIRCLED.get(s.n as usize - 1).copied().unwrap_or("?"))];
            if let Some(r) = &s.target {
                parts.push(format!("id={r}"));
            }
            if let Some(k) = &s.element_kind {
                parts.push(format!("종류={k}"));
            }
            if s.start.is_some() || s.end.is_some() {
                parts.push(format!("시각={:.2}~{:.2}초", s.start.or(s.at).unwrap_or(0.0), s.end.or(s.start).or(s.at).unwrap_or(0.0)));
            } else if let Some(a) = s.at {
                parts.push(format!("시각={a:.2}초"));
            }
            if let Some((x, y, w, h)) = s.bbox {
                parts.push(format!("위치=x{} y{} 크기={}x{}", x.round(), y.round(), w.round(), h.round()));
            }
            if let Some(v) = &s.value {
                parts.push(format!("지금 값={v}"));
            }
            lines.push(format!("- {}", parts.join(" · ")));
        }
    }
    lines.extend(frame_lines.iter().cloned());
    lines.join("\n")
}

/// 엔진 도구 한 번의 결과.
struct ToolResult {
    text: String,
    is_error: bool,
    images: Vec<String>,
}

fn rpc(ctx: &Ctx, method: &str, params: Value) -> Value {
    crate::mcp::handle(ctx, &json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})).map(|r| r["result"].clone()).unwrap_or(Value::Null)
}

fn call_tool(ctx: &Ctx, name: &str, args: &Value) -> ToolResult {
    let r = rpc(ctx, "tools/call", json!({"name": name, "arguments": args}));
    let parts = r["content"].as_array().cloned().unwrap_or_default();
    let text = parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join("\n");
    let images = parts.iter().filter(|p| p["type"] == "image").filter_map(|p| p["data"].as_str().map(String::from)).collect();
    ToolResult { text, is_error: r["isError"] == true, images }
}

/// 도구 결과에서 영상 문서 id·판 번호를 읽는다(만들기·새 판·되돌리기만).
pub fn read_ids(tool: &str, text: &str) -> (Option<String>, Option<u64>) {
    if !matches!(tool, "create_document" | "add_version" | "revert_version") {
        return (None, None);
    }
    let Ok(b) = serde_json::from_str::<Value>(text) else { return (None, None) };
    if b.get("error").is_some_and(|e| !e.is_null()) {
        return (None, None);
    }
    let id = b["documentId"].as_str().or_else(|| b["id"].as_str()).map(String::from);
    let ver = b["version"].as_u64().or_else(|| b["latest"].as_u64()).filter(|v| *v > 0);
    (id, ver)
}

/// 모델의 마지막 답(JSON)을 읽는다 — 앞에 말을 붙였으면 끝의 답 객체만 읽고, 없으면 글 전체를 요약으로 쓴다. 돌려주는 값: (요약, 설정 한 줄, 번호별 결과, 전후 비교 시각).
pub fn parse_final(text: &str) -> (String, Option<String>, Vec<Value>, Vec<f64>) {
    let t = text.trim();
    let t = t.strip_prefix("```json").or_else(|| t.strip_prefix("```JSON")).or_else(|| t.strip_prefix("```")).unwrap_or(t).trim();
    let t = t.strip_suffix("```").unwrap_or(t).trim();
    let whole = serde_json::from_str::<Value>(t).ok().filter(Value::is_object);
    match whole.or_else(|| trailing_answer(t)) {
        Some(b) => {
            let items = b["items"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|i| {
                            let n = i["n"].as_u64()?;
                            let status = i["status"].as_str().filter(|s| matches!(*s, "done" | "failed" | "ask")).unwrap_or("failed");
                            let detail = match &i["detail"] {
                                Value::String(s) => s.clone(),
                                Value::Null => String::new(),
                                v => v.to_string(),
                            };
                            Some(json!({"n": n, "status": status, "detail": detail}))
                        })
                        .collect()
                })
                .unwrap_or_default();
            let at = b["compareAt"].as_array().map(|a| a.iter().filter_map(|v| v.as_f64()).filter(|v| v.is_finite() && *v >= 0.0).collect()).unwrap_or_default();
            let summary = b["summary"].as_str().filter(|s| !s.is_empty()).unwrap_or("끝났다.").to_string();
            (summary, b["settings"].as_str().filter(|s| !s.is_empty()).map(String::from), items, at)
        }
        None => (if text.trim().is_empty() { "끝났다.".into() } else { text.trim().to_string() }, None, vec![], vec![]),
    }
}

/// 글 끝에 붙은 답 객체 — `summary`가 글인 객체만 답으로 본다(다른 JSON·중괄호 때문에 사람에게 보일 글을 잃지 않는다).
fn trailing_answer(t: &str) -> Option<Value> {
    if !t.ends_with('}') {
        return None;
    }
    // 왼쪽부터 처음 읽히는 것이 가장 바깥 객체다.
    let b = t.match_indices('{').find_map(|(i, _)| serde_json::from_str::<Value>(&t[i..]).ok())?;
    b["summary"].is_string().then_some(b)
}

fn image_png(ctx: &Ctx, path: &str) -> Option<Vec<u8>> {
    let _ = ctx;
    std::fs::read(path).ok()
}

/// 이번 말에 싣는 프레임 그림을 그린다 — 영상이 아직 없거나 못 그리면 빈 목록(글로만 일한다).
fn frame_images(ctx: &Ctx, req: &SendReq, document_id: Option<&str>, font: Option<&ab_glyph::FontArc>) -> (Vec<Value>, Vec<String>) {
    let Some(doc) = document_id else { return (vec![], vec![]) };
    let sels = req.parsed();
    let duration = if sels.is_empty() { ops::timeline_of(ctx, &json!({"documentId": doc})).ok().and_then(|v| v["seconds"].as_f64()) } else { None };
    let mut images = vec![];
    for planned in frames::plan_frames(&sels, req.at, duration) {
        let Ok((v, path)) = ops::frame(ctx, &json!({"documentId": doc, "at": planned.at})) else { continue };
        let Some(png) = image_png(ctx, &path) else { continue };
        if let Ok((small, label)) = frames::frame_image(&png, &planned, &sels, &v["elements"], font) {
            images.push(frames::image_json(&small, &label));
        }
    }
    // 그림이 하나도 안 그려졌으면 줄도 싣지 않는다 — 없는 그림을 말하지 않는다.
    if images.is_empty() {
        (vec![], vec![])
    } else {
        (images, frames::frame_note_lines(&sels, req.at, duration))
    }
}

fn default_font(ctx: &Ctx) -> Option<ab_glyph::FontArc> {
    let bytes = crate::media::read_font(&crate::media::locate(&ctx.base, "assets/fonts/NotoSansKR-ksx1001.woff2")).ok()?;
    ab_glyph::FontVec::try_from_vec(bytes).ok().map(ab_glyph::FontArc::new)
}

fn run(ctx: &Arc<Ctx>, thread: &str, start_doc: Option<&str>, req: &SendReq) -> anyhow::Result<()> {
    let ed = &ctx.editor;
    let mut document_id: Option<String> = start_doc.map(String::from);
    let mut version = ed.list(&ctx.store, thread, 0)?["version"].as_u64();
    let previous_version = version;
    let tools: Vec<Value> = rpc(ctx, "tools/list", Value::Null)["tools"]
        .as_array()
        .map(|a| a.iter().map(|t| json!({"name": t["name"], "description": t["description"], "inputSchema": t["inputSchema"]})).collect())
        .unwrap_or_default();

    let rows = ed.read(thread)?;
    let start = rows.len().saturating_sub(HISTORY_LIMIT);
    let mut history: Vec<&Value> = rows[start..].iter().filter(|r| r["kind"] == "text" || r["kind"] == "result").collect();
    history.pop(); // 방금 저장한 사람 말은 번호·위치를 채워 새로 쓴다.
    let mut transcript: Vec<Value> = history.iter().map(|r| json!({"role": r["role"], "content": r["content"]})).collect();

    let font = default_font(ctx);
    let (images, lines) = frame_images(ctx, req, document_id.as_deref(), font.as_ref());
    let mut user = json!({"role": "user", "content": compose_user_text(req, document_id.as_deref(), version, &lines)});
    if !images.is_empty() {
        user["images"] = Value::Array(images);
    }
    transcript.push(user);

    let work_dir = ed.dir.join("tmp");
    let mut sheets_sent = 0;
    let mut tool_names: Vec<String> = vec![];
    for _ in 0..MAX_EDITOR_TURNS {
        let step = model::turn(&ed.cfg, &work_dir, SYSTEM_PROMPT, &transcript, &tools)?;
        if step["imagesIgnored"] == true && !tool_names.contains(&"\u{0}ignored".to_string()) {
            tool_names.push("\u{0}ignored".into());
            ed.save(thread, document_id.as_deref(), "assistant", "status", "지금 AI는 그림을 못 받아 글(위치·값)만 보고 한다", json!({"imagesIgnored": true}))?;
        }
        let calls = step["toolCalls"].as_array().cloned().unwrap_or_default();
        if calls.is_empty() {
            let (summary, settings, items, compare_at) = parse_final(step["text"].as_str().unwrap_or(""));
            let mut compare = vec![];
            if let (Some(doc), Some(ver)) = (document_id.as_deref(), version) {
                if ver > 1 {
                    for at in compare_at.iter().take(MAX_COMPARE_AT) {
                        if let Ok((v, _)) = ops::compare(ctx, &json!({"documentId": doc, "at": at, "before": previous_version.unwrap_or(ver - 1), "after": ver})) {
                            compare.push(json!({"at": v["at"], "before": {"url": v["before"]["url"], "version": v["before"]["version"]}, "after": {"url": v["after"]["url"], "version": v["after"]["version"]}}));
                        }
                    }
                }
            }
            let mut payload = json!({"documentId": document_id, "version": version, "previousVersion": previous_version, "items": items, "compare": compare});
            if let Some(s) = settings {
                payload["settings"] = json!(s);
            }
            ed.save(thread, document_id.as_deref(), "assistant", "result", &summary, payload)?;
            return Ok(());
        }
        transcript.push(json!({"role": "assistant", "content": step["text"].as_str().unwrap_or(""), "toolCalls": calls}));
        let mut sheet_images = vec![];
        for call in &calls {
            let name = call["name"].as_str().unwrap_or("");
            let result = call_tool(ctx, name, &call["arguments"]);
            let (mut id, mut ver) = read_ids(name, &result.text);
            // 문서 줄기는 다른 문서의 결과로 옮겨 가지 않는다.
            if bound_doc(thread).is_some_and(|b| id.as_deref() != Some(b)) {
                (id, ver) = (None, None);
            }
            if id.is_some() {
                document_id = id;
            }
            if ver.is_some() {
                version = ver;
            }
            ed.save(thread, document_id.as_deref(), "assistant", "status", &format!("{} {}", status_label(name), if result.is_error { "✗" } else { "✓" }), json!({"tool": name, "ok": !result.is_error}))?;
            let clipped: String = result.text.chars().take(MAX_TOOL_RESULT_CHARS).collect();
            transcript.push(json!({"role": "tool", "toolCallId": call["id"], "name": name, "content": clipped}));
            tool_names.push(name.to_string());
            if !result.is_error && SHEET_TOOLS.contains(&name) && sheets_sent < MAX_SHEETS_PER_RUN {
                if let Some(b64) = result.images.first() {
                    if let Some(png) = crate::mcp::base64_decode(b64) {
                        let small = frames::shrink_png(&png).unwrap_or(png);
                        sheet_images.push(frames::image_json(&small, &format!("{} 접촉 시트", status_label(name))));
                        sheets_sent += 1;
                    }
                }
            }
        }
        // 도구 결과 뒤에 그림 말 하나로 싣는다(도구 결과 줄 사이에 끼우지 않는다).
        if !sheet_images.is_empty() {
            transcript.push(json!({"role": "user", "content": "[첨부 그림] 방금 부른 구간 고르기 도구의 접촉 시트다. 위에서부터 후보 줄(왼쪽 위 흰 네모 수 = 순위), 빨간 테두리 줄은 건너뛸 구간이다. 그림에서 게임 장면(플레이·전투·풍경)인 후보만 골라 fetch_clip에 쓴다.", "images": sheet_images}));
        }
    }
    save_cap_stop(ctx, thread, document_id.as_deref(), version, &tool_names)
}

/// 걸음 상한에 닿아 AI가 마무리 말을 못 했다 — 숨기지 않고 까닭을 답으로 남기고, 이미 쌓인 판이 있으면 그 판을 결과로 잡는다.
fn save_cap_stop(ctx: &Ctx, thread: &str, document_id: Option<&str>, version: Option<u64>, tool_names: &[String]) -> anyhow::Result<()> {
    let ed = &ctx.editor;
    let latest = version.or_else(|| document_id.and_then(|d| ctx.store.get(d, None).ok().map(|(_, v)| v as u64)));
    let mut seen: Vec<String> = vec![];
    for n in tool_names.iter().rev().filter(|n| !n.starts_with('\u{0}')).take(6) {
        if !seen.contains(n) {
            seen.push(n.clone());
        }
    }
    let tail = seen.iter().rev().map(|n| status_label(n)).collect::<Vec<_>>().join("·");
    let reason = format!("걸음 상한({MAX_EDITOR_TURNS}번)에 닿아 AI가 마무리 말을 못 했다{}.", if tail.is_empty() { String::new() } else { format!(" — 마지막에 한 일: {tail}") });
    match (document_id, latest) {
        (Some(d), Some(v)) => {
            ed.save(thread, Some(d), "assistant", "result", &format!("{reason} 지금까지 쌓인 {v}판은 그대로 있다. 이어서 시켜 달라."), json!({"documentId": d, "version": v, "previousVersion": null, "items": [], "compare": []}))?;
        }
        _ => {
            ed.save(thread, document_id, "assistant", "error", &format!("판을 못 냈다 — {reason} 말을 나눠 다시 시켜 달라"), Value::Null)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 마지막_답을_읽는다() {
        let (s, set, items, at) = parse_final("```json\n{\"summary\":\"고쳤다\",\"settings\":\"세로\",\"items\":[{\"n\":1,\"status\":\"done\",\"detail\":\"96→120\"},{\"n\":2,\"status\":\"??\"}],\"compareAt\":[1.5,-1]}\n```");
        assert_eq!(s, "고쳤다");
        assert_eq!(set.as_deref(), Some("세로"));
        assert_eq!(items[1]["status"], "failed");
        assert_eq!(at, vec![1.5]);
        let (s, _, items, _) = parse_final("그냥 글이다");
        assert_eq!(s, "그냥 글이다");
        assert!(items.is_empty());
    }

    #[test]
    fn 앞에_말이_붙은_답은_끝의_객체를_읽는다() {
        let (s, ..) = parse_final("17×23 = 391 {\"summary\":\"17 곱하기 23은 391입니다.\",\"items\":[],\"compareAt\":[]}");
        assert_eq!(s, "17 곱하기 23은 391입니다.");
        let json = "{\"summary\":\"고쳤다\",\"settings\":\"세로\",\"items\":[{\"n\":1,\"status\":\"done\"}],\"compareAt\":[1.5]}";
        for text in [format!("{{제목}}을 고쳤습니다.\n{json}"), format!("고쳤습니다.\n```json\n{json}\n```")] {
            let (s, set, items, at) = parse_final(&text);
            assert_eq!((s.as_str(), set.as_deref(), items.len(), at), ("고쳤다", Some("세로"), 1, vec![1.5]), "{text}");
        }
        for text in ["값은 {\"w\":3}", "값은 {\"a\":{\"summary\":\"x\"}}", "깨진 것 {\"summary\":\"x\",}", "{\"summary\":\"x\"} 뒤에 말"] {
            let (s, _, items, _) = parse_final(text);
            assert_eq!(s, text);
            assert!(items.is_empty());
        }
    }

    #[test]
    fn 도구_결과에서_문서와_판을_읽는다() {
        assert_eq!(read_ids("create_document", "{\"id\":\"d1\",\"latest\":1}"), (Some("d1".into()), Some(1)));
        assert_eq!(read_ids("get_document", "{\"id\":\"d1\"}"), (None, None));
        assert_eq!(read_ids("add_version", "{\"error\":{\"code\":\"X\"}}"), (None, None));
    }

    #[test]
    fn 요청_검증() {
        assert!(SendReq::from_body(&json!({})).is_err());
        assert!(SendReq::from_body(&json!({"text": "a", "selections": [{"n": 1, "kind": "bad"}]})).is_err());
        assert!(SendReq::from_body(&json!({"text": "a", "at": -1})).is_err());
        let r = SendReq::from_body(&json!({"text": " 키워줘 ", "at": 1.5, "selections": [{"n": 1, "kind": "element", "ref": "s1/t", "box": {"x": 1, "y": 2, "w": 3, "h": 4}}]})).unwrap();
        let t = compose_user_text(&r, Some("d1"), Some(2), &[]);
        assert!(t.contains("키워줘") && t.contains("[영상 문서] id=d1 · 최신 2판") && t.contains("① 요소 · id=s1/t · 위치=x1 y2 크기=3x4"));
    }

    #[test]
    fn 대화_줄기_id는_파일_이름으로_안전해야_한다() {
        assert!(valid_thread("v-123_a").is_ok());
        assert!(valid_thread("../x").is_err());
        assert!(valid_thread("").is_err());
    }
}
