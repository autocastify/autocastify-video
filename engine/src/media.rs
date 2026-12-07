//! ffmpeg/ffprobe 입출력 — 디코드(rawvideo 파이프)·인코드·검사.
use anyhow::{bail, Context, Result};
use std::io::Read;
use std::process::{Child, ChildStdout, Command, Stdio};

/// 소재 길이(초). 이미지는 None.
pub fn probe_duration(path: &str) -> Result<f64> {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", path])
        .output()
        .context("ffprobe 실행 실패")?;
    if !out.status.success() {
        bail!("ffprobe 실패: {}", String::from_utf8_lossy(&out.stderr));
    }
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<f64>()
        .context("길이를 읽지 못함")
}

/// 클립 디코더: 출력 해상도 w×h RGBA 프레임을 fps 간격으로 순서대로 낸다.
/// cover는 꽉 채워 자르고(focus 반영), contain은 검은 여백.
pub struct Decoder {
    child: Child,
    out: ChildStdout,
    w: usize,
    h: usize,
    last: Vec<u8>,
}

impl Decoder {
    #[allow(clippy::too_many_arguments)]
    pub fn open(path: &str, start: f64, speed: f64, fps: u32, w: u32, h: u32, cover: bool, focus: (f32, f32)) -> Result<Decoder> {
        let vf = if cover {
            format!(
                "setpts=PTS/{speed},fps={fps},scale={w}:{h}:force_original_aspect_ratio=increase:flags=lanczos,crop={w}:{h}:(iw-{w})*{fx}:(ih-{h})*{fy},format=rgba",
                fx = focus.0,
                fy = focus.1
            )
        } else {
            format!("setpts=PTS/{speed},fps={fps},scale={w}:{h}:force_original_aspect_ratio=decrease:flags=lanczos,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,format=rgba")
        };
        let mut child = Command::new("ffmpeg")
            .args(["-v", "error", "-ss", &format!("{start}"), "-i", path, "-an", "-vf", &vf, "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
            .stdout(Stdio::piped())
            .stdin(Stdio::null())
            .spawn()
            .context("ffmpeg 디코드 실행 실패")?;
        let out = child.stdout.take().unwrap();
        Ok(Decoder { child, out, w: w as usize, h: h as usize, last: vec![0, 0, 0, 255].repeat(w as usize * h as usize) })
    }

    /// 다음 프레임. 소재가 끝났으면 마지막 프레임을 붙든다.
    pub fn next(&mut self) -> &[u8] {
        let n = self.w * self.h * 4;
        let mut buf = vec![0u8; n];
        let mut got = 0;
        while got < n {
            match self.out.read(&mut buf[got..]) {
                Ok(0) | Err(_) => break,
                Ok(k) => got += k,
            }
        }
        if got == n {
            self.last = buf;
        }
        &self.last
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// 소재에 오디오 스트림이 있는가.
pub fn has_audio(path: &str) -> bool {
    Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "a:0", "-show_entries", "stream=codec_type", "-of", "csv=p=0", path])
        .output()
        .map(|o| o.status.success() && !o.stdout.is_empty())
        .unwrap_or(false)
}

/// 소리 트랙 하나(경로가 풀린 상태).
pub struct AudioInput {
    pub path: String,
    pub from: f64,
    pub to: f64,
    pub at: f64,
    pub volume: f64,
    pub fade_in: f64,
    pub fade_out: f64,
}

/// ffmpeg 오디오 필터 그래프: 트랙마다 자르기·음량·페이드·지연 → 섞기 → 영상 길이에 맞춰 자르기.
pub fn audio_filter(tracks: &[AudioInput], total: f64) -> String {
    let mut parts = Vec::new();
    for (i, t) in tracks.iter().enumerate() {
        let len = t.to - t.from;
        let mut f = format!("[{}:a]atrim=start={}:end={},asetpts=PTS-STARTPTS,volume={}", i + 1, t.from, t.to, t.volume);
        if t.fade_in > 0.0 {
            f += &format!(",afade=t=in:st=0:d={}", t.fade_in);
        }
        if t.fade_out > 0.0 {
            f += &format!(",afade=t=out:st={}:d={}", (len - t.fade_out).max(0.0), t.fade_out);
        }
        let ms = (t.at * 1000.0).round() as i64;
        f += &format!(",aresample=48000,adelay={ms}|{ms}[a{i}]");
        parts.push(f);
    }
    let ins: String = (0..tracks.len()).map(|i| format!("[a{i}]")).collect();
    parts.push(format!("{ins}amix=inputs={}:normalize=0:duration=longest,apad=whole_dur={total},atrim=0:{total}[aout]", tracks.len()));
    parts.join(";")
}

/// libx264 인코더(rawvideo RGBA 파이프) + 소리 트랙 섞기(aac). 트랙이 없으면 무음 영상.
pub fn spawn_encoder(out: &str, w: u32, h: u32, fps: u32, audio: &[AudioInput], total: f64, q: &crate::settings::Quality) -> Result<Child> {
    let mut args: Vec<String> = ["-y", "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s"].iter().map(|s| s.to_string()).collect();
    args.extend([format!("{w}x{h}"), "-r".into(), fps.to_string(), "-i".into(), "-".into()]);
    for t in audio {
        args.extend(["-i".into(), t.path.clone()]);
    }
    if !audio.is_empty() {
        args.extend(["-filter_complex".into(), audio_filter(audio, total), "-map".into(), "0:v".into(), "-map".into(), "[aout]".into(), "-c:a".into(), "aac".into(), "-b:a".into(), "192k".into()]);
    }
    args.extend(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", &q.x264_preset, "-crf", &q.crf.to_string(), "-movflags", "+faststart", out].iter().map(|s| s.to_string()));
    Command::new("ffmpeg").args(&args).stdin(Stdio::piped()).spawn().context("ffmpeg 인코드 실행 실패")
}

/// 결과 검사: 코덱·해상도·fps·프레임 수·길이.
pub fn inspect(path: &str) -> Result<serde_json::Value> {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-count_frames", "-select_streams", "v:0", "-show_entries", "stream=codec_name,width,height,r_frame_rate,nb_read_frames,duration", "-of", "json", path])
        .output()?;
    if !out.status.success() {
        bail!("ffprobe 실패: {}", String::from_utf8_lossy(&out.stderr));
    }
    let mut v: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    let a = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "a", "-show_entries", "stream=codec_name,sample_rate,channels,duration", "-of", "json", path])
        .output()?;
    v["audio"] = serde_json::from_slice::<serde_json::Value>(&a.stdout).ok().and_then(|x| x.get("streams").cloned()).unwrap_or(serde_json::json!([]));
    Ok(v)
}

/// 서체 파일을 읽는다. woff2면 ttf로 풀어 준다(Remotion 쪽과 같은 서체 파일을 그대로 쓰려고).

use std::sync::OnceLock;

static CACHE_DIR: OnceLock<std::path::PathBuf> = OnceLock::new();

/// 서버가 뜰 때 캐시 폴더를 데이터 폴더 아래로 고정한다(한 번만).
pub fn set_cache_dir(dir: std::path::PathBuf) {
    let _ = CACHE_DIR.set(dir);
}

/// 내려받은 소재·풀어 둔 이미지를 두는 캐시 폴더 — `VIDEO_CACHE_DIR` > 서버가 정한 `<데이터>/cache` > `VIDEO_DATA_DIR/cache` > `$HOME/.cache/video-engine`(CLI 단독 실행의 옛 자리).
pub fn cache_dir() -> std::path::PathBuf {
    if let Ok(d) = std::env::var("VIDEO_CACHE_DIR") {
        if !d.is_empty() {
            return d.into();
        }
    }
    if let Some(d) = CACHE_DIR.get() {
        return d.clone();
    }
    if let Ok(d) = std::env::var("VIDEO_DATA_DIR") {
        if !d.is_empty() {
            return std::path::PathBuf::from(d).join("cache");
        }
    }
    std::path::PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join(".cache/video-engine")
}

/// 실행 파일 위치에서 올라가며 찾을 후보 폴더 — 설치본(`<exe>/assets`)과 소스 트리(`engine/target/release/video` → 저장소 루트) 둘 다 맞는다.
pub fn exe_roots() -> Vec<std::path::PathBuf> {
    let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf())) else { return vec![] };
    let mut v = vec![];
    let mut cur = Some(dir.as_path());
    for _ in 0..10 {
        let Some(c) = cur else { break };
        v.push(c.to_path_buf());
        cur = c.parent();
    }
    v
}

