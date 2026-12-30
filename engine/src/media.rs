//! ffmpeg/ffprobe 입출력 — 디코드(rawvideo 파이프)·인코드·검사.
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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

/// 인코드 장치 — CPU(libx264, `PATH`의 첫 ffmpeg) 또는 NVENC가 실제로 되는 ffmpeg.
#[derive(Debug, Clone, PartialEq)]
pub enum Device {
    Cpu,
    Gpu(PathBuf),
}

impl Device {
    /// 결과에 남기는 (장치, 인코더) 이름.
    pub fn names(&self) -> (&'static str, &'static str) {
        match self {
            Device::Cpu => ("cpu", "libx264"),
            Device::Gpu(_) => ("gpu", "h264_nvenc"),
        }
    }
}

/// 재기 한 번의 제한 시간 — 넘으면 「안 된다」.
const PROBE_TIMEOUT: Duration = Duration::from_secs(20);
const PROBE_FRAMES: u32 = 5;

/// 이 프로세스가 쓸 인코드 장치. 처음 한 번만 정하고 기억한다(재는 중에 부르면 기다린다).
/// `VIDEO_DEVICE_FILE`이 있으면 앞 프로세스가 거기 남긴 결과를 먼저 쓴다.
/// `VIDEO_FORCE_CPU=1`(시험·계측용)이면 재지 않고 그 파일도 읽거나 쓰지 않는다.
pub fn device() -> Device {
    static DEVICE: OnceLock<Device> = OnceLock::new();
    DEVICE
        .get_or_init(|| {
            if std::env::var("VIDEO_FORCE_CPU").is_ok_and(|v| v == "1") {
                return Device::Cpu;
            }
            let list = candidates(std::env::var_os("PATH"));
            match device_file() {
                Some(file) => remembered(&file, list, SystemTime::now(), nvenc_works),
                None => first_working(list, nvenc_works),
            }
        })
        .clone()
}

/// 남긴 결과를 지운다 — 고른 GPU가 도중에 죽었을 때. 다음 프로세스가 다시 잰다.
pub fn forget_device() {
    if std::env::var("VIDEO_FORCE_CPU").is_ok_and(|v| v == "1") {
        return;
    }
    if let Some(file) = device_file() {
        let _ = std::fs::remove_file(file);
    }
}

fn device_file() -> Option<PathBuf> {
    std::env::var_os("VIDEO_DEVICE_FILE").filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// 남긴 결과를 믿는 기간 — 드라이버가 나중에 살아난 기계를 다시 알아보려는 값.
const DEVICE_FILE_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// 재 본 후보 하나 — 셋 중 하나라도 달라지면 다시 잰다.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Candidate {
    path: PathBuf,
    size: u64,
    modified: u128,
}

/// `VIDEO_DEVICE_FILE`의 내용. `gpu`가 없으면 「안 된다」다.
#[derive(Serialize, Deserialize)]
struct Remembered {
    probed_at: u64,
    candidates: Vec<Candidate>,
    gpu: Option<PathBuf>,
}

fn stamp(ffmpeg: &Path) -> Option<Candidate> {
    let path = std::fs::canonicalize(ffmpeg).ok()?;
    let meta = std::fs::metadata(&path).ok()?;
    let modified = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos();
    Some(Candidate { path, size: meta.len(), modified })
}

