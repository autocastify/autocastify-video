//! 템플릿 — 시안대로 새로 만든 영상 문서에 자료 자리(`{{이름}}`)를 두고, 자료(공통 값 + 반복 행)를 넣어 영상 문서를 찍어 낸다.
//!
//! - 자료 자리: 문서 안 글자 값 어디든 `{{이름}}`. 값 전체가 `"{{이름}}"` 하나면 자료의 JSON 형(숫자·참거짓)이 그대로 들어간다.
//! - 반복 장면: `repeatScene`이 가리키는 장면 하나를 행마다 복제한다(장면·요소 id는 `-1`, `-2`… 가 붙는다). 그 장면 안에서만 행 값과 `{{_index}}`(1부터)를 쓴다.
//! - 소재 이름에 `{{_index}}`가 든 `sources` 항목도 행마다 하나씩 만들어진다(행마다 다른 이미지 주소).
//! - 코드·식은 없다 — 이름 바꿔치기와 장면 복제뿐이다.
use crate::util::{now_iso, ApiError, ApiResult};
use serde_json::{json, Map, Value};
use std::collections::BTreeSet;
use std::path::PathBuf;

pub struct Templates {
    dir: PathBuf,
}

fn io(e: impl std::fmt::Display) -> ApiError {
    ApiError::internal(e)
}

fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 64 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// 문자열 안 `{{이름}}`을 차례로 훑는다 — (시작, 끝, 이름).
fn slots(s: &str) -> Vec<(usize, usize, &str)> {
    let mut out = vec![];
    let mut i = 0;
    while let Some(a) = s[i..].find("{{") {
        let a = i + a;
        let Some(b) = s[a + 2..].find("}}") else { break };
        let b = a + 2 + b;
        let name = s[a + 2..b].trim();
        if !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '-' || c == '.') {
            out.push((a, b + 2, name));
        }
        i = b + 2;
    }
    out
}

fn collect(v: &Value, out: &mut BTreeSet<String>) {
    match v {
        Value::String(s) => out.extend(slots(s).into_iter().map(|(_, _, n)| n.to_string())),
        Value::Array(a) => a.iter().for_each(|x| collect(x, out)),
        Value::Object(o) => o.values().for_each(|x| collect(x, out)),
        _ => {}
    }
}

/// `{{이름}}`을 값으로 바꾼다. 못 찾은 이름은 `missing`에 모은다.
fn subst(v: &Value, vars: &Map<String, Value>, missing: &mut BTreeSet<String>) -> Value {
    match v {
        Value::String(s) => {
            let sl = slots(s);
            if sl.is_empty() {
                return v.clone();
            }
            if sl.len() == 1 && sl[0].0 == 0 && sl[0].1 == s.len() {
                return match vars.get(sl[0].2) {
                    Some(x) => x.clone(),
                    None => {
                        missing.insert(sl[0].2.to_string());
                        v.clone()
                    }
                };
            }
            let mut out = String::new();
            let mut at = 0;
            for (a, b, n) in sl {
                out.push_str(&s[at..a]);
                match vars.get(n) {
                    Some(Value::String(x)) => out.push_str(x),
                    Some(Value::Null) | None => {
                        missing.insert(n.to_string());
                    }
                    Some(x) => out.push_str(&x.to_string()),
                }
                at = b;
            }
            out.push_str(&s[at..]);
            Value::String(out)
        }
        Value::Array(a) => Value::Array(a.iter().map(|x| subst(x, vars, missing)).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), subst(x, vars, missing))).collect()),
        _ => v.clone(),
    }
}

/// 반복 장면 안의 `id`에 `-n`을 붙인다(장면·요소 id가 겹치지 않게).
fn suffix_ids(v: &mut Value, n: usize) {
    if let Value::Object(o) = v {
        if let Some(Value::String(id)) = o.get_mut("id") {
            id.push_str(&format!("-{n}"));
        }
        if let Some(Value::Array(els)) = o.get_mut("elements") {
            for e in els {
                suffix_ids(e, n);
            }
        }
    }
}

fn obj_of(v: Option<&Value>, what: &str) -> ApiResult<Map<String, Value>> {
    match v {
        None | Some(Value::Null) => Ok(Map::new()),
        Some(Value::Object(o)) => Ok(o.clone()),
        _ => Err(ApiError::bad("INVALID_DATA", format!("{what}는 객체여야 한다"))),
    }
}

