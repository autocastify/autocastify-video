//! 표면이 같이 쓰는 동작 — HTTP·MCP(그리고 CLI 일부)가 이 함수들을 부른다. 입력은 JSON 객체, 출력은 JSON.
//! 영상 문서는 요청에 직접 싣거나(`document`) 등록한 문서의 판을 가리킨다(`documentId`·`version`).
use crate::core_client::{Client, Engine};
use crate::doc::VideoDoc;
use crate::jobs::{Jobs, Submit, Upload};
use crate::resolve::{self, BeatReport};
use crate::settings::{self, Quality};
use crate::store::Store;
use crate::util::{new_id, ApiError, ApiResult};
use crate::{beat, httpc, timeline};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct Ctx {
    /// 문서 안 상대 경로(서체·소재)를 푸는 기준 폴더.
    pub base: PathBuf,
    /// 문서·렌더·프레임을 두는 폴더.
    pub data: PathBuf,
    /// autocastify 연동 API 주소(예고편 찾기·구간 내려받기). 끝에 `/`는 없다.
    pub integration: String,
    /// autocastify 파일 저장소 주소.
    pub storage: String,
    pub store: Store,
    pub templates: crate::template::Templates,
    pub jobs: Arc<Jobs>,
    /// 그리는 일을 하는 곳 — 같은 프로세스이거나 코어.
    pub engine: Arc<Engine>,
    /// 편집기 채팅(대화 저장·모델 호출).
    pub editor: crate::editor::Editor,
}

impl Ctx {
    pub fn new(base: PathBuf, data: PathBuf, integration: String, storage: String, workers: usize, core: Option<Vec<String>>) -> Ctx {
        let _ = std::fs::create_dir_all(data.join("frames"));
        crate::media::set_cache_dir(data.join("cache"));
        let engine = Arc::new(match core {
            Some(command) => Engine::Core(Box::new(Client::new(command, data.join("core-work"), data.join("cache/hashes.json")))),
            None => Engine::Local,
        });
        let jobs = Jobs::start(&data, base.clone(), storage.clone(), workers, engine.clone());
        Ctx { store: Store::new(&data), templates: crate::template::Templates::new(&data), editor: crate::editor::Editor::new(&data), base, data, integration, storage, jobs, engine }
    }
}

fn s_arg<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(|v| v.as_str())
}

fn f_arg(a: &Value, k: &str) -> ApiResult<Option<f64>> {
    match a.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_f64().map(Some).ok_or_else(|| ApiError::bad("INVALID_ARGUMENT", format!("{k}는 숫자여야 한다"))),
    }
}

fn need<'a>(a: &'a Value, k: &str) -> ApiResult<&'a str> {
    s_arg(a, k).filter(|s| !s.is_empty()).ok_or_else(|| ApiError::bad("MISSING_ARGUMENT", format!("{k}가 필요하다")))
}

/// 문서 JSON(+판 번호).
pub struct DocInput {
    pub value: Value,
    pub id: Option<String>,
    pub version: Option<u32>,
}

/// 요청에서 문서를 꺼낸다 — `document`(직접)·`documentId`(+`version`) 중 하나. 직접 실은 문서는 `format` 이름으로 해상도·fps를 채울 수 있다.
pub fn doc_input(ctx: &Ctx, a: &Value) -> ApiResult<DocInput> {
    match (a.get("document"), s_arg(a, "documentId")) {
        (Some(d), None) if d.is_object() => {
            let mut v = d.clone();
            if let Some(f) = s_arg(a, "format") {
                settings::apply_format(&mut v, f).map_err(|m| ApiError::bad("INVALID_FORMAT", m))?;
            }
            Ok(DocInput { value: v, id: None, version: None })
        }
        (None, Some(id)) => {
            let ver = a.get("version").and_then(|v| v.as_u64()).map(|v| v as u32);
            let (value, version) = ctx.store.get(id, ver)?;
            Ok(DocInput { value, id: Some(id.to_string()), version: Some(version) })
        }
        (Some(_), Some(_)) => Err(ApiError::bad("AMBIGUOUS_DOCUMENT", "document와 documentId는 함께 쓸 수 없다")),
        _ => Err(ApiError::bad("MISSING_DOCUMENT", "document(문서 JSON) 또는 documentId가 필요하다")),
    }
}

fn problems_json(p: &[crate::validate::Problem]) -> Vec<Value> {
    p.iter().map(|p| json!({"path": p.path, "message": p.message})).collect()
}

/// 구조를 읽고 박자를 풀어 검증한다. 문제가 있으면 `Ok(Err(문제 목록))`.
pub fn prepare(ctx: &Ctx, v: &Value) -> ApiResult<Result<(VideoDoc, BeatReport), Vec<Value>>> {
    let d: VideoDoc = match serde_json::from_value(v.clone()) {
        Ok(d) => d,
        Err(e) => return Ok(Err(vec![json!({"path": "(문서 구조)", "message": e.to_string()})])),
    };
    Ok(resolve::prepare(d, &ctx.base, &|p, s, t, m, c| ctx.engine.beats(p, s, t, m, c)).map_err(|p| problems_json(&p)))
}

/// 검증을 통과해야 하는 동작용 — 문제가 있으면 400.
fn prepared(ctx: &Ctx, v: &Value) -> ApiResult<(VideoDoc, BeatReport)> {
    prepare(ctx, v)?.map_err(|d| ApiError::bad("VALIDATION_FAILED", format!("영상 문서에 문제가 {}건 있다", d.len())).with_details(d))
}

