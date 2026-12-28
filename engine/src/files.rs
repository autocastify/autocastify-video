//! 문서가 쓰는 소재·서체의 목록과 해시 — 콘솔과 코어가 파일을 `sha256:` 이름으로 가리키는 약속(docs/design.md §19.4).
use crate::doc::VideoDoc;
use crate::media;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

/// 목록의 한 줄. `path`는 받는 쪽이 여는 경로다.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Entry {
    pub sha256: String,
    pub bytes: u64,
    pub path: String,
}

const PREFIX: &str = "sha256:";

pub fn sha256_file(path: &Path) -> Result<String> {
    let mut f = std::fs::File::open(path).with_context(|| format!("파일을 열지 못했다: {}", path.display()))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// 해시 기억 — 경로·크기·고친 시각이 같으면 다시 재지 않는다.
pub struct Hashes {
    file: Option<PathBuf>,
    known: Mutex<HashMap<String, (u64, u64, String)>>,
}

impl Hashes {
    /// `file`이 있으면 거기서 읽어 오고 새로 잴 때마다 다시 적는다.
    pub fn new(file: Option<PathBuf>) -> Hashes {
        let known = file.as_ref().and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Hashes { file, known: Mutex::new(known) }
    }

    pub fn entry(&self, path: &Path) -> Result<Entry> {
        let abs = std::path::absolute(path)?;
        let meta = std::fs::metadata(&abs).with_context(|| format!("파일이 없다: {}", path.display()))?;
        let mtime = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos() as u64);
        let key = abs.to_string_lossy().into_owned();
        let hit = self.known.lock().unwrap().get(&key).filter(|k| k.0 == meta.len() && k.1 == mtime).map(|k| k.2.clone());
        let sha256 = match hit {
            Some(h) => h,
            None => {
                let h = sha256_file(&abs)?;
                let mut known = self.known.lock().unwrap();
                known.insert(key.clone(), (meta.len(), mtime, h.clone()));
                if let Some(f) = &self.file {
                    if let Some(d) = f.parent() {
                        let _ = std::fs::create_dir_all(d);
                    }
                    let _ = std::fs::write(f, serde_json::to_vec(&*known).unwrap_or_default());
                }
                h
            }
        };
        Ok(Entry { sha256, bytes: meta.len(), path: key })
    }
}

/// 파일 하나를 목록에 넣고 문서에 적을 이름(`sha256:…`)을 돌려준다.
pub fn add(list: &mut Vec<Entry>, hashes: &Hashes, path: &Path) -> Result<String> {
    let e = hashes.entry(path)?;
    let name = format!("{PREFIX}{}", e.sha256);
    if !list.iter().any(|x| x.sha256 == e.sha256) {
        list.push(e);
    }
    Ok(name)
}

/// 보내는 쪽: 소재·서체를 이 PC의 파일로 풀어(원격은 받아 두고 이미지는 PNG로) 목록을 만들고 문서 경로를 바꾼다.
pub fn pack(doc: &VideoDoc, base: &Path, hashes: &Hashes) -> Result<(VideoDoc, Vec<Entry>)> {
    let mut out = doc.clone();
    let mut list = Vec::new();
    let mut fonts: Vec<_> = out.theme.font.iter_mut().collect();
    fonts.sort();
    for (_, f) in fonts {
        *f = add(&mut list, hashes, &media::locate(base, f)).with_context(|| format!("서체 {f}"))?;
    }
    let mut sources: Vec<_> = out.sources.iter_mut().collect();
    sources.sort_by(|a, b| a.0.cmp(b.0));
    for (name, s) in sources {
        let full = if s.kind == "image" { media::resolve_image(&s.path, base)? } else { media::resolve_source(&s.path, base)? };
        s.path = add(&mut list, hashes, &full).with_context(|| format!("소재 {name}"))?;
    }
    Ok((out, list))
}

/// 받는 쪽: `sha256:` 이름을 목록의 경로로 — 목록에 없는 이름·그냥 경로·주소는 거절한다. 상대 `path`는 `root` 기준.
pub fn lookup(name: &str, list: &[Entry], root: &Path) -> Result<PathBuf, String> {
    name.strip_prefix(PREFIX)
        .and_then(|h| list.iter().find(|e| e.sha256 == h))
        .map(|e| root.join(&e.path))
        .ok_or_else(|| format!("목록에 없는 파일이다: {name}"))
}

/// 받은 문서의 경로를 전부 여는 경로로 되돌린다.
pub fn unpack(doc: &mut VideoDoc, list: &[Entry], root: &Path) -> Result<(), String> {
    for p in doc.theme.font.values_mut().chain(doc.sources.values_mut().map(|s| &mut s.path)) {
        *p = lookup(p, list, root)?.to_string_lossy().into_owned();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 해시는_크기와_시각이_같으면_다시_재지_않고_바뀌면_다시_잰다() {
        let dir = std::env::temp_dir().join(format!("video-hashes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (f, cache) = (dir.join("a"), dir.join("cache/hashes.json"));
        std::fs::write(&f, b"abc").unwrap();
        let a = Hashes::new(Some(cache.clone())).entry(&f).unwrap();
        assert_eq!(a.sha256, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(Hashes::new(Some(cache.clone())).entry(&f).unwrap(), a);
        std::fs::write(&f, b"abcd").unwrap();
        assert_ne!(Hashes::new(Some(cache)).entry(&f).unwrap().sha256, a.sha256);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn 목록에_없는_파일과_그냥_경로는_거절한다() {
        let list = [Entry { sha256: "ab".into(), bytes: 1, path: "f/x".into() }];
        assert_eq!(lookup("sha256:ab", &list, Path::new("/r")).unwrap(), PathBuf::from("/r/f/x"));
        for bad in ["sha256:cd", "/etc/passwd", "x.mp4", "http://127.0.0.1/a.mp4"] {
            assert!(lookup(bad, &list, Path::new("/r")).is_err(), "{bad}");
        }
    }

    #[test]
    fn 문서는_직렬화했다가_읽어도_같다() {
        let text = r##"{"version":1,"fps":30,"width":320,"height":568,"beats":{"times":[0.1,0.30000000000000004]},
          "sources":{"c":{"kind":"video","path":"c.mp4"}},"audio":[{"source":"c","in":1.5,"fadeIn":0.2}],
          "scenes":[{"id":"s","seconds":1.0333333333333334,"background":{"clip":{"source":"c","in":0.7,"focus":{"x":0.1,"y":0.2}}}}]}"##;
        let a = VideoDoc::parse(text).unwrap();
        let s = serde_json::to_string(&a).unwrap();
        assert_eq!(s, serde_json::to_string(&VideoDoc::parse(&s).unwrap()).unwrap());
        assert_eq!(VideoDoc::parse(&s).unwrap().scenes[0].seconds, a.scenes[0].seconds);
    }
}
