//! 렌더 작업 큐 — 제출 → 상태 조회 → 결과 주소. 작업 상태는 파일(`<데이터>/renders/<id>.json`)에도 남겨 서버를 다시 띄워도 읽힌다.
//! 상태 이름·필드는 autocast-remotion의 렌더 작업(QUEUED·RENDERING·COMPLETED·FAILED·CANCELLED, progress 0~1)과 맞춘다.
use crate::doc::VideoDoc;
use crate::render::{Control, Renderer};
use crate::resolve::BeatReport;
use crate::settings::Quality;
use crate::util::{new_id, now_iso, ApiError, ApiResult};
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex};

/// 결과를 autocastify 파일 저장소에 올릴 때의 요청.
#[derive(Clone, Debug)]
pub struct Upload {
    pub bucket: String,
    pub object_key: String,
}

pub struct Job {
    pub id: String,
    pub status: &'static str,
    pub error: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub document_id: Option<String>,
    pub version: Option<u32>,
    pub quality: Quality,
    pub upload: Option<Upload>,
    pub source_run_id: Option<String>,
    pub source_step: Option<String>,
    pub total_frames: u32,
    pub fps: u32,
    /// (시작 프레임, 장면 id, 의도 정보 `{still, blackOk, dipSeconds}` — 결과 검사가 멈춘·검은 구간이 의도인지 가르는 데 쓴다)
    pub scene_starts: Vec<(u32, String, Value)>,
    pub result: Option<Value>,
    ctl: Arc<Control>,
    work: Option<(VideoDoc, BeatReport)>,
}

/// 장면이 의도해서 멈춰 있거나 검은지 — 소재 클립이 없는 장면은 배경색·요소뿐이라 움직이지 않는 것이 설계다.
/// `still`: 클립 없음. `blackOk`: 클립 없음 + 배경이 검정(기본). `dipSeconds`: 이 장면 앞 전환이 검정을 거치는 dip·fade면 그 길이(그 구간의 검은 프레임은 의도).
fn scene_intent(doc: &VideoDoc, sc: &crate::doc::Scene) -> Value {
    let bg = sc.background.as_ref();
    let no_clip = bg.is_none_or(|b| b.clip.is_none());
    let black = bg.and_then(|b| b.color.as_ref()).map_or(true, |c| doc.resolve_color(c).and_then(|x| crate::doc::parse_hex(&x)).is_some_and(|(r, g, b, _)| (r as u32 + g as u32 + b as u32) <= 3 * 26));
    let dip = sc.transition.as_ref().filter(|t| t.kind == "dip" && t.color.as_ref().map_or(true, |c| doc.resolve_color(c).and_then(|x| crate::doc::parse_hex(&x)).is_some_and(|(r, g, b, _)| (r as u32 + g as u32 + b as u32) <= 3 * 26))).map(|t| t.seconds.unwrap_or(0.0));
    // 문서가 적은 정지 프레임(speed 0) 구간 — 장면 안 [from, to) 초. 결과 검사가 이 구간의 멈춤을 의도로 본다.
    let mut freezes: Vec<[f64; 2]> = vec![];
    if let Some(c) = bg.and_then(|b| b.clip.as_ref()) {
        let secs = sc.seconds.unwrap_or(0.0);
        let mut steps: Vec<(f64, f64)> = c.speeds.iter().map(|k| (k.from, k.speed)).collect();
        steps.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        for (i, (f, sp)) in steps.iter().enumerate() {
            if *sp == 0.0 {
                freezes.push([*f, steps.get(i + 1).map_or(secs, |n| n.0)]);
            }
        }
    }
    serde_json::json!({"still": no_clip, "blackOk": no_clip && black, "dipSeconds": dip, "freezes": freezes})
}

pub struct Jobs {
    dir: PathBuf,
    base: PathBuf,
    storage: String,
    map: Mutex<HashMap<String, Job>>,
    queue: Mutex<VecDeque<String>>,
    cv: Condvar,
}

