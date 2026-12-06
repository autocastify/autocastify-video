//! 영상 문서 저장소 — 문서를 등록하고 판(1판·2판…)으로 쌓는다. 파일 하나가 한 판이다(`<데이터>/documents/<id>/v<n>.json`).
//!
//! 판은 쌓기만 한다(덮어쓰기·삭제 없음). 되돌리기는 앞 판의 내용을 새 판으로 한 번 더 쌓는 것이라 되돌린 일도 이력에 남는다.
use crate::util::{new_id, now_iso, ApiError, ApiResult};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Mutex;

pub struct Store {
    dir: PathBuf,
    lock: Mutex<()>,
}

fn io(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(e)
}

impl Store {
    pub fn new(data: &std::path::Path) -> Store {
        Store { dir: data.join("documents"), lock: Mutex::new(()) }
    }

    fn doc_dir(&self, id: &str) -> ApiResult<PathBuf> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err(ApiError::bad("INVALID_DOCUMENT_ID", "문서 id는 영문·숫자·-·_만 쓴다"));
        }
        Ok(self.dir.join(id))
    }

    fn read_index(&self, id: &str) -> ApiResult<Value> {
        let p = self.doc_dir(id)?.join("index.json");
        let t = std::fs::read_to_string(&p).map_err(|_| ApiError::not_found("DOCUMENT_NOT_FOUND", format!("등록된 문서가 없다: {id}")))?;
        serde_json::from_str(&t).map_err(io)
    }

    fn write_json(p: &std::path::Path, v: &Value) -> ApiResult<()> {
        std::fs::write(p, serde_json::to_vec_pretty(v).map_err(io)?).map_err(io)
    }

    /// 새 문서를 1판으로 등록한다.
    pub fn create(&self, name: &str, doc: &Value, note: Option<&str>) -> ApiResult<Value> {
        let _g = self.lock.lock().unwrap();
        let id = new_id();
        let d = self.doc_dir(&id)?;
        std::fs::create_dir_all(&d).map_err(io)?;
        let now = now_iso();
        let idx = json!({"id": id, "name": name, "createdAt": now, "updatedAt": now, "latest": 1,
            "versions": [{"version": 1, "createdAt": now, "note": note, "revertOf": null}]});
        Self::write_json(&d.join("v1.json"), doc)?;
        Self::write_json(&d.join("index.json"), &idx)?;
        Ok(idx)
    }

    /// 새 판을 쌓는다. `revert_of`는 되돌리기로 쌓은 판이 가리키는 앞 판.
    pub fn add_version(&self, id: &str, doc: &Value, note: Option<&str>, revert_of: Option<u32>) -> ApiResult<Value> {
        let _g = self.lock.lock().unwrap();
        let mut idx = self.read_index(id)?;
        let n = idx["latest"].as_u64().unwrap_or(0) as u32 + 1;
        let now = now_iso();
        Self::write_json(&self.doc_dir(id)?.join(format!("v{n}.json")), doc)?;
        idx["latest"] = json!(n);
        idx["updatedAt"] = json!(now);
        idx["versions"].as_array_mut().unwrap().push(json!({"version": n, "createdAt": now, "note": note, "revertOf": revert_of}));
        Self::write_json(&self.doc_dir(id)?.join("index.json"), &idx)?;
        Ok(idx)
    }

    /// 한 판의 문서와 판 번호(`version`이 없으면 최신 판).
    pub fn get(&self, id: &str, version: Option<u32>) -> ApiResult<(Value, u32)> {
        let idx = self.read_index(id)?;
        let latest = idx["latest"].as_u64().unwrap_or(1) as u32;
        let v = version.unwrap_or(latest);
        if v == 0 || v > latest {
            return Err(ApiError::not_found("VERSION_NOT_FOUND", format!("{v}판이 없다(최신 {latest}판)")));
        }
        let t = std::fs::read_to_string(self.doc_dir(id)?.join(format!("v{v}.json"))).map_err(io)?;
        Ok((serde_json::from_str(&t).map_err(io)?, v))
    }

    /// 앞 판으로 되돌린다 — `to`가 없으면 최신 바로 앞 판. 그 내용을 새 판으로 쌓는다.
    pub fn revert(&self, id: &str, to: Option<u32>) -> ApiResult<Value> {
        let idx = self.read_index(id)?;
        let latest = idx["latest"].as_u64().unwrap_or(1) as u32;
        let target = match to {
            Some(t) => t,
            None if latest >= 2 => latest - 1,
            None => return Err(ApiError::conflict("NOTHING_TO_REVERT", "1판뿐이라 되돌릴 앞 판이 없다")),
        };
        let (doc, target) = self.get(id, Some(target))?;
        self.add_version(id, &doc, Some(&format!("{target}판으로 되돌림")), Some(target))
    }

    /// 판 이력(최신이 뒤).
    pub fn history(&self, id: &str) -> ApiResult<Value> {
        self.read_index(id)
    }

    pub fn list(&self) -> ApiResult<Value> {
        let mut out = vec![];
        if let Ok(rd) = std::fs::read_dir(&self.dir) {
            for e in rd.flatten() {
                if let Ok(t) = std::fs::read_to_string(e.path().join("index.json")) {
                    if let Ok(v) = serde_json::from_str::<Value>(&t) {
                        out.push(json!({"id": v["id"], "name": v["name"], "latest": v["latest"], "createdAt": v["createdAt"], "updatedAt": v["updatedAt"]}));
                    }
                }
            }
        }
        out.sort_by(|a, b| b["updatedAt"].as_str().cmp(&a["updatedAt"].as_str()));
        Ok(json!(out))
    }
}