/// 문서 검증(렌더 없음). 문서에 문제가 있어도 요청은 정상이라 `ok:false`와 문제 목록을 돌려준다.
pub fn validate(ctx: &Ctx, a: &Value) -> ApiResult<Value> {
    let inp = doc_input(ctx, a)?;
    Ok(match prepare(ctx, &inp.value)? {
        Ok((d, rep)) => json!({"ok": true, "frames": d.total_frames(), "seconds": d.total_frames() as f64 / d.fps as f64, "audioTracks": d.audio.len(), "beats": rep, "settings": settings::summary(&d)}),
        Err(p) => json!({"ok": false, "problems": p}),
    })
}

fn save_frame(ctx: &Ctx, d: &VideoDoc, at: f64) -> ApiResult<(Value, String)> {
    let n = (at * d.fps as f64).round() as u32;
    if n >= d.total_frames() {
        return Err(ApiError::bad("FRAME_OUT_OF_RANGE", format!("{at}초는 영상 밖이다(길이 {:.3}초)", d.total_frames() as f64 / d.fps as f64)));
    }
    let name = format!("{}.png", new_id());
    let path = ctx.data.join("frames").join(&name);
    ctx.engine.frame(d, &ctx.base, n, &path)?;
    Ok((json!({"frame": n, "at": n as f64 / d.fps as f64, "png": path.to_string_lossy(), "url": format!("/video/apis/files/frames/{name}")}), path.to_string_lossy().to_string()))
}

/// 프레임 한 장(PNG)과 그 시각에 보이는 요소별 화면 위치·크기.
pub fn frame(ctx: &Ctx, a: &Value) -> ApiResult<(Value, String)> {
    let inp = doc_input(ctx, a)?;
    let at = f_arg(a, "at")?.ok_or_else(|| ApiError::bad("MISSING_ARGUMENT", "at(초)가 필요하다"))?;
    if at < 0.0 {
        return Err(ApiError::bad("INVALID_ARGUMENT", "at은 0 이상"));
    }
    let (d, _) = prepared(ctx, &inp.value)?;
    let (mut out, path) = save_frame(ctx, &d, at)?;
    out["ok"] = json!(true);
    out["width"] = json!(d.width);
    out["height"] = json!(d.height);
    let els = timeline::elements_at(&d, &ctx.base, at);
    out["elements"] = els["elements"].clone();
    out["scene"] = els["scene"].clone();
    out["documentId"] = json!(inp.id);
    out["version"] = json!(inp.version);
    Ok((out, path))
}

pub fn timeline_of(ctx: &Ctx, a: &Value) -> ApiResult<Value> {
    let inp = doc_input(ctx, a)?;
    let (d, rep) = prepared(ctx, &inp.value)?;
    let mut v = timeline::timeline(&d, &rep);
    v["documentId"] = json!(inp.id);
    v["version"] = json!(inp.version);
    Ok(v)
}

/// 지금 판의 설정 전부 — 규격·길이·소리·알림 정보·화질 선택지.
pub fn settings_of(ctx: &Ctx, a: &Value) -> ApiResult<Value> {
    let inp = doc_input(ctx, a)?;
    let (d, _) = prepared(ctx, &inp.value)?;
    let mut v = settings::summary(&d);
    v["documentId"] = json!(inp.id);
    v["version"] = json!(inp.version);
    v["catalog"] = settings::catalog();
    Ok(v)
}

/// 두 판의 같은 시각 프레임을 전·후로 뽑는다. `before`·`after`는 판 번호(기본: 최신 바로 앞 판과 최신 판).
pub fn compare(ctx: &Ctx, a: &Value) -> ApiResult<(Value, Vec<String>)> {
    let id = need(a, "documentId")?;
    let at = f_arg(a, "at")?.ok_or_else(|| ApiError::bad("MISSING_ARGUMENT", "at(초)가 필요하다"))?;
    let hist = ctx.store.history(id)?;
    let latest = hist["latest"].as_u64().unwrap_or(1) as u32;
    let after = a.get("after").and_then(|v| v.as_u64()).map_or(latest, |v| v as u32);
    let before = a.get("before").and_then(|v| v.as_u64()).map_or(after.saturating_sub(1).max(1), |v| v as u32);
    let mut out = json!({"ok": true, "documentId": id, "at": at});
    let mut paths = vec![];
    for (key, ver) in [("before", before), ("after", after)] {
        let (v, ver) = ctx.store.get(id, Some(ver))?;
        let (d, _) = prepared(ctx, &v)?;
        let (mut f, p) = save_frame(ctx, &d, at)?;
        f["version"] = json!(ver);
        out[key] = f;
        paths.push(p);
    }
    Ok((out, paths))
}