/// 소재·글꼴의 상대 경로를 실제 파일로 푼다 — 기준 폴더에 있으면 그것, 없으면 실행 파일 위치 기준(`assets/fonts/…` 같은 기본 자산)에서 찾는다.
/// 절대 경로·http 주소·못 찾은 경우는 기준 폴더 기준 그대로 돌려준다(없다는 오류는 부르는 쪽이 낸다).
pub fn locate(base: &std::path::Path, rel: &str) -> std::path::PathBuf {
    let direct = base.join(rel);
    if direct.exists() || std::path::Path::new(rel).is_absolute() {
        return direct;
    }
    for root in exe_roots() {
        let p = root.join(rel);
        if p.exists() {
            return p;
        }
    }
    direct
}

pub fn read_font(path: &std::path::Path) -> Result<Vec<u8>> {
    let b = std::fs::read(path)?;
    if woff2_patched::decode::is_woff2(&b) {
        let mut s: &[u8] = &b;
        return woff2_patched::decode::convert_woff2_to_ttf(&mut s).map_err(|e| anyhow::anyhow!("woff2 해석 실패: {e:?}"));
    }
    Ok(b)
}

/// 소재 경로를 실제 파일로 바꾼다. http(s) 주소면 캐시 폴더(`cache_dir`)에 한 번 받아 두고(ffmpeg 스트림 복사) 그 파일을 쓴다.
pub fn resolve_source(path: &str, base: &std::path::Path) -> Result<std::path::PathBuf> {
    if !(path.starts_with("http://") || path.starts_with("https://")) {
        return Ok(locate(base, path));
    }
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    let dir = cache_dir();
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(format!("{:016x}.mp4", h.finish()));
    if !file.exists() {
        let tmp = dir.join(format!("{:016x}.part.mp4", h.finish()));
        let st = Command::new("ffmpeg")
            .args(["-y", "-v", "error", "-i", path, "-c", "copy", &tmp.to_string_lossy()])
            .stdin(Stdio::null())
            .status()
            .context("ffmpeg 내려받기 실행 실패")?;
        if !st.success() {
            bail!("소재를 내려받지 못했다: {path}");
        }
        std::fs::rename(&tmp, &file)?;
    }
    Ok(file)
}