/// 남긴 결과가 유효하면 그것을, 아니면 재어서 남기고 돌려준다. 읽기·쓰기가 실패해도 잰 결과는 그대로 쓴다.
fn remembered(file: &Path, list: Vec<PathBuf>, now: SystemTime, works: impl Fn(&Path) -> bool) -> Device {
    let stamps: Vec<Candidate> = list.iter().filter_map(|f| stamp(f)).collect();
    let now = now.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let saved = std::fs::read(file).ok().and_then(|b| serde_json::from_slice::<Remembered>(&b).ok());
    // 시계가 뒤로 가 잰 때가 앞날이면 믿지 않는다.
    if let Some(r) = saved.filter(|r| r.candidates == stamps && now.checked_sub(r.probed_at).is_some_and(|age| age < DEVICE_FILE_TTL.as_secs())) {
        match r.gpu {
            None => return Device::Cpu,
            Some(gpu) if list.contains(&gpu) => return Device::Gpu(gpu),
            Some(_) => {}
        }
    }
    let device = first_working(list, works);
    let gpu = match &device {
        Device::Gpu(path) => Some(path.clone()),
        Device::Cpu => None,
    };
    let _ = save(file, &Remembered { probed_at: now, candidates: stamps, gpu });
    device
}

/// 임시 파일에 쓰고 이름을 바꾼다 — 다른 프로세스가 반만 쓴 것을 읽지 않는다.
fn save(file: &Path, r: &Remembered) -> Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let written = std::fs::write(&tmp, serde_json::to_vec(r)?).and_then(|()| std::fs::rename(&tmp, file));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    Ok(written?)
}

/// 서버가 뜰 때 뒤에서 재어 둔다.
pub fn warm_device() {
    std::thread::spawn(device);
}

/// 재 볼 ffmpeg — `PATH`의 순서대로, 그다음 `/usr/bin/ffmpeg`. 같은 파일은 한 번만.
fn candidates(path: Option<std::ffi::OsString>) -> Vec<PathBuf> {
    let dirs = path.map(|p| std::env::split_paths(&p).collect::<Vec<_>>()).unwrap_or_default();
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for f in dirs.into_iter().map(|d| d.join("ffmpeg")).chain([PathBuf::from("/usr/bin/ffmpeg")]) {
        let Ok(real) = std::fs::canonicalize(&f) else { continue };
        if !seen.contains(&real) {
            seen.push(real);
            out.push(f);
        }
    }
    out
}

fn first_working(list: Vec<PathBuf>, works: impl Fn(&Path) -> bool) -> Device {
    list.into_iter().find(|f| works(f)).map_or(Device::Cpu, Device::Gpu)
}

/// 검지 않은 1080x1920 프레임 몇 장을 실제로 `h264_nvenc`로 인코드해, 종료 코드 0이고 프레임 수가 맞아야 「된다」.
fn nvenc_works(ffmpeg: &Path) -> bool {
    let out = std::env::temp_dir().join(format!("video-nvenc-probe-{}.mp4", std::process::id()));
    let child = Command::new(ffmpeg)
        .args(["-y", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=1080x1920:rate=30", "-frames:v", &PROBE_FRAMES.to_string(), "-c:v", "h264_nvenc", "-pix_fmt", "yuv420p"])
        .arg(&out)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return false };
    let t0 = Instant::now();
    let ok = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st.success(),
            Ok(None) if t0.elapsed() < PROBE_TIMEOUT => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    let ok = ok
        && Command::new("ffprobe")
            .args(["-v", "error", "-count_frames", "-select_streams", "v:0", "-show_entries", "stream=nb_read_frames", "-of", "csv=p=0"])
            .arg(&out)
            .output()
            .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == PROBE_FRAMES.to_string());
    let _ = std::fs::remove_file(&out);
    ok
}

/// 인코더 프로세스(rawvideo RGBA 파이프). 실패하면 ffmpeg가 남긴 까닭을 오류에 싣는다.
pub struct Encoder {
    child: Child,
    stdin: Option<ChildStdin>,
    stderr: Option<std::thread::JoinHandle<String>>,
}

impl Encoder {
    pub fn write(&mut self, frame: &[u8]) -> Result<()> {
        let Some(si) = self.stdin.as_mut() else { bail!("ffmpeg 인코드 파이프가 닫혔다") };
        match si.write_all(frame) {
            Ok(()) => Ok(()),
            Err(e) => Err(self.failure(Some(e.to_string()))),
        }
    }