/// 템플릿 문서 + 자료로 영상 문서를 만든다. `data`는 공통 값, `rows`는 반복 장면에 넣을 행들.
pub fn fill(tpl: &Value, data: Option<&Value>, rows: Option<&Value>) -> ApiResult<Value> {
    let doc = tpl.get("document").cloned().ok_or_else(|| ApiError::internal("템플릿에 document가 없다"))?;
    let common = obj_of(data, "data")?;
    let rows: Vec<Map<String, Value>> = match rows {
        None | Some(Value::Null) => vec![],
        Some(Value::Array(a)) => a.iter().map(|r| obj_of(Some(r), "rows의 행")).collect::<ApiResult<_>>()?,
        _ => return Err(ApiError::bad("INVALID_DATA", "rows는 객체 배열이어야 한다")),
    };
    let rep = tpl.get("repeatScene").and_then(|v| v.as_str());
    let mut missing = BTreeSet::new();
    let mut out = doc.clone();
    if let Some(rep) = rep {
        if rows.is_empty() {
            return Err(ApiError::bad("MISSING_ROWS", format!("이 템플릿은 반복 장면({rep})이 있어 rows(행 1개 이상)가 필요하다")));
        }
        let scenes = doc.get("scenes").and_then(|s| s.as_array()).ok_or_else(|| ApiError::internal("템플릿 scenes가 없다"))?;
        let mut new_scenes = vec![];
        for s in scenes {
            if s.get("id").and_then(|i| i.as_str()) == Some(rep) {
                for (i, row) in rows.iter().enumerate() {
                    let mut vars = common.clone();
                    vars.extend(row.clone());
                    vars.insert("_index".into(), json!((i + 1).to_string()));
                    let mut sc = subst(s, &vars, &mut missing);
                    suffix_ids(&mut sc, i + 1);
                    new_scenes.push(sc);
                }
            } else {
                new_scenes.push(subst(s, &common, &mut missing));
            }
        }
        out["scenes"] = Value::Array(new_scenes);
        if let Some(o) = doc.as_object() {
            for (k, x) in o.iter().filter(|(k, _)| !matches!(k.as_str(), "scenes" | "sources")) {
                out[k.as_str()] = subst(x, &common, &mut missing);
            }
        }
        // 소재 이름에 {{_index}}가 든 항목은 행마다 하나씩 만든다(행마다 다른 이미지·영상 주소).
        if let Some(Value::Object(src)) = doc.get("sources") {
            let mut m = Map::new();
            for (k, x) in src {
                if k.contains("{{_index}}") {
                    for (i, row) in rows.iter().enumerate() {
                        let mut vars = common.clone();
                        vars.extend(row.clone());
                        vars.insert("_index".into(), json!((i + 1).to_string()));
                        let name = subst(&json!(k), &vars, &mut missing);
                        m.insert(name.as_str().unwrap_or(k).to_string(), subst(x, &vars, &mut missing));
                    }
                } else {
                    m.insert(k.clone(), subst(x, &common, &mut missing));
                }
            }
            out["sources"] = Value::Object(m);
        }
    } else {
        if !rows.is_empty() {
            return Err(ApiError::bad("UNEXPECTED_ROWS", "이 템플릿에는 반복 장면(repeatScene)이 없다 — rows 대신 data로 값을 준다"));
        }
        out = subst(&doc, &common, &mut missing);
    }
    if !missing.is_empty() {
        let list: Vec<_> = missing.into_iter().collect();
        return Err(ApiError::bad("MISSING_DATA", format!("자료가 모자란다: {}", list.join(", "))));
    }
    Ok(out)
}

impl Templates {
    pub fn new(data: &std::path::Path) -> Templates {
        Templates { dir: data.join("templates") }
    }

    fn path(&self, name: &str) -> ApiResult<PathBuf> {
        if !valid_name(name) {
            return Err(ApiError::bad("INVALID_TEMPLATE_NAME", "템플릿 이름은 영문·숫자·-·_만(64자 이내) 쓴다"));
        }
        Ok(self.dir.join(format!("{name}.json")))
    }