/// 결과 MP4 검사 — 코덱·해상도·fps·프레임 수·길이, 요청한 값과 맞는지, 검은·멈춘 구간.
pub fn inspect_render(ctx: &Ctx, id: &str) -> ApiResult<Value> {
    let path = ctx.jobs.video_path(id)?;
    let job = ctx.jobs.get(id)?;
    if !path.exists() {
        return Err(ApiError::not_found("FILE_NOT_FOUND", format!("파일이 없다: {}", path.display())));
    }
    let found = ctx.engine.inspect(&path)?;
    let mut v = found["info"].clone();
    let expect = job["frames"].as_u64();
    let got = v["streams"][0]["nb_read_frames"].as_str().and_then(|s| s.parse::<u64>().ok());
    v["expected"] = json!({"frames": expect, "fps": job["fps"]});
    v["frameCountMatches"] = json!(expect.is_some() && expect == got);
    // 검은 프레임·멈춘 구간 — 장면 의도(소재 클립 없는 장면의 정지·검정, 검정을 거치는 dip)에 들면 intended, 아니면 의심
    let fps = job["fps"].as_f64().unwrap_or(30.0);
    let scenes = job["timeline"]["scenes"].as_array().cloned().unwrap_or_default();
    let spans = |key: &str| -> ApiResult<Vec<(f64, f64)>> { serde_json::from_value(found[key].clone()).map_err(ApiError::internal) };
    let (black, frozen) = (spans("black")?, spans("frozen")?);
    let scene_at = |t: f64| -> Option<(Value, f64)> {
        let mut found = None;
        for s in &scenes {
            let st = s["startFrame"].as_f64().unwrap_or(0.0) / fps;
            if st <= t + 1e-9 {
                found = Some((s.clone(), st));
            }
        }
        found
    };
    let classify = |kind: &str, (a, b): (f64, f64)| -> Value {
        let mid = (a + b) / 2.0;
        let (scene, intended, reason) = match scene_at(mid) {
            None => (Value::Null, false, "장면 정보 없음".to_string()),
            Some((s, st)) => {
                let intent = &s["intent"];
                let id = s["label"].clone();
                let dip = intent["dipSeconds"].as_f64();
                let in_dip = kind == "black" && dip.is_some_and(|d| a >= st - 0.1 && b <= st + d + 0.1);
                if in_dip {
                    (id, true, "검정을 거치는 dip 전환 구간".into())
                } else if kind == "black" && intent["blackOk"] == true {
                    (id, true, "소재 클립 없는 검은 배경 장면".into())
                } else if kind == "frozen" && intent["freezes"].as_array().is_some_and(|fz| fz.iter().any(|f| mid >= st + f[0].as_f64().unwrap_or(0.0) - 0.1 && mid <= st + f[1].as_f64().unwrap_or(0.0) + 0.1)) {
                    (id, true, "문서가 적은 정지 프레임(clip.speeds의 speed 0) 구간".into())
                } else if kind == "frozen" && intent["still"] == true {
                    (id, true, "소재 클립 없는 정지 장면".into())
                } else {
                    (id, false, "소재가 있는 장면에서 생겼다 — 소재가 검거나 멈춘 것일 수 있다".into())
                }
            }
        };
        json!({"start": (a * 1000.0).round() / 1000.0, "end": (b * 1000.0).round() / 1000.0, "seconds": ((b - a) * 1000.0).round() / 1000.0, "scene": scene, "intended": intended, "reason": reason})
    };
    let black_v: Vec<Value> = black.into_iter().map(|x| classify("black", x)).collect();
    let frozen_v: Vec<Value> = frozen.into_iter().map(|x| classify("frozen", x)).collect();
    let suspicious = black_v.iter().chain(frozen_v.iter()).filter(|x| x["intended"] == false).count();
    v["anomalies"] = json!({"black": black_v, "frozen": frozen_v, "suspicious": suspicious,
        "criteria": "검은 구간 ≥0.3초(화소 98%가 밝기 10% 이하), 멈춘 구간 ≥0.7초(프레임 변화 -60dB 이하). intended=소재 클립 없는 장면의 정지·검정, 검정 dip 전환, 문서가 적은 정지 프레임(speed 0)"});
    Ok(v)
}

/// 소재의 소리에서 박자 시각을 뽑는다.
pub fn beats(ctx: &Ctx, a: &Value) -> ApiResult<Value> {
    let src = need(a, "source")?;
    let start = f_arg(a, "start")?.unwrap_or(0.0);
    let dur = f_arg(a, "duration")?.unwrap_or(60.0);
    let minc = f_arg(a, "minConfidence")?.unwrap_or(beat::DEFAULT_MIN_CONFIDENCE);
    let mode = match s_arg(a, "mode") {
        Some(m) => beat::Mode::parse(m).ok_or_else(|| ApiError::bad("INVALID_ARGUMENT", "mode는 auto|grid|onset"))?,
        None => beat::Mode::Auto,
    };
    let b = ctx.engine.beats(src, start, dur, mode, minc).map_err(|e| ApiError::bad("BEATS_FAILED", format!("{e:#}")))?;
    Ok(json!({"kind": b.as_ref().map(|b| b.kind), "bpm": b.as_ref().and_then(|b| b.bpm), "confidence": b.as_ref().map(|b| b.confidence),
        "minConfidence": minc, "beats": b.map(|b| b.times)}))
}

/// 렌더 제출 — 문서를 검증하고 큐에 올린다. 문제가 있으면 큐에 넣지 않고 400.
/// 렌더를 보낼 코어의 이름(`target`) — 뜻은 코어를 잇는 쪽이 안다.
fn target_of(ctx: &Ctx, a: &Value) -> ApiResult<Option<String>> {
    let t = match a.get("target") {
        None | Some(Value::Null) => return Ok(None),
        Some(v) => v.as_str().unwrap_or_default(),
    };
    if t.is_empty() || t.len() > 64 || !t.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) {
        return Err(ApiError::bad("INVALID_ARGUMENT", "target은 영문·숫자·._- 64자까지"));
    }
    if ctx.engine.is_local() {
        return Err(ApiError::bad("CORE_TARGET_UNAVAILABLE", "코어를 따로 두지 않아 target을 쓸 수 없다(VIDEO_CORE_COMMAND)"));
    }
    Ok(Some(t.into()))
}

