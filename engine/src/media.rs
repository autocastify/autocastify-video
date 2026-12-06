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

/// libx264 인코더(rawvideo RGBA 파이프). 소리 없음 — 첫 판은 영상만.
pub fn spawn_encoder(out: &str, w: u32, h: u32, fps: u32) -> Result<Child> {
    Command::new("ffmpeg")
        .args([
            "-y", "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", &format!("{w}x{h}"), "-r", &fps.to_string(), "-i", "-", "-c:v", "libx264",
            "-pix_fmt", "yuv420p", "-preset", "veryfast", "-crf", "16", "-movflags", "+faststart", out,
        ])
        .stdin(Stdio::piped())
        .spawn()
        .context("ffmpeg 인코드 실행 실패")
}

/// 결과 검사: 코덱·해상도·fps·프레임 수·길이.
pub fn inspect(path: &str) -> Result<serde_json::Value> {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-count_frames", "-select_streams", "v:0", "-show_entries", "stream=codec_name,width,height,r_frame_rate,nb_read_frames,duration", "-of", "json", path])
        .output()?;
    if !out.status.success() {
        bail!("ffprobe 실패: {}", String::from_utf8_lossy(&out.stderr));
    }
    Ok(serde_json::from_slice(&out.stdout)?)
}

/// 서체 파일을 읽는다. woff2면 ttf로 풀어 준다(Remotion 쪽과 같은 서체 파일을 그대로 쓰려고).
pub fn read_font(path: &std::path::Path) -> Result<Vec<u8>> {
    let b = std::fs::read(path)?;
    if woff2_patched::decode::is_woff2(&b) {
        let mut s: &[u8] = &b;
        return woff2_patched::decode::convert_woff2_to_ttf(&mut s).map_err(|e| anyhow::anyhow!("woff2 해석 실패: {e:?}"));
    }
    Ok(b)
}

/// 소재 경로를 실제 파일로 바꾼다. http(s) 주소면 `~/.cache/video-engine/`에 한 번 받아 두고(ffmpeg 스트림 복사) 그 파일을 쓴다.
pub fn resolve_source(path: &str, base: &std::path::Path) -> Result<std::path::PathBuf> {
    if !(path.starts_with("http://") || path.starts_with("https://")) {
        return Ok(base.join(path));
    }
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    path.hash(&mut h);
    let dir = std::path::PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into())).join(".cache/video-engine");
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