/// 이미지 소재를 PNG 파일로 돌려준다 — 로컬 PNG는 그대로, 그 밖(jpg·webp·원격 주소)은 ffmpeg가 한 장을 풀어 캐시 폴더(`cache_dir`)에 PNG로 둔다.
pub fn resolve_image(path: &str, base: &std::path::Path) -> Result<std::path::PathBuf> {
    let remote = path.starts_with("http://") || path.starts_with("https://");
    if !remote && path.to_ascii_lowercase().ends_with(".png") {
        return Ok(locate(base, path));
    }
    use std::hash::{Hash, Hasher};
    let mut input = if remote { path.to_string() } else { locate(base, path).to_string_lossy().to_string() };
    let mut h = std::collections::hash_map::DefaultHasher::new();
    input.hash(&mut h);
    let dir = cache_dir();
    std::fs::create_dir_all(&dir)?;
    let file = dir.join(format!("{:016x}.png", h.finish()));
    if !file.exists() {
        let tmp = dir.join(format!("{:016x}.part.png", h.finish()));
        // 정적 ffmpeg는 https를 직접 받다가 죽는 일이 있어(실측: segfault) 원격 주소는 curl로 먼저 받는다.
        let raw = dir.join(format!("{:016x}.part.img", h.finish()));
        if remote {
            let st = Command::new("curl").args(["-fsSL", "--max-time", "30", "-o"]).arg(&raw).arg("--").arg(path).stdin(Stdio::null()).status().context("curl 실행 실패")?;
            if !st.success() {
                let _ = std::fs::remove_file(&raw);
                bail!("이미지를 내려받지 못했다: {path}");
            }
            input = raw.to_string_lossy().to_string();
        }
        let st = Command::new("ffmpeg")
            .args(["-y", "-v", "error", "-i", &input, "-frames:v", "1", &tmp.to_string_lossy()])
            .stdin(Stdio::null())
            .status()
            .context("ffmpeg 이미지 풀기 실행 실패")?;
        let _ = std::fs::remove_file(&raw);
        if !st.success() {
            bail!("이미지를 가져오지 못했다: {path}");
        }
        std::fs::rename(&tmp, &file)?;
    }
    Ok(file)
}