pub fn submit_render(ctx: &Ctx, a: &Value) -> ApiResult<Value> {
    let target = target_of(ctx, a)?;
    let inp = doc_input(ctx, a)?;
    let quality = Quality::from_json(a.get("quality")).map_err(|m| ApiError::bad("INVALID_QUALITY", m))?;
    let (doc, beats) = prepared(ctx, &inp.value)?;
    let upload = match a.get("upload") {
        None | Some(Value::Null) => None,
        Some(u) => {
            let bucket = need(u, "bucket")?.to_string();
            let object_key = need(u, "objectKey")?.to_string();
            check_names(&bucket, &object_key)?;
            check_bucket(&ctx.storage, &bucket)?;
            Some(Upload { bucket, object_key })
        }
    };
    Ok(ctx.jobs.submit(Submit {
        doc,
        beats,
        document_id: inp.id,
        version: inp.version,
        quality,
        upload,
        target,
        source_run_id: s_arg(a, "sourceRunId").map(String::from),
        source_step: s_arg(a, "sourceStep").map(String::from),
    }))
}

/// 저장소에 버킷이 있는지 — 없으면 저장소가 준 오류를 그대로 돌려준다(엔진은 버킷을 만들지 않는다).
/// 버킷·objectKey를 URL·multipart에 넣기 전에 허용 글자만 남긴다(경로 조작·헤더 주입 방지).
fn check_names(bucket: &str, object_key: &str) -> ApiResult<()> {
    let ok_bucket = (2..=63).contains(&bucket.len()) && bucket.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit()) && bucket.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    let ok_key = !object_key.is_empty() && object_key.chars().all(|c| c.is_ascii_alphanumeric() || "._/-".contains(c)) && !object_key.split('/').any(|p| p == "..");
    if !ok_bucket || !ok_key {
        return Err(ApiError::bad("INVALID_UPLOAD_TARGET", "bucket은 소문자·숫자·-(2~63자), objectKey는 영문·숫자·._/-만 쓸 수 있고 ..은 안 된다"));
    }
    Ok(())
}

fn check_bucket(storage: &str, bucket: &str) -> ApiResult<()> {
    let url = format!("{storage}/file-storage/apis/buckets/{bucket}");
    let r = httpc::get_json(&url, 10).map_err(|e| ApiError::new(502, "STORAGE_UNREACHABLE", format!("파일 저장소에 닿지 못했다: {e:#}")))?;
    if r.status == 200 {
        return Ok(());
    }
    Err(ApiError::new(if r.status == 404 { 404 } else { 502 }, "UPLOAD_BUCKET_UNAVAILABLE", format!("파일 저장소 응답 {}: {}", r.status, String::from_utf8_lossy(&r.body))))
}

/// MP4를 파일 저장소에 올리고 `{bucket, objectKey, id, contentUrl, url}`을 돌려준다.
pub fn upload_file(storage: &str, bucket: &str, object_key: &str, path: &Path) -> Result<Value, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let url = format!("{storage}/file-storage/apis/buckets/{bucket}/files");
    let name = object_key.rsplit('/').next().unwrap_or("video.mp4");
    let r = httpc::post_multipart(&url, &[("objectKey", object_key)], name, "video/mp4", &bytes, 600).map_err(|e| format!("{e:#}"))?;
    if r.status != 201 && r.status != 200 {
        return Err(format!("응답 {}: {}", r.status, String::from_utf8_lossy(&r.body)));
    }
    let v = r.json();
    let content = v["contentUrl"].as_str().unwrap_or_default().to_string();
    Ok(json!({"bucket": bucket, "objectKey": object_key, "id": v["id"], "contentUrl": content, "url": format!("{}{}", storage, content)}))
}

// ---- 문서 등록·판 ----

fn name_of(a: &Value) -> ApiResult<String> {
    Ok(need(a, "name")?.to_string())
}

/// 새 문서를 등록한다(1판). 문서는 검증을 통과해야 한다. `format`을 주면 문서에 없는 width·height·fps를 그 규격으로 채운다.
pub fn document_create(ctx: &Ctx, a: &Value) -> ApiResult<Value> {
    let inp = doc_input(ctx, &json!({"document": a.get("document"), "format": a.get("format")}))?;
    prepared(ctx, &inp.value)?;
    let idx = ctx.store.create(&name_of(a)?, &inp.value, s_arg(a, "note"))?;
    Ok(idx)
}

/// 등록한 문서에 새 판을 쌓는다.
pub fn document_add_version(ctx: &Ctx, a: &Value) -> ApiResult<Value> {
    let id = need(a, "documentId")?;
    let mut v = a.get("document").cloned().ok_or_else(|| ApiError::bad("MISSING_DOCUMENT", "document가 필요하다"))?;
    if let Some(f) = s_arg(a, "format") {
        settings::apply_format(&mut v, f).map_err(|m| ApiError::bad("INVALID_FORMAT", m))?;
    }
    prepared(ctx, &v)?;
    ctx.store.add_version(id, &v, s_arg(a, "note"), None)
}

pub fn document_revert(ctx: &Ctx, a: &Value) -> ApiResult<Value> {
    let id = need(a, "documentId")?;
    ctx.store.revert(id, a.get("toVersion").and_then(|v| v.as_u64()).map(|v| v as u32))
}

pub fn document_get(ctx: &Ctx, a: &Value) -> ApiResult<Value> {
    let id = need(a, "documentId")?;
    let (doc, version) = ctx.store.get(id, a.get("version").and_then(|v| v.as_u64()).map(|v| v as u32))?;
    Ok(json!({"documentId": id, "version": version, "document": doc, "history": ctx.store.history(id)?["versions"]}))
}

pub fn document_list(ctx: &Ctx) -> ApiResult<Value> {
    ctx.store.list()
}

// ---- 템플릿: 시안대로 만든 문서에 자료 자리를 두고 자료를 넣어 영상을 찍어 낸다 ----