    /// 파이프를 닫고 마감을 기다린다.
    pub fn finish(&mut self) -> Result<()> {
        self.stdin = None;
        if self.child.wait()?.success() {
            Ok(())
        } else {
            Err(self.failure(None))
        }
    }

    fn failure(&mut self, write_error: Option<String>) -> anyhow::Error {
        self.stdin = None;
        let status = self.child.wait().map(|s| s.to_string()).unwrap_or_else(|e| e.to_string());
        let log = self.stderr.take().and_then(|h| h.join().ok()).unwrap_or_default();
        let lines: Vec<&str> = log.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        let why = if lines.is_empty() { write_error.unwrap_or_default() } else { lines[lines.len().saturating_sub(3)..].join(" / ") };
        anyhow::anyhow!("ffmpeg 인코드가 실패했다({status}) {why}")
    }
}

impl Drop for Encoder {
    /// 마감하지 않고 버리면(취소·그리기 오류) 프로세스를 끝낸다.
    fn drop(&mut self) {
        if self.stdin.take().is_some() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// 인코더를 띄운다 — 소리 트랙 섞기(aac). 트랙이 없으면 무음 영상.
#[allow(clippy::too_many_arguments)]
pub fn spawn_encoder(device: &Device, out: &str, w: u32, h: u32, fps: u32, audio: &[AudioInput], total: f64, q: &crate::settings::Quality) -> Result<Encoder> {
    let mut args: Vec<String> = ["-y", "-v", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s"].iter().map(|s| s.to_string()).collect();
    args.extend([format!("{w}x{h}"), "-r".into(), fps.to_string(), "-i".into(), "-".into()]);
    for t in audio {
        args.extend(["-i".into(), t.path.clone()]);
    }
    if !audio.is_empty() {
        args.extend(["-filter_complex".into(), audio_filter(audio, total), "-map".into(), "0:v".into(), "-map".into(), "[aout]".into(), "-c:a".into(), "aac".into(), "-b:a".into(), "192k".into()]);
    }
    let program = match device {
        Device::Cpu => {
            args.extend(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", &q.x264_preset, "-crf", &q.crf.to_string()].map(String::from));
            Path::new("ffmpeg")
        }
        Device::Gpu(path) => {
            args.extend(["-c:v", "h264_nvenc", "-pix_fmt", "yuv420p", "-preset", q.nvenc_preset(), "-tune", "hq", "-rc", "vbr", "-cq", &q.nvenc_cq().to_string(), "-b:v", "0"].map(String::from));
            path.as_path()
        }
    };
    args.extend(["-movflags", "+faststart", out].map(String::from));
    let mut child = Command::new(program).args(&args).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().context("ffmpeg 인코드 실행 실패")?;
    let mut err = child.stderr.take().unwrap();
    // 파이프가 차서 ffmpeg가 멈추지 않게 따로 읽는다.
    let stderr = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = err.read_to_end(&mut b);
        String::from_utf8_lossy(&b).into_owned()
    });
    Ok(Encoder { stdin: child.stdin.take(), child, stderr: Some(stderr) })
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
            .stdout(Stdio::null())
            .status()
            .context("ffmpeg 내려받기 실행 실패")?;
        if !st.success() {
            bail!("소재를 내려받지 못했다: {path}");
        }
        std::fs::rename(&tmp, &file)?;
    }
    Ok(file)
}

/// 내용 앞머리가 PNG인가 — 해시 이름 파일처럼 확장자가 없을 수 있다.
fn is_png(path: &Path) -> bool {
    let mut head = [0u8; 8];
    std::fs::File::open(path).and_then(|mut f| f.read_exact(&mut head)).is_ok() && head == *b"\x89PNG\r\n\x1a\n"
}

/// 이미지 소재를 PNG 파일로 돌려준다 — 로컬 PNG는 그대로, 그 밖(jpg·webp·원격 주소)은 ffmpeg가 한 장을 풀어 캐시 폴더(`cache_dir`)에 PNG로 둔다.
pub fn resolve_image(path: &str, base: &std::path::Path) -> Result<std::path::PathBuf> {
    let remote = path.starts_with("http://") || path.starts_with("https://");
    if !remote {
        let file = locate(base, path);
        if is_png(&file) {
            return Ok(file);
        }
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
            let st = Command::new("curl").args(["-fsSL", "--max-time", "30", "-o"]).arg(&raw).arg("--").arg(path).stdin(Stdio::null()).stdout(Stdio::null()).status().context("curl 실행 실패")?;
            if !st.success() {
                let _ = std::fs::remove_file(&raw);
                bail!("이미지를 내려받지 못했다: {path}");
            }
            input = raw.to_string_lossy().to_string();
        }
        let st = Command::new("ffmpeg")
            .args(["-y", "-v", "error", "-i", &input, "-frames:v", "1", &tmp.to_string_lossy()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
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
    fn 처음_되는_ffmpeg를_고르고_없으면_cpu다() {
        let list = vec![PathBuf::from("/a/ffmpeg"), PathBuf::from("/b/ffmpeg")];
        assert_eq!(first_working(list.clone(), |f| f.starts_with("/b")), Device::Gpu("/b/ffmpeg".into()));
        assert_eq!(first_working(list, |_| false), Device::Cpu);
    }

    #[test]
    fn 실행할_수_없는_ffmpeg는_안_되는_것이다() {
        assert!(!nvenc_works(Path::new("/nonexistent/ffmpeg")));
        assert!(!nvenc_works(Path::new("/bin/false")));
        // 0으로 끝나도 프레임이 없으면 안 된다.
        assert!(!nvenc_works(Path::new("/bin/true")));
    }

    #[test]
    fn 남긴_결과는_후보가_바뀌거나_하루가_지나거나_깨지면_다시_잰다() {
        let dir = std::env::temp_dir().join(format!("video-device-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ffmpeg = dir.join("ffmpeg");
        std::fs::write(&ffmpeg, "a").unwrap();
        let file = dir.join("state/device.json");
        let t0 = SystemTime::now();
        let probes = std::cell::Cell::new(0);
        let run = |now: SystemTime, ok: bool| {
            remembered(&file, vec![ffmpeg.clone()], now, |_| {
                probes.set(probes.get() + 1);
                ok
            })
        };
        let gpu = Device::Gpu(ffmpeg.clone());

        // 「안 된다」도 남는다.
        assert_eq!(run(t0, false), Device::Cpu);
        assert_eq!(run(t0, true), Device::Cpu);
        assert_eq!(probes.get(), 1);

        // 24시간이 지나면 다시 잰다.
        let day = Duration::from_secs(24 * 60 * 60);
        assert_eq!(run(t0 + day - Duration::from_secs(2), true), Device::Cpu);
        assert_eq!(run(t0 + day, true), gpu);
        assert_eq!(run(t0 + day, false), gpu);
        assert_eq!(probes.get(), 2);

        // 후보 ffmpeg가 바뀌면 다시 잰다.
        std::fs::write(&ffmpeg, "바뀐 것").unwrap();
        assert_eq!(run(t0 + day, false), Device::Cpu);
        assert_eq!(probes.get(), 3);

        // 깨진 파일은 다시 재고 고쳐 쓴다.
        std::fs::write(&file, "{깨짐").unwrap();
        assert_eq!(run(t0 + day, true), gpu);
        assert_eq!(run(t0 + day, false), gpu);
        assert_eq!(probes.get(), 4);

        // 쓸 수 없는 경로(부모가 파일)여도 잰 결과를 낸다.
        assert_eq!(remembered(&ffmpeg.join("device.json"), vec![ffmpeg.clone()], t0, |_| true), gpu);
        let _ = std::fs::remove_dir_all(&dir);
    }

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
