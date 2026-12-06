//! CLI 통합 테스트 — 검증(정상·거절)·프레임 재현·소리 섞기·박자 해석. 소재는 ffmpeg로 즉석에서 만든다.
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_video")
}

fn font() -> String {
    format!("{}/../assets/fonts/NotoSansKR-ksx1001.woff2", env!("CARGO_MANIFEST_DIR"))
}

/// 테스트마다 따로 쓰는 임시 폴더와 시험 소재(영상+사인파 소리 4초).
fn workdir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("video-engine-test-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let st = Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=320x568:rate=30:duration=4", "-f", "lavfi", "-i", "sine=frequency=440:duration=4", "-shortest", "-pix_fmt", "yuv420p"])
        .arg(d.join("clip.mp4"))
        .status()
        .unwrap();
    assert!(st.success());
    d
}

fn doc(extra: Value, scenes: Value) -> Value {
    let mut d = json!({
        "version": 1, "fps": 30, "width": 320, "height": 568,
        "theme": {"font": {"display": font()}},
        "sources": {"clip": {"kind": "video", "path": "clip.mp4"}},
        "scenes": scenes
    });
    for (k, v) in extra.as_object().unwrap() {
        d[k] = v.clone();
    }
    d
}

fn text_scene(id: &str, end: Value, value: &str) -> Value {
    let mut s = json!({
        "id": id,
        "background": {"clip": {"source": "clip", "in": 0, "sync": true}},
        "elements": [{"id": "t", "kind": "text", "value": value, "box": {"x": 10, "y": 200, "w": 300, "h": 120},
            "style": {"font": "display", "size": 40, "color": "#ffffff", "align": "center"}}]
    });
    for (k, v) in end.as_object().unwrap() {
        s[k] = v.clone();
    }
    s
}

fn run(dir: &Path, args: &[&str]) -> (i32, Value, String) {
    let o = Command::new(bin()).args(args).current_dir(dir).output().unwrap();
    let out = String::from_utf8_lossy(&o.stdout).to_string();
    let v = serde_json::from_str(out.lines().last().unwrap_or("null")).unwrap_or(Value::Null);
    (o.status.code().unwrap_or(-1), v, String::from_utf8_lossy(&o.stderr).to_string())
}

fn write(dir: &Path, name: &str, v: &Value) -> String {
    let p = dir.join(name);
    std::fs::write(&p, serde_json::to_string_pretty(v).unwrap()).unwrap();
    p.to_string_lossy().to_string()
}

fn problems(v: &Value) -> String {
    v["problems"].to_string()
}

#[test]
fn valid_doc_passes_and_counts_frames() {
    let d = workdir("valid");
    let p = write(&d, "a.json", &doc(json!({}), json!([text_scene("a", json!({"seconds": 1.0}), "안녕하세요"), text_scene("b", json!({"seconds": 0.5}), "ok")])));
    let (code, v, _) = run(&d, &["validate", &p]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["frames"], 45);
}

#[test]
fn bad_docs_are_rejected_with_all_problems() {
    let d = workdir("bad");
    let mut s = text_scene("a", json!({"seconds": 1.0}), "한글 𠀀");
    s["elements"][0]["box"] = json!({"x": 300, "y": 0, "w": 100, "h": 50});
    s["background"]["clip"]["source"] = json!("nope");
    let p = write(&d, "bad.json", &doc(json!({}), json!([s])));
    let (code, v, _) = run(&d, &["validate", &p]);
    assert_eq!(code, 2);
    let t = problems(&v);
    assert!(t.contains("sources에 없다") && t.contains("박스가 화면 밖") && t.contains("글리프"), "{t}");
}

#[test]
fn frame_is_reproducible() {
    let d = workdir("frame");
    let p = write(&d, "a.json", &doc(json!({}), json!([text_scene("a", json!({"seconds": 1.0}), "재현")])));
    let (a, b) = (d.join("a.png"), d.join("b.png"));
    for out in [&a, &b] {
        let (code, _, _) = run(&d, &["frame", &p, "--at", "0.5", "-o", &out.to_string_lossy()]);
        assert_eq!(code, 0);
    }
    assert_eq!(std::fs::read(a).unwrap(), std::fs::read(b).unwrap());
}

#[test]
fn render_mixes_audio_and_cuts_land_on_manual_beats() {
    let d = workdir("audio");
    let audio = json!([{"source": "clip", "in": 0, "at": 0, "fadeIn": 0.1, "fadeOut": 0.2, "out": 3.0}]);
    let beats = json!({"track": 0, "mode": "grid", "times": [0.5, 1.0, 1.5, 2.0, 2.5, 3.0]});
    let scenes = json!([text_scene("a", json!({"untilBeat": 2}), "하나"), text_scene("b", json!({"untilBeat": 5}), "둘")]);
    let p = write(&d, "a.json", &doc(json!({"audio": audio, "beats": beats}), scenes));
    let out = d.join("o.mp4").to_string_lossy().to_string();
    let (code, v, err) = run(&d, &["render", &p, "-o", &out]);
    assert_eq!(code, 0, "{v} {err}");
    // 사인파는 박자가 없으므로 문서가 적은 시각(manual)으로 떨어진다. 컷 시각 = 박자 시각(프레임 반올림 안).
    assert_eq!(v["beats"]["source"], "manual");
    for c in v["beats"]["cuts"].as_array().unwrap() {
        assert!(c["diffMs"].as_f64().unwrap().abs() <= 1000.0 / 30.0 / 2.0 + 1e-6, "{c}");
    }
    let (_, ins, _) = run(&d, &["inspect", &out]);
    assert_eq!(ins["audio"][0]["codec_name"], "aac", "{ins}");
    assert_eq!(ins["streams"][0]["nb_read_frames"], "90");
}

#[test]
fn beat_refs_without_beats_fall_to_a_clear_problem() {
    let d = workdir("nobeat");
    let scenes = json!([text_scene("a", json!({"untilBeat": 2}), "x")]);
    let p = write(&d, "a.json", &doc(json!({"audio": [{"source": "clip"}]}), scenes));
    let (code, v, _) = run(&d, &["validate", &p]);
    assert_eq!(code, 2);
    assert!(problems(&v).contains("beats.times"), "{v}");
}

#[test]
fn audio_track_needs_an_audio_stream() {
    let d = workdir("noaudio");
    let st = Command::new("ffmpeg")
        .args(["-y", "-v", "error", "-f", "lavfi", "-i", "testsrc2=size=320x568:rate=30:duration=2", "-pix_fmt", "yuv420p"])
        .arg(d.join("silent.mp4"))
        .status()
        .unwrap();
    assert!(st.success());
    let mut dd = doc(json!({"audio": [{"source": "s"}]}), json!([text_scene("a", json!({"seconds": 1.0}), "x")]));
    dd["sources"]["s"] = json!({"kind": "video", "path": "silent.mp4"});
    let p = write(&d, "a.json", &dd);
    let (code, v, _) = run(&d, &["validate", &p]);
    assert_eq!(code, 2);
    assert!(problems(&v).contains("오디오 스트림이 없다"), "{v}");
}