/// 템플릿을 저장한다. 자료 자리 `{{이름}}`을 둔 문서와 견본 자료(`sample {data, rows}`)를 받아, 견본으로 채운 문서가 검증을 통과해야 저장된다.
pub fn template_save(ctx: &Ctx, a: &Value) -> ApiResult<Value> {
    let name = need(a, "name")?;
    let doc = a.get("document").ok_or_else(|| ApiError::bad("MISSING_DOCUMENT", "document(자료 자리를 둔 영상 문서)가 필요하다"))?;
    let sample = a.get("sample").filter(|v| v.is_object()).ok_or_else(|| ApiError::bad("MISSING_SAMPLE", "sample {data, rows}(견본 자료)가 필요하다 — 견본으로 채운 문서가 검증을 통과해야 저장한다"))?;
    let draft = json!({"repeatScene": a.get("repeatScene"), "document": doc});
    let filled = crate::template::fill(&draft, sample.get("data"), sample.get("rows"))?;
    let inp = doc_input(ctx, &json!({"document": filled, "format": a.get("format")}))?;
    prepared(ctx, &inp.value)?;
    let mut t = ctx.templates.save(name, doc, s_arg(a, "repeatScene"), s_arg(a, "description"), Some(sample))?;
    t.as_object_mut().map(|o| o.remove("document"));
    Ok(t)
}

pub fn template_list(ctx: &Ctx) -> ApiResult<Value> {
    Ok(ctx.templates.list())
}

pub fn template_get(ctx: &Ctx, a: &Value) -> ApiResult<Value> {
    ctx.templates.get(need(a, "template")?)
}

/// 템플릿 + 자료로 영상 문서를 채워 검증한다(렌더 없음).
pub fn template_fill(ctx: &Ctx, a: &Value) -> ApiResult<Value> {
    let t = ctx.templates.get(need(a, "template")?)?;
    let filled = crate::template::fill(&t, a.get("data"), a.get("rows"))?;
    let check = validate(ctx, &json!({"document": filled, "format": a.get("format")}))?;
    Ok(json!({"template": t["name"], "document": filled, "validation": check}))
}

/// 렌더 작업을 공통 작업 조회 꼴로 낸다. 모르는 id의 오류는 render_status와 같다.
pub fn job_status(ctx: &Ctx, a: &Value) -> ApiResult<Value> {
    let job = ctx.jobs.get(a.get("job_id").and_then(|v| v.as_str()).unwrap_or(""))?;
    Ok(job_view(&job))
}

/// render_status의 작업 모양 → `{job_id, state, progress, error?, result?}`.
fn job_view(job: &Value) -> Value {
    let state = match job["status"].as_str() {
        Some("QUEUED") => "queued",
        Some("RENDERING") => "running",
        Some("COMPLETED") => "done",
        Some("CANCELLED") => "cancelled",
        _ => "failed",
    };
    let mut v = json!({"job_id": job["id"], "state": state, "progress": job["progress"]});
    if state == "failed" {
        let message = job["error"].as_str().unwrap_or("렌더가 실패했다");
        v["error"] = json!({"cause": "RENDER_FAILED", "message": message});
    }
    if !job["result"].is_null() {
        v["result"] = job["result"].clone();
    }
    v
}

/// 템플릿 + 자료로 문서를 채워 등록하고 렌더를 제출한다. 긴 일이라 `job_id`로 render_status를 부른다.
pub fn template_render(ctx: &Ctx, a: &Value) -> ApiResult<Value> {
    let t = ctx.templates.get(need(a, "template")?)?;
    target_of(ctx, a)?;
    let filled = crate::template::fill(&t, a.get("data"), a.get("rows"))?;
    let inp = doc_input(ctx, &json!({"document": filled, "format": a.get("format")}))?;
    prepared(ctx, &inp.value)?;
    let stamp = new_id();
    let idx = ctx.store.create(&format!("{}-{}", t["name"].as_str().unwrap_or("template"), &stamp[..stamp.len().min(8)]), &inp.value, Some("템플릿에서 채움"))?;
    let mut args = json!({"documentId": idx["id"]});
    for k in ["quality", "upload", "target", "sourceRunId", "sourceStep"] {
        if let Some(v) = a.get(k) {
            args[k] = v.clone();
        }
    }
    let mut job = submit_render(ctx, &args)?;
    job["job_id"] = job["id"].clone();
    job["documentId"] = idx["id"].clone();
    Ok(job)
}

// ---- autocastify 연동: 소재 찾기·받기 ----

/// `makerNames`를 주지 않을 때 쓰는 기본 제작·유통사 이름(연동 API가 영상 채널 이름과 정규화해 완전 일치로 비교한다 — 최대 10개).
/// 연동 API의 기본 규칙은 넷플릭스 코리아 채널 한정이라 게임 이름만으로는 NOT_FOUND가 된다. 빠진 회사는 호출이 `makerNames`로 직접 준다.
const DEFAULT_MAKERS: [&str; 10] = [
    "Nintendo", "Nintendo of America", "PlayStation", "Xbox", "Steam", "Bandai Namco Entertainment", "Square Enix", "Capcom", "SEGA", "Devolver Digital",
];