/// 검은 프레임·멈춘 구간 탐지(ffmpeg `blackdetect`·`freezedetect`, 화면을 1/4로 줄여 읽는다). 구간은 `(시작초, 끝초)`.
/// 검은 구간: 0.3초 이상, 화소의 98%가 밝기 10% 이하. 멈춘 구간: 0.7초 이상, 프레임 사이 변화가 -60dB 이하.
pub fn detect_anomalies(path: &str, duration: f64) -> Result<(Vec<(f64, f64)>, Vec<(f64, f64)>)> {
    let out = Command::new("ffmpeg")
        .args(["-v", "info", "-nostats", "-i", path, "-an", "-vf", "scale=iw/4:-2,blackdetect=d=0.3:pix_th=0.10:pic_th=0.98,freezedetect=n=-60dB:d=0.7", "-f", "null", "-"])
        .stdin(Stdio::null())
        .output()
        .context("ffmpeg 탐지 실행 실패")?;
    if !out.status.success() {
        bail!("ffmpeg 탐지 실패: {}", String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or(""));
    }
    let log = String::from_utf8_lossy(&out.stderr);
    let num = |line: &str, key: &str| -> Option<f64> { line.split(key).nth(1)?.trim_start_matches(':').split_whitespace().next()?.parse().ok() };
    let (mut black, mut frozen) = (vec![], vec![]);
    let mut fstart: Option<f64> = None;
    for line in log.lines() {
        if line.contains("blackdetect") && line.contains("black_start") {
            if let (Some(a), Some(b)) = (num(line, "black_start:"), num(line, "black_end:")) {
                black.push((a, b));
            }
        } else if let Some(a) = line.split("freeze_start:").nth(1).and_then(|x| x.trim().parse::<f64>().ok()) {
            fstart = Some(a);
        } else if let Some(b) = line.split("freeze_end:").nth(1).and_then(|x| x.trim().parse::<f64>().ok()) {
            if let Some(a) = fstart.take() {
                frozen.push((a, b));
            }
        }
    }
    if let Some(a) = fstart {
        frozen.push((a, duration)); // 끝까지 멈춘 채 끝난 영상은 freeze_end가 안 찍힌다
    }
    Ok((black, frozen))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 캐시_폴더는_환경이_정한_곳을_따른다() {
        std::env::set_var("VIDEO_CACHE_DIR", "/tmp/video-cache-test");
        assert_eq!(cache_dir(), std::path::PathBuf::from("/tmp/video-cache-test"));
        std::env::remove_var("VIDEO_CACHE_DIR");
    }

    #[test]
    fn 기준_폴더에_없으면_실행_파일_위치에서_기본_글꼴을_찾는다() {
        let base = std::path::Path::new("/nonexistent-base");
        let p = locate(base, "assets/fonts/NotoSansKR-ksx1001.woff2");
        assert!(p.is_file(), "{}", p.display());
        // 없는 파일·절대 경로는 기준 폴더 기준 그대로.
        assert_eq!(locate(base, "nope/x.png"), base.join("nope/x.png"));
        assert_eq!(locate(base, "/abs/x.png"), std::path::PathBuf::from("/abs/x.png"));
    }
}