/// 제출 요청에서 받은 것.
pub struct Submit {
    pub doc: VideoDoc,
    pub beats: BeatReport,
    pub document_id: Option<String>,
    pub version: Option<u32>,
    pub quality: Quality,
    pub upload: Option<Upload>,
    pub source_run_id: Option<String>,
    pub source_step: Option<String>,
}

impl Jobs {
    /// 작업 폴더를 읽어 지난 작업을 되살리고 작업자 스레드를 띄운다. 돌던 작업은 서버가 죽은 것이라 FAILED로 마감한다.
    pub fn start(data: &std::path::Path, base: PathBuf, storage: String, workers: usize) -> Arc<Jobs> {
        let dir = data.join("renders");
        let _ = std::fs::create_dir_all(&dir);
        let jobs = Arc::new(Jobs { dir, base, storage, map: Mutex::new(HashMap::new()), queue: Mutex::new(VecDeque::new()), cv: Condvar::new() });
        jobs.load();
        for _ in 0..workers.max(1) {
            let j = jobs.clone();
            std::thread::spawn(move || j.worker());
        }
        jobs
    }

    fn mp4_path(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.mp4"))
    }

    fn load(&self) {
        let Ok(rd) = std::fs::read_dir(&self.dir) else { return };
        let mut map = self.map.lock().unwrap();
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            let Ok(t) = std::fs::read_to_string(&p) else { continue };
            let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
            let id = v["id"].as_str().unwrap_or_default().to_string();
            let mut status = match v["status"].as_str().unwrap_or("FAILED") {
                "COMPLETED" => "COMPLETED",
                "CANCELLED" => "CANCELLED",
                "FAILED" => "FAILED",
                _ => "FAILED",
            };
            let mut error = v["error"].as_str().map(String::from);
            if matches!(v["status"].as_str(), Some("QUEUED") | Some("RENDERING")) {
                status = "FAILED";
                error = Some("서버가 다시 떠서 이 작업은 끝나지 못했다".into());
            }
            let job = Job {
                id: id.clone(),
                status,
                error,
                created_at: v["createdAt"].as_str().unwrap_or_default().into(),
                updated_at: v["updatedAt"].as_str().unwrap_or_default().into(),
                document_id: v["documentId"].as_str().map(String::from),
                version: v["version"].as_u64().map(|x| x as u32),
                quality: Quality::from_json(v.get("quality")).unwrap_or_default(),
                upload: None,
                source_run_id: v["sourceRunId"].as_str().map(String::from),
                source_step: v["sourceStep"].as_str().map(String::from),
                total_frames: v["frames"].as_u64().unwrap_or(0) as u32,
                fps: v["fps"].as_u64().unwrap_or(30) as u32,
                scene_starts: v["timeline"]["scenes"].as_array().map(|a| a.iter().map(|s| (s["startFrame"].as_u64().unwrap_or(0) as u32, s["label"].as_str().unwrap_or("").to_string(), s["intent"].clone())).collect()).unwrap_or_default(),
                result: v.get("result").filter(|r| !r.is_null()).cloned(),
                ctl: Arc::new(Control::default()),
                work: None,
            };
            map.insert(id, job);
        }
    }

    fn persist(&self, j: &Job) {
        let _ = std::fs::write(self.dir.join(format!("{}.json", j.id)), serde_json::to_vec_pretty(&self.view(j)).unwrap_or_default());
    }

    /// 끝난 MP4가 이 PC의 어디에 있는지 — `result.file`에 `path`(절대 경로)·`bytes`를 합친다.
    /// 업로드한 작업이면 `file`에 이미 `id`·`contentUrl`·`url`이 있고, 그 옆에 합친다(기존 필드는 그대로).
    /// 저장해 둔 값을 믿지 않고 보일 때마다 파일을 다시 본다 — 데이터 폴더가 옮겨졌거나 파일이 지워졌으면 `path`를 내지 않는다(없는 경로를 알리지 않는다).
    fn result_with_file(&self, j: &Job) -> Value {
        let Some(result) = &j.result else { return Value::Null };
        let mut result = result.clone();
        if j.status != "COMPLETED" {
            return result;
        }
        let mut file = result.get("file").and_then(|f| f.as_object()).cloned().unwrap_or_default();
        file.remove("path");
        file.remove("bytes");
        if let Ok(abs) = std::fs::canonicalize(self.mp4_path(&j.id)) {
            if let Ok(meta) = std::fs::metadata(&abs) {
                file.insert("path".into(), json!(abs.to_string_lossy()));
                file.insert("bytes".into(), json!(meta.len()));
            }
        }
        if let Some(obj) = result.as_object_mut() {
            if !file.is_empty() {
                obj.insert("file".into(), Value::Object(file));
            }
        }
        result
    }

    fn view(&self, j: &Job) -> Value {
        let done = j.ctl.done.load(Ordering::Relaxed);
        let progress = match j.status {
            "COMPLETED" => 1.0,
            "QUEUED" => 0.0,
            _ if j.total_frames > 0 => (done as f64 / j.total_frames as f64).min(0.99),
            _ => 0.0,
        };
        let mut v = json!({
            "id": j.id, "status": j.status, "progress": progress, "error": j.error,
            "documentId": j.document_id, "version": j.version, "quality": j.quality.to_json(),
            "sourceRunId": j.source_run_id, "sourceStep": j.source_step,
            "frames": j.total_frames, "fps": j.fps,
            "timeline": {"fps": j.fps, "scenes": j.scene_starts.iter().map(|(f, l, i)| json!({"startFrame": f, "label": l, "intent": i})).collect::<Vec<_>>()},
            "createdAt": j.created_at, "updatedAt": j.updated_at,
            "result": self.result_with_file(j),
        });
        if j.status == "COMPLETED" {
            v["videoUrl"] = json!(format!("/video/apis/renders/{}/video", j.id));
        }
        v
    }

    /// 큐에 올린다. 상태는 QUEUED로 시작한다.
    pub fn submit(&self, s: Submit) -> Value {
        let id = new_id();
        let fps = s.doc.fps;
        let mut starts = vec![];
        let mut acc = 0u32;
        for sc in &s.doc.scenes {
            starts.push((acc, sc.id.clone(), scene_intent(&s.doc, sc)));
            acc += s.doc.scene_frames(sc);
        }
        let now = now_iso();
        let job = Job {
            id: id.clone(),
            status: "QUEUED",
            error: None,
            created_at: now.clone(),
            updated_at: now,
            document_id: s.document_id,
            version: s.version,
            quality: s.quality,
            upload: s.upload,
            source_run_id: s.source_run_id,
            source_step: s.source_step,
            total_frames: s.doc.total_frames(),
            fps,
            scene_starts: starts,
            result: None,
            ctl: Arc::new(Control::default()),
            work: Some((s.doc, s.beats)),
        };
        let v = self.view(&job);
        self.persist(&job);
        self.map.lock().unwrap().insert(id.clone(), job);
        self.queue.lock().unwrap().push_back(id);
        self.cv.notify_one();
        v
    }

    pub fn get(&self, id: &str) -> ApiResult<Value> {
        self.map.lock().unwrap().get(id).map(|j| self.view(j)).ok_or_else(|| ApiError::not_found("RENDER_NOT_FOUND", format!("렌더 작업이 없다: {id}")))
    }

    pub fn list(&self, status: Option<&str>) -> Value {
        let m = self.map.lock().unwrap();
        let mut v: Vec<Value> = m.values().filter(|j| status.is_none_or(|s| j.status == s)).map(|j| self.view(j)).collect();
        v.sort_by(|a, b| b["createdAt"].as_str().cmp(&a["createdAt"].as_str()));
        json!(v)
    }

    /// 대기·진행 중인 작업만 취소한다. 끝난 작업은 지우지 않는다(409).
    pub fn cancel(&self, id: &str) -> ApiResult<Value> {
        let mut m = self.map.lock().unwrap();
        let j = m.get_mut(id).ok_or_else(|| ApiError::not_found("RENDER_NOT_FOUND", format!("렌더 작업이 없다: {id}")))?;
        if j.status != "QUEUED" && j.status != "RENDERING" {
            return Err(ApiError::conflict("RENDER_NOT_CANCELLABLE", format!("이미 {} 상태라 취소할 수 없다", j.status)));
        }
        j.ctl.cancel.store(true, Ordering::Relaxed);
        j.status = "CANCELLED";
        j.updated_at = now_iso();
        j.work = None;
        self.queue.lock().unwrap().retain(|q| q != id);
        self.persist(j);
        Ok(self.view(j))
    }

    /// 완료된 결과 MP4 경로.
    pub fn video_path(&self, id: &str) -> ApiResult<PathBuf> {
        let m = self.map.lock().unwrap();
        let j = m.get(id).ok_or_else(|| ApiError::not_found("RENDER_NOT_FOUND", format!("렌더 작업이 없다: {id}")))?;
        if j.status != "COMPLETED" {
            return Err(ApiError::conflict("RENDER_NOT_COMPLETED", format!("완료된 영상이 없다(상태 {})", j.status)));
        }
        Ok(self.mp4_path(id))
    }

    fn set(&self, id: &str, f: impl FnOnce(&mut Job)) {
        let mut m = self.map.lock().unwrap();
        if let Some(j) = m.get_mut(id) {
            f(j);
            j.updated_at = now_iso();
            self.persist(j);
        }
    }

    fn worker(self: Arc<Self>) {
        loop {
            let id = {
                let mut q = self.queue.lock().unwrap();
                loop {
                    if let Some(id) = q.pop_front() {
                        break id;
                    }
                    q = self.cv.wait(q).unwrap();
                }
            };
            let taken = {
                let mut m = self.map.lock().unwrap();
                match m.get_mut(&id) {
                    Some(j) if j.status == "QUEUED" => {
                        j.status = "RENDERING";
                        j.updated_at = now_iso();
                        j.work.take().map(|w| (w, j.ctl.clone(), j.quality.clone(), j.upload.clone()))
                    }
                    _ => None,
                }
            };
            let Some(((doc, beats), ctl, quality, upload)) = taken else { continue };
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.run(&id, doc, beats, &ctl, &quality, upload)));
            let res = res.unwrap_or_else(|_| Err("렌더 중 예기치 못한 중단".into()));
            let cancelled = ctl.cancel.load(Ordering::Relaxed);
            self.set(&id, |j| {
                if cancelled {
                    j.status = "CANCELLED";
                } else {
                    match res {
                        Ok(v) => {
                            j.status = "COMPLETED";
                            j.result = Some(v);
                        }
                        Err(e) => {
                            j.status = "FAILED";
                            j.error = Some(e);
                        }
                    }
                }
            });
            if cancelled {
                let _ = std::fs::remove_file(self.mp4_path(&id));
            } else if let Ok(j) = self.get(&id) {
                // 알림 주소(VIDEO_NOTIFY_URL)가 있을 때만 끝·실패를 알린다.
                match j["status"].as_str() {
                    Some("COMPLETED") => crate::notify::notify("렌더 완료", &format!("작업 {id} 렌더가 끝났다"), "info"),
                    _ => crate::notify::notify("렌더 실패", &format!("작업 {id}: {}", j["error"].as_str().unwrap_or("알 수 없는 오류")), "error"),
                }
            }
        }
    }

    fn run(&self, id: &str, doc: VideoDoc, beats: BeatReport, ctl: &Control, q: &Quality, upload: Option<Upload>) -> Result<Value, String> {
        let secs = doc.total_frames() as f64 / doc.fps as f64;
        let out = self.mp4_path(id);
        let r = Renderer::new(doc, &self.base).map_err(|e| format!("{e:#}"))?;
        let t0 = std::time::Instant::now();
        let report = r.render_with(&out.to_string_lossy(), q, Some(ctl)).map_err(|e| format!("{e:#}"))?;
        let el = t0.elapsed().as_secs_f64();
        let size = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
        let mut result = json!({"videoSeconds": secs, "renderSeconds": el, "realtimeFactor": secs / el, "bytes": size, "beats": beats});
        report.add_to(&mut result);
        if let Some(u) = upload {
            result["file"] = crate::ops::upload_file(&self.storage, &u.bucket, &u.object_key, &out).map_err(|e| format!("파일 저장소 업로드 실패: {e}"))?;
        }
        Ok(result)
    }
}