/// 작품 제목으로 공식 예고편(YouTube 영상 id)을 찾는다 — 연동 API `POST /integration/apis/trailers/lookup`.
/// 제목만 줘도 `DEFAULT_MAKERS`로 찾고, 못 찾으면 `makerNames`(제작·유통사 이름들)나 `channelIds`(공식 채널 UC…)를 준다.
pub fn find_trailer(ctx: &Ctx, a: &Value) -> ApiResult<Value> {
    let title = need(a, "title")?;
    let strs = |k: &str| -> Option<Vec<String>> {
        let v: Vec<String> = a.get(k)?.as_array()?.iter().filter_map(|x| x.as_str().map(String::from)).collect();
        (!v.is_empty()).then_some(v)
    };
    let makers = strs("makerNames");
    let channels = strs("channelIds");
    let key = match s_arg(a, "key") {
        Some(k) => k.to_string(),
        None => {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            // 연동 API는 같은 키의 못 찾음을 7일 캐시한다 — 찾는 범위가 다르면 키도 달라야 다시 찾는다.
            (title, &makers, &channels).hash(&mut h);
            format!("video-engine:{:016x}", h.finish())
        }
    };
    let mut item = json!({"key": key, "title": title});
    if let Some(s) = s_arg(a, "season") {
        item["season"] = json!(s);
    }
    let mut body = json!({"items": [item], "searchLimit": 5});
    if let Some(c) = channels {
        body["channelIds"] = json!(c);
    } else {
        body["makerNames"] = json!(makers.unwrap_or_else(|| DEFAULT_MAKERS.iter().map(|m| m.to_string()).collect()));
    }
    let url = format!("{}/integration/apis/trailers/lookup", ctx.integration);
    relay(httpc::post_json(&url, &body, 60), "연동 API(예고편 찾기)")
}

/// YouTube 영상의 한 구간을 받아 파일 저장소에 올리고 소재 주소(`videoUrl`)를 돌려준다 — `POST /integration/apis/youtube/clips`.
pub fn fetch_clip(ctx: &Ctx, a: &Value) -> ApiResult<Value> {
    let vid = need(a, "videoId")?;
    let start = f_arg(a, "start")?.unwrap_or(0.0);
    let dur = f_arg(a, "duration")?.ok_or_else(|| ApiError::bad("MISSING_ARGUMENT", "duration(초)이 필요하다"))?;
    let bucket = s_arg(a, "bucket").unwrap_or("switch-game-video");
    let mut body = json!({"videoId": vid, "startSeconds": start, "durationSeconds": dur, "bucketName": bucket, "maxHeight": a.get("maxHeight").and_then(|v| v.as_u64()).unwrap_or(1080)});
    body["objectKey"] = json!(s_arg(a, "objectKey").map_or_else(|| format!("video-engine-test/{vid}-{start}-{dur}.mp4"), String::from));
    let url = format!("{}/integration/apis/youtube/clips", ctx.integration);
    relay(httpc::post_json(&url, &body, 900), "연동 API(구간 내려받기)")
}

/// 예고편 한 편에서 쓸 만한 구간 후보와 건너뛸 구간(제작사 로고·검은 도입·끝 카드)을 잰 값으로 낸다 + 접촉 시트(그림 한 장).
/// `videoId`면 연동 API로 **낮은 화질(maxHeight 기본 360)** 사본을 한 번만 받아 캐시한다(objectKey 고정 — 같은 영상은 다시 받지 않는다).
/// 시험·오프라인은 `source`(파일 경로·주소)를 직접 준다. 후보는 길이 `length`(기본 5초)·개수 `max`(기본 5).
pub fn scout_trailer(ctx: &Ctx, a: &Value) -> ApiResult<(Value, Option<String>)> {
    let length = f_arg(a, "length")?.unwrap_or(5.0);
    if !(1.0..=20.0).contains(&length) {
        return Err(ApiError::bad("INVALID_ARGUMENT", "length는 1~20초"));
    }
    let max = a.get("max").and_then(|v| v.as_u64()).unwrap_or(5).clamp(1, 10) as usize;
    let (src, fetched) = match (s_arg(a, "source"), s_arg(a, "videoId")) {
        (Some(p), _) => (p.to_string(), Value::Null),
        (None, Some(vid)) => {
            let max_h = a.get("maxHeight").and_then(|v| v.as_u64()).unwrap_or(360);
            let scan = f_arg(a, "scanSeconds")?.unwrap_or(300.0);
            let bucket = s_arg(a, "bucket").unwrap_or("switch-game-video");
            let body = json!({"videoId": vid, "startSeconds": 0, "durationSeconds": scan, "bucketName": bucket, "maxHeight": max_h,
                "objectKey": format!("video-engine-scout/{vid}-{max_h}p.mp4")});
            let url = format!("{}/integration/apis/youtube/clips", ctx.integration);
            let r = relay(httpc::post_json(&url, &body, 900), "연동 API(훑어볼 낮은 화질 사본)")?;
            let u = r["videoUrl"].as_str().ok_or_else(|| ApiError::new(502, "INTEGRATION_FAILED", "응답에 videoUrl이 없다"))?.to_string();
            (u.clone(), json!({"videoUrl": u, "maxHeight": max_h, "scanSeconds": scan, "reused": r["reused"]}))
        }
        _ => return Err(ApiError::bad("MISSING_ARGUMENT", "videoId(find_trailer 결과) 또는 source가 필요하다")),
    };
    let name = format!("{}.png", new_id());
    let path = ctx.data.join("frames").join(&name);
    let want = a.get("sheet").and_then(|v| v.as_bool()) != Some(false);
    let found = ctx.engine.scout(&src, length, max, want.then_some(path.as_path()))?;
    let mut out = found["scout"].clone();
    out["fetched"] = fetched;
    out["note"] = json!("후보 start·duration을 fetch_clip의 start·duration에 그대로 준다(in:0을 그대로 쓰지 않는다). skip 구간은 쓰지 않는다. 접촉 시트: 위에서부터 후보 줄(왼쪽 위 흰 네모 수 = 순위), 마지막 빨간 테두리 줄은 건너뛸 구간 대표 프레임");
    let mut png = None;
    if want {
        if found["sheetError"].is_null() {
            out["contactSheet"] = json!({"url": format!("/video/apis/files/frames/{name}"), "png": path.to_string_lossy(), "rows": found["rows"]});
            png = Some(path.to_string_lossy().to_string());
        } else {
            out["contactSheet"] = json!({"error": found["sheetError"]});
        }
    }
    Ok((out, png))
}