    pub fn get(&self, name: &str) -> ApiResult<Value> {
        let t = std::fs::read_to_string(self.path(name)?).map_err(|_| ApiError::not_found("TEMPLATE_NOT_FOUND", format!("저장된 템플릿이 없다: {name}")))?;
        serde_json::from_str(&t).map_err(io)
    }

    /// 템플릿을 저장한다(같은 이름이면 덮어쓴다). 자료 자리 목록을 문서에서 뽑아 함께 둔다.
    pub fn save(&self, name: &str, document: &Value, repeat_scene: Option<&str>, description: Option<&str>, sample: Option<&Value>) -> ApiResult<Value> {
        let p = self.path(name)?;
        if !document.is_object() {
            return Err(ApiError::bad("MISSING_DOCUMENT", "document(자료 자리 {{이름}}을 둔 영상 문서)가 필요하다"));
        }
        if let Some(rep) = repeat_scene {
            let ok = document.get("scenes").and_then(|s| s.as_array()).is_some_and(|a| a.iter().any(|s| s.get("id").and_then(|i| i.as_str()) == Some(rep)));
            if !ok {
                return Err(ApiError::bad("INVALID_REPEAT_SCENE", format!("repeatScene {rep}에 맞는 장면 id가 문서에 없다")));
            }
        }
        let mut params = BTreeSet::new();
        collect(document, &mut params);
        params.remove("_index");
        let created = self.get(name).ok().and_then(|t| t.get("createdAt").cloned()).unwrap_or_else(|| json!(now_iso()));
        let t = json!({"name": name, "description": description, "repeatScene": repeat_scene, "params": params, "sample": sample,
            "createdAt": created, "updatedAt": now_iso(), "document": document});
        std::fs::create_dir_all(&self.dir).map_err(io)?;
        std::fs::write(&p, serde_json::to_vec_pretty(&t).map_err(io)?).map_err(io)?;
        Ok(t)
    }

    pub fn list(&self) -> Value {
        let mut out = vec![];
        if let Ok(rd) = std::fs::read_dir(&self.dir) {
            for e in rd.flatten() {
                if let Ok(t) = std::fs::read_to_string(e.path()) {
                    if let Ok(v) = serde_json::from_str::<Value>(&t) {
                        out.push(json!({"name": v["name"], "description": v["description"], "params": v["params"], "repeatScene": v["repeatScene"], "updatedAt": v["updatedAt"]}));
                    }
                }
            }
        }
        out.sort_by(|a, b| b["updatedAt"].as_str().cmp(&a["updatedAt"].as_str()));
        json!(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tpl() -> Value {
        json!({"repeatScene": "item", "document": {"version": 1, "meta": {"title": "{{shop}} 추천"},
            "scenes": [
              {"id": "intro", "seconds": 2, "elements": [{"id": "t", "kind": "text", "value": "{{shop}}"}]},
              {"id": "item", "seconds": 3, "elements": [{"id": "n", "kind": "text", "value": "{{_index}}. {{name}} {{price}}"}, {"id": "i", "kind": "image", "src": "{{img}}"}]}
            ]}})
    }

    #[test]
    fn repeats_scene_and_suffixes_ids() {
        let d = fill(&tpl(), Some(&json!({"shop": "칫솔몰"})), Some(&json!([{"name": "A", "price": "1,000원", "img": "a"}, {"name": "B", "price": 2000, "img": "b"}]))).unwrap();
        let s = d["scenes"].as_array().unwrap();
        assert_eq!(s.len(), 3);
        assert_eq!(s[2]["id"], "item-2");
        assert_eq!(s[2]["elements"][0]["id"], "n-2");
        assert_eq!(s[2]["elements"][0]["value"], "2. B 2000");
        assert_eq!(d["meta"]["title"], "칫솔몰 추천");
    }

    #[test]
    fn reports_missing_and_whole_value_keeps_type() {
        let e = fill(&tpl(), None, Some(&json!([{"name": "A"}]))).unwrap_err();
        assert!(format!("{}", e.body()).contains("shop"));
        let t = json!({"document": {"scenes": [{"id": "a", "n": "{{n}}"}]}});
        assert_eq!(fill(&t, Some(&json!({"n": 5})), None).unwrap()["scenes"][0]["n"], 5);
    }
}