/// 게임 하나의 로고·배너·히어로·스크린샷·대표 색 소재를 찾아 파일 저장소 주소로 돌려준다 — 연동 API `POST /integration/apis/game-assets/lookup`.
/// `appid`(스팀) 또는 `name`(스팀 상점 이름과 같아야 한다) 중 하나가 필요하다. 응답(`logo`·`banner`·`hero`·`screenshots[]`의 `url`·`hasAlpha`·`width`·`height`, `colors`, `missing`, `notice`)은 그대로 전한다.
pub fn find_game_assets(ctx: &Ctx, a: &Value) -> ApiResult<Value> {
    let appid = s_arg(a, "appid");
    let name = s_arg(a, "name");
    if appid.is_none() && name.is_none() {
        return Err(ApiError::bad("MISSING_ARGUMENT", "appid 또는 name이 필요하다"));
    }
    let mut body = json!({});
    if let Some(v) = appid {
        body["appid"] = json!(v);
    }
    if let Some(v) = name {
        body["name"] = json!(v);
    }
    if let Some(n) = a.get("screenshotLimit").and_then(|v| v.as_u64()) {
        body["screenshotLimit"] = json!(n);
    }
    if a.get("refresh").and_then(|v| v.as_bool()) == Some(true) {
        body["refresh"] = json!(true);
    }
    let url = format!("{}/integration/apis/game-assets/lookup", ctx.integration);
    relay(httpc::post_json(&url, &body, 120), "연동 API(게임 소재 찾기)")
}

fn relay(r: anyhow::Result<httpc::Response>, what: &str) -> ApiResult<Value> {
    let r = r.map_err(|e| ApiError::new(502, "INTEGRATION_UNREACHABLE", format!("{what}에 닿지 못했다: {e:#}")))?;
    if (200..300).contains(&r.status) {
        Ok(r.json())
    } else {
        Err(ApiError::new(502, "INTEGRATION_FAILED", format!("{what} 응답 {}: {}", r.status, String::from_utf8_lossy(&r.body))))
    }
}

// ---- AI가 문서를 쓰는 데 필요한 것 ----

/// 작성 안내 — 어휘(`describe`)가 "무엇이 있나"라면 이것은 "어떻게 쓰나"다. 정본은 여기 한 곳.
/// `guide`는 시안 → 허락 → 템플릿 → 영상 순서와 쓰는 법이고, `usageExamples`는 요소·효과가 어떻게 쓰이는지 보이는 예시 문서일 뿐이다 —
/// 고르거나 채워 쓰는 틀이 아니다(영상마다 시안대로 새 문서를 짠다).
pub fn authoring_guide() -> Value {
    let doc = |s: &str| serde_json::from_str::<Value>(s).unwrap_or(Value::Null);
    let note = "요소·효과 쓰임 예시일 뿐이다 — 고르거나 복사해 값만 바꾸는 틀이 아니다. 새 영상은 시안대로 새 문서를 짠다.";
    json!({
        "guide": include_str!("../guide/authoring-guide.md"),
        "usageExamples": [
            {"name": "글자·숫자·그래프", "shows": "소재 없이 글자·도형·숫자 올라가기·그래프·ambient 배경", "note": note, "document": doc(include_str!("../guide/general.example.json"))},
            {"name": "이미지 여러 장+글자", "shows": "image 요소를 흰 판 위에 contain으로, 장면 전환, 글자 가림막 모션", "note": note, "document": doc(include_str!("../guide/product-intro.example.json"))},
            {"name": "영상 클립+로고·스크린샷", "shows": "cover 클립·박자 컷·속도 구간·효과·로고 배치", "note": note,
             "sourceGuide": include_str!("../guide/game-footage.md"),
             "document": doc(include_str!("../guide/game-intro.example.json"))},
        ],
    })
}


/// 스키마 위치와 어휘 — 엔진이 그릴 수 있는 것이 곧 스키마다.
pub fn describe() -> Value {
    json!({
        "schemaPath": "schema/videodoc.v1.schema.json",
        "schema": serde_json::from_str::<Value>(include_str!("../../schema/videodoc.v1.schema.json")).unwrap_or(Value::Null),
        "vocabulary": {
            "elementKinds": ["text", "shape", "image", "chart"],
            "elementKindsNote": "shape(rect·rrect·ellipse·line, 단색·그라데이션·테두리선)와 image(sources의 image 소재), chart(값 배열을 선·막대로)도 그린다 — 글자 뒤 가림막·배너·강조 띠·시세 그래프에 쓴다. 그리는 순서는 elements 배열 순서다(layer 필드는 없다)",
            "countUp": "글자 요소의 count {from(기본 0), seconds(기본 1), delay}: value 안 첫 숫자가 from에서 value의 숫자까지 올라간다. 소수 자릿수·천 단위 쉼표·앞뒤 기호($·▲·%)는 value 모양 그대로. 예: value \"$1,234.56\" + count {seconds: 1.2}",
            "textSpans": "글자 요소의 spans [{text, color, weight}]: value 안에서 text와 같은 구간(나타나는 모든 자리)만 다른 색·굵기로. 예: value \"나스닥 3.2% 상승\" + spans [{text: \"3.2%\", color: \"#ff9f1c\", weight: 900}]. 숫자가 올라가는 글자에도 쓴다(숫자 자리는 끝값 첫 글자의 모양)",
            "chart": "kind chart + chart {type: line|bar, values[], min, max, color, seconds(그려지는 시간, 기본 0.8), delay}. line: width·fill(선 아래 색)·dot(끝점), 왼쪽부터 길이를 따라 그어진다. bar: colors[](막대마다)·gap·radius, 바닥에서 차례로 자란다",
            "ambient": "background.ambient {kind: drift, from, to, angle, swing(도), period(초), glow(색), glowOpacity}: 정지 화면에 까는 느린 그라데이션 흔들림+떠다니는 빛무리. 소재 클립 없는 장면의 배경 단색·그라데이션 도형 대신 쓴다",
            "effects": ["shake", "flash"],
            "shapeTypes": ["rect", "rrect", "ellipse", "line"],
            "transitions": ["cut", "fade", "flash", "dip", "wipe", "slide", "zoom"],
            "motionPresets": ["fade-up", "scale-in", "slide-left", "slide-right", "fade", "wipe-in"],
            "authoring": "문서를 쓰기 전에 authoring_guide(GET /authoring-guide)를 읽는다 — 시안 → 허락 → 템플릿 → 영상 순서와 쓰는 법(요소·효과 쓰임 예시 문서 포함, 고르는 틀이 아니다)",
            "clipFit": ["cover", "contain"],
            "clipSpeeds": "background.clip.speeds: [{from(장면 안 초), speed}] — from부터 그 배속으로 흐른다(첫 from 앞은 clip.speed). speed 0 = 그 시각 프레임을 멈춰 잡는 정지 프레임(그 위에 글자를 얹는다). 소재 소리는 audio 트랙이 따로 가져 속도 영향이 없다. 정지 프레임 구간은 결과 검사가 의도(intended)로 본다",
            "softEdges": "transition.softness(wipe)·motion.softness(wipe-in): 0~1, 가장자리 띠의 폭(이동 길이 비율, 기본 0 = 직선). 도형(rect·rrect)·글자의 style.shadow {dx, dy, blur, color}: 그림자",
            "textAlign": ["left", "center", "right"],
            "sourceKinds": ["video", "audio"],
            "beatModes": ["auto", "grid", "onset"],
            "beatReferences": "untilBeat(장면 끝)·motion.onBeat·visible.fromBeat·effect.atBeat — seconds류와 함께 쓰지 않는다. 박자는 beats.track번 소리 트랙에서 뽑거나 beats.times에 직접 적는다",
        },
        "fonts": {"default": "assets/fonts/NotoSansKR-ksx1001.woff2", "note": "theme.font.<이름>에 서체 파일 경로(서버 기준 폴더 기준 상대 경로 또는 절대 경로)를 적고 style.font에서 그 이름을 쓴다. 한글 글자는 서체에 글리프가 있어야 한다"},
        "sources": "sources.<이름>.path는 파일 경로 또는 http(s) 주소. fetch_clip이 돌려주는 videoUrl을 그대로 쓴다",
        "settings": settings::catalog(),
        "minimalExample": {
            "version": 1,
            "meta": {"title": "제목", "description": "설명", "tags": ["태그"]},
            "theme": {"color": {"accent": "#ffd23f"}, "font": {"display": "assets/fonts/NotoSansKR-ksx1001.woff2"}},
            "sources": {"game": {"kind": "video", "path": "https://…/clip.mp4"}},
            "audio": [{"source": "game", "in": 0, "out": 12, "at": 0}],
            "beats": {"track": 0, "mode": "auto"},
            "scenes": [
                {"id": "s1", "untilBeat": 2, "background": {"clip": {"source": "game", "in": 0, "sync": true, "fit": "cover"}},
                 "elements": [{"id": "title", "kind": "text", "value": "제목 글자", "box": {"x": 60, "y": 1200, "w": 960, "h": 240},
                    "style": {"font": "display", "size": 96, "color": "$accent", "align": "center", "stroke": {"color": "#000000", "width": 6}},
                    "motion": {"preset": "scale-in", "duration": 0.6}}]},
                {"id": "s2", "seconds": 4, "transition": {"kind": "fade", "seconds": 0.3}, "background": {"clip": {"source": "game", "in": 4, "sync": true}}}
            ],
            "usedWith": "format(\"shorts-vertical\")를 create_document에 주면 width·height·fps를 채운다"
        },
    })
}

#[cfg(test)]
mod job_view_tests {
    use super::*;

    #[test]
    fn job_view_maps_five_states() {
        for (status, state) in [("QUEUED", "queued"), ("RENDERING", "running"), ("COMPLETED", "done"), ("FAILED", "failed"), ("CANCELLED", "cancelled")] {
            let v = job_view(&json!({"id": "a1", "status": status, "progress": 0.5, "error": null, "result": null}));
            assert_eq!((v["job_id"].as_str(), v["state"].as_str()), (Some("a1"), Some(state)));
            assert_eq!(v.get("error").is_some(), status == "FAILED");
            assert!(v.get("result").is_none());
        }
        let v = job_view(&json!({"id": "a1", "status": "FAILED", "error": "ffmpeg 종료 1"}));
        assert_eq!(v["error"], json!({"cause": "RENDER_FAILED", "message": "ffmpeg 종료 1"}));
        let v = job_view(&json!({"id": "a1", "status": "COMPLETED", "result": {"file": {"path": "/x.mp4"}}}));
        assert_eq!(v["result"]["file"]["path"], json!("/x.mp4"));
    }
}
