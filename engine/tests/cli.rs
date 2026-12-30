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

/// 프레임 PNG 한 장을 뽑아 (x,y) 한 픽셀의 RGB를 돌려준다.
fn pixel(png: &Path, x: u32, y: u32) -> (u8, u8, u8) {
    let o = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(png).args(["-vf", &format!("crop=1:1:{x}:{y}"), "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]).output().unwrap();
    (o.stdout[0], o.stdout[1], o.stdout[2])
}

/// 같은 문서로 같은 시각 프레임을 두 번 뽑아 바이트가 같은지 확인하고 PNG 경로를 돌려준다(프레임 해시 재현).
fn frame_twice(d: &Path, doc: &Value, name: &str, at: &str) -> PathBuf {
    let p = write(d, &format!("{name}.json"), doc);
    let (a, b) = (d.join(format!("{name}-a.png")), d.join(format!("{name}-b.png")));
    for out in [&a, &b] {
        let (code, v, err) = run(d, &["frame", &p, "--at", at, "-o", &out.to_string_lossy()]);
        assert_eq!(code, 0, "{name}: {v} {err}");
    }
    assert_eq!(std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap(), "{name}: 같은 프레임이어야 한다");
    a
}

fn near(c: (u8, u8, u8), want: (u8, u8, u8), tol: i32) -> bool {
    (c.0 as i32 - want.0 as i32).abs() <= tol && (c.1 as i32 - want.1 as i32).abs() <= tol && (c.2 as i32 - want.2 as i32).abs() <= tol
}

fn plain_scene(id: &str, bg: &str, transition: Value) -> Value {
    let mut s = json!({"id": id, "seconds": 1.0, "background": {"color": bg}});
    if !transition.is_null() {
        s["transition"] = transition;
    }
    s
}

#[test]
fn new_transitions_reproduce_and_show_expected_pixels() {
    let d = workdir("trans");
    // 빨강 1초 → 파랑 1초, 전환 0.5초(15프레임). 1.2333초는 전환 8번째 프레임(진행 0.5).
    let case = |name: &str, tr: Value, at: &str| {
        let doc = doc(json!({}), json!([plain_scene("a", "#ff0000", Value::Null), plain_scene("b", "#0000ff", tr)]));
        let f = frame_twice(&d, &doc, name, at);
        (pixel(&f, 10, 10), pixel(&f, 310, 10), pixel(&f, 10, 560), pixel(&f, 160, 284))
    };
    let (red, blue) = ((255, 0, 0), (0, 0, 255));
    let (tl, tr_, _, _) = case("wipe-left", json!({"kind": "wipe", "seconds": 0.5}), "1.2333");
    assert!(near(tl, red, 3) && near(tr_, blue, 3), "wipe left: {tl:?} {tr_:?}");
    let (tl, tr_, _, _) = case("wipe-right", json!({"kind": "wipe", "seconds": 0.5, "direction": "right"}), "1.2333");
    assert!(near(tl, blue, 3) && near(tr_, red, 3), "wipe right: {tl:?} {tr_:?}");
    let (tl, _, bl, _) = case("slide-up", json!({"kind": "slide", "seconds": 0.5, "direction": "up"}), "1.2333");
    assert!(near(tl, red, 3) && near(bl, blue, 3), "slide up: {tl:?} {bl:?}");
    let (tl, tr_, _, _) = case("slide-left", json!({"kind": "slide", "seconds": 0.5}), "1.2333");
    assert!(near(tl, red, 3) && near(tr_, blue, 3), "slide left: {tl:?} {tr_:?}");
    let (_, _, _, c) = case("dip", json!({"kind": "dip", "seconds": 0.5}), "1.2333");
    assert!(near(c, (0, 0, 0), 3), "dip black: {c:?}");
    let (_, _, _, c) = case("dip-white", json!({"kind": "dip", "seconds": 0.5, "color": "#ffffff"}), "1.2333");
    assert!(near(c, (255, 255, 255), 3), "dip white: {c:?}");
    let (_, _, _, c) = case("zoom", json!({"kind": "zoom", "seconds": 0.5}), "1.2333");
    assert!(c.0 > 60 && c.2 > 60, "zoom은 두 장면이 섞인다: {c:?}");
    // 번쩍임: 첫 프레임에 초록이 짙게 얹히고 세기를 0.2로 낮추면 파랑이 남는다.
    let (_, _, _, c) = case("flash-green", json!({"kind": "flash", "seconds": 0.5, "color": "#00ff00", "intensity": 1.0}), "1.0");
    assert!(c.1 > 200, "flash green: {c:?}");
    let (_, _, _, c) = case("flash-weak", json!({"kind": "flash", "seconds": 0.5, "intensity": 0.2}), "1.0");
    assert!(c.2 > 200 && c.0 < 80, "약한 flash는 새 장면이 보인다: {c:?}");
    // 지나간 뒤(전환 끝)에는 새 장면 그대로
    let (_, _, _, c) = case("wipe-done", json!({"kind": "wipe", "seconds": 0.5}), "1.7");
    assert!(near(c, blue, 3), "{c:?}");
}

#[test]
fn shapes_images_flash_effect_and_wipe_in_text_reproduce() {
    let d = workdir("elems");
    // 반투명 마젠타 PNG(64x64)
    let st = Command::new("ffmpeg").args(["-y", "-v", "error", "-f", "lavfi", "-i", "color=c=#ff00ff@0.5:s=64x64,format=rgba", "-frames:v", "1"]).arg(d.join("logo.png")).status().unwrap();
    assert!(st.success());
    let els = json!([
        {"id": "r", "kind": "shape", "shape": {"type": "rect", "fill": "#00ff00"}, "box": {"x": 20, "y": 20, "w": 100, "h": 100}},
        {"id": "rr", "kind": "shape", "shape": {"type": "rrect", "radius": 40, "fill": "#00ff00"}, "box": {"x": 140, "y": 20, "w": 100, "h": 100}},
        {"id": "g", "kind": "shape", "shape": {"type": "rect", "gradient": {"from": "#ff0000", "to": "#00ff00", "angle": 0}}, "box": {"x": 20, "y": 150, "w": 280, "h": 60}},
        {"id": "ln", "kind": "shape", "shape": {"type": "line"}, "style": {"stroke": {"color": "#ffffff", "width": 8}}, "box": {"x": 20, "y": 250, "w": 280, "h": 100}},
        {"id": "im", "kind": "image", "source": "logo", "box": {"x": 20, "y": 400, "w": 100, "h": 100}},
        {"id": "imc", "kind": "image", "source": "logo", "fit": "cover", "box": {"x": 160, "y": 400, "w": 140, "h": 60}},
        {"id": "wt", "kind": "text", "value": "가림막", "box": {"x": 10, "y": 500, "w": 300, "h": 60},
            "style": {"font": "display", "size": 40, "color": "#ffffff", "align": "center"}, "motion": {"preset": "wipe-in", "duration": 0.5}}
    ]);
    let mut s = plain_scene("a", "#000000", Value::Null);
    s["elements"] = els;
    s["effects"] = json!([{"kind": "flash", "atSeconds": 0.5, "frames": 6, "color": "#ff0000", "intensity": 1.0}]);
    let dc = doc(json!({"sources": {"clip": {"kind": "video", "path": "clip.mp4"}, "logo": {"kind": "image", "path": "logo.png"}}}), json!([s]));
    let (code, v, _) = run(&d, &["validate", &write(&d, "v.json", &dc)]);
    assert_eq!(code, 0, "{v}");
    let late = frame_twice(&d, &dc, "late", "0.9");
    assert!(near(pixel(&late, 70, 70), (0, 255, 0), 3), "rect");
    assert!(near(pixel(&late, 141, 21), (0, 0, 0), 3), "둥근 모서리 바깥은 배경");
    assert!(near(pixel(&late, 190, 70), (0, 255, 0), 3), "rrect 중앙");
    let (gl, gr) = (pixel(&late, 22, 180), pixel(&late, 297, 180));
    assert!(gl.0 > 230 && gl.1 < 25 && gr.1 > 230 && gr.0 < 25, "gradient {gl:?} {gr:?}");
    assert!(near(pixel(&late, 160, 300), (255, 255, 255), 3), "line");
    let im = pixel(&late, 70, 450);
    assert!((100..160).contains(&(im.0 as i32)) && im.1 < 10 && (100..160).contains(&(im.2 as i32)), "반투명 PNG가 검정 위에 섞인다 {im:?}");
    assert!(pixel(&late, 230, 430).0 > 100, "cover는 박스를 채운다");
    assert!(near(pixel(&late, 230, 480), (0, 0, 0), 3), "cover는 박스 밖으로 안 나간다");
    // 번쩍임: 0.5초 첫 프레임(15)에 빨강이 짙고 끝나면(0.9초) 걷혔다
    let fl = frame_twice(&d, &dc, "flash", "0.5");
    assert!(pixel(&fl, 300, 140).0 > 200, "flash red");
    // 가림막 글자: 시작 직후엔 가려져 있고 끝나면 보인다
    let early = frame_twice(&d, &dc, "early", "0.0");
    let text_lit = |f: &Path| {
        let o = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(f).args(["-vf", "crop=300:40:10:510", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]).output().unwrap();
        o.stdout.chunks(3).filter(|c| c[0] > 200).count()
    };
    assert_eq!(text_lit(&early), 0, "첫 프레임은 가림막으로 가려진다");
    assert!(text_lit(&late) > 50, "끝나면 글자가 보인다");
}

#[test]
fn bad_shapes_images_and_transitions_are_rejected() {
    let d = workdir("badelem");
    let mut s = plain_scene("a", "#000000", Value::Null);
    s["elements"] = json!([
        {"id": "i", "kind": "image", "source": "nope", "box": {"x": 0, "y": 0, "w": 10, "h": 10}},
        {"id": "s", "kind": "shape", "box": {"x": 0, "y": 0, "w": 10, "h": 10}},
        {"id": "l", "kind": "shape", "shape": {"type": "line"}, "box": {"x": 0, "y": 0, "w": 10, "h": 10}},
        {"id": "c", "kind": "shape", "shape": {"type": "rect", "fill": "#zzzzzz"}, "box": {"x": 0, "y": 0, "w": 10, "h": 10}}
    ]);
    let b = plain_scene("b", "#000000", json!({"kind": "wipe", "seconds": 0.2, "direction": "sideways", "color": "#ffffff"}));
    let p = write(&d, "bad.json", &doc(json!({}), json!([s, b])));
    let (code, v, _) = run(&d, &["validate", &p]);
    assert_eq!(code, 2);
    let t = problems(&v);
    for want in ["image 소재", "shape {type", "style.stroke", "색을 풀 수 없다", "left|right|up|down", "flash·dip에만"] {
        assert!(t.contains(want), "{want} 없음: {t}");
    }
}

#[test]
fn on_beat_and_from_beat_together_wait_once() {
    let d = workdir("onbeat");
    let mut s = plain_scene("a", "#000000", Value::Null);
    s["elements"] = json!([{"id": "t", "kind": "text", "value": "박자", "box": {"x": 10, "y": 200, "w": 300, "h": 100},
        "style": {"font": "display", "size": 60, "color": "#ffffff", "align": "center"},
        "motion": {"preset": "fade", "duration": 0.2, "onBeat": 2}, "visible": {"fromBeat": 2}}]);
    let beats = json!({"track": 0, "mode": "grid", "times": [0.2, 0.4, 0.5, 0.8]});
    let dc = doc(json!({"beats": beats, "audio": [{"source": "clip", "in": 0, "at": 0, "out": 1.0}]}), json!([s]));
    // 박자 2번 = 0.5초에 등장해 0.2초 안에 다 나타난다 — 0.8초에는 보여야 한다(지연이 두 번 더해지면 1.0초에야 시작한다).
    let f = frame_twice(&d, &dc, "ob", "0.8");
    let o = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&f).args(["-vf", "crop=300:100:10:200", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]).output().unwrap();
    assert!(o.stdout.chunks(3).filter(|c| c[0] > 200).count() > 100);
}

#[test]
fn element_positions_follow_motion_and_text_width() {
    let d = workdir("pos");
    let mut s = plain_scene("a", "#000000", Value::Null);
    s["elements"] = json!([
        {"id": "t", "kind": "text", "value": "움직이는 글", "box": {"x": 10, "y": 100, "w": 300, "h": 100},
            "style": {"font": "display", "size": 40, "color": "#ffffff"}, "motion": {"preset": "slide-left", "duration": 1.0}},
        {"id": "r", "kind": "shape", "shape": {"type": "rect", "fill": "#ffffff"}, "box": {"x": 40, "y": 300, "w": 200, "h": 100},
            "motion": {"preset": "scale-in", "duration": 0.5}},
        {"id": "late", "kind": "text", "value": "나중", "box": {"x": 10, "y": 450, "w": 300, "h": 80},
            "style": {"font": "display", "size": 40, "color": "#ffffff"}, "motion": {"preset": "fade", "delay": 0.8, "duration": 0.2}}
    ]);
    let dc = doc(json!({}), json!([s]));
    let p = write(&d, "pos.json", &dc);
    let png = d.join("pos.png");
    let (code, v, err) = run(&d, &["frame", &p, "--at", "0.1667", "-o", &png.to_string_lossy()]);
    assert_eq!(code, 0, "{v} {err}");
    let el = |id: &str| v["elements"].as_array().unwrap().iter().find(|e| e["element"] == id).cloned().unwrap();
    let f = |e: &Value, k: &str| e[k].as_f64().unwrap();
    // 글자: box는 원값 그대로, 그려진 자리는 오른쪽으로 밀려 있고 폭은 글자 폭(박스 폭 300보다 훨씬 좁다)
    let t = el("t");
    assert_eq!(t["box"]["x"], 10.0);
    assert!(f(&t, "x") > 10.0 + 50.0, "slide-left 도중이라 오른쪽에 있다: {t}");
    assert!(f(&t, "w") < 220.0 && f(&t, "w") > 100.0, "실제 글자 폭: {t}");
    // 모양 확인: 글자 잉크 바운딩 박스(y 100~200 영역)가 보고된 사각형 안에 들어 있고 가장자리가 가깝다
    let (rx0, rx1) = (f(&t, "x"), f(&t, "x") + f(&t, "w"));
    // 이 프레임에서 위쪽(y<200)은 글자뿐이다: 위쪽 잉크만 잰다
    let top = {
        let o = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&png).args(["-vf", "crop=320:200:0:0", "-f", "rawvideo", "-pix_fmt", "gray", "-"]).output().unwrap();
        let (mut a, mut b) = (usize::MAX, 0usize);
        for (i, px) in o.stdout.iter().enumerate() {
            if *px > 60 {
                a = a.min(i % 320);
                b = b.max(i % 320);
            }
        }
        (a as f64, b as f64)
    };
    assert!(top.0 >= rx0 - 2.0 && top.1 <= rx1 + 2.0, "잉크 {top:?}가 보고된 자리 [{rx0},{rx1}] 안: {t}");
    assert!(top.0 - rx0 < 14.0 && rx1 - top.1 < 14.0, "보고된 자리가 잉크에서 크게 벗어나지 않는다(글자 40px의 좌우 여백 안): 잉크 {top:?} 자리 [{rx0},{rx1}]");
    // 도형: scale-in 도중 — 박스보다 작고 중심은 그대로, 그림의 흰 사각형과 같은 자리
    let r = el("r");
    assert!(f(&r, "w") < 200.0 && f(&r, "w") > 100.0, "{r}");
    let rect_ink = {
        let o = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(&png).args(["-vf", "crop=320:150:0:280", "-f", "rawvideo", "-pix_fmt", "gray", "-"]).output().unwrap();
        let (mut a, mut b, mut c, mut dd) = (usize::MAX, 0usize, usize::MAX, 0usize);
        for (i, px) in o.stdout.iter().enumerate() {
            if *px > 40 {
                a = a.min(i % 320);
                b = b.max(i % 320);
                c = c.min(280 + i / 320);
                dd = dd.max(280 + i / 320);
            }
        }
        (a as f64, c as f64, (b - a + 1) as f64, (dd - c + 1) as f64)
    };
    for (got, want, name) in [(rect_ink.0, f(&r, "x"), "x"), (rect_ink.1, f(&r, "y"), "y"), (rect_ink.2, f(&r, "w"), "w"), (rect_ink.3, f(&r, "h"), "h")] {
        assert!((got - want).abs() <= 2.0, "도형 {name}: 그림 {got} vs 보고 {want} ({r})");
    }
    // 아직 안 나온 글자는 drawn: false
    let late = el("late");
    assert_eq!(late["drawn"], false, "{late}");
    assert!(v["elements"].as_array().unwrap().iter().all(|e| e["box"].is_object()));
}


/// 프레임 PNG의 RGB 원시 바이트.
fn raw(png: &Path) -> Vec<u8> {
    Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(png).args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"]).output().unwrap().stdout
}

fn clip_scene(id: &str, clip_extra: Value) -> Value {
    let mut c = json!({"source": "clip", "in": 0});
    for (k, v) in clip_extra.as_object().unwrap() {
        c[k] = v.clone();
    }
    json!({"id": id, "seconds": 2.0, "background": {"clip": c}})
}

/// 한 장면짜리 문서의 한 시각 프레임(무작위 접근 경로).
fn scene_frame_png(d: &Path, name: &str, clip_extra: Value, at: &str) -> PathBuf {
    let dc = doc(json!({}), json!([clip_scene("a", clip_extra)]));
    let p = write(d, &format!("{name}.json"), &dc);
    let out = d.join(format!("{name}-{at}.png"));
    let (code, v, err) = run(d, &["frame", &p, "--at", at, "-o", &out.to_string_lossy()]);
    assert_eq!(code, 0, "{name}: {v} {err}");
    out
}

#[test]
fn slow_motion_and_freeze_frames_play_the_requested_source_times() {
    let d = workdir("speeds");
    // 기준: 보통 속도 — 장면 시각 t의 프레임 = 소재 t초.
    let normal = |at: &str| raw(&scene_frame_png(&d, "n", json!({}), at));
    let src_05 = normal("0.5");
    assert_ne!(src_05, normal("1.0"), "소재는 움직인다");
    // 느리게: 처음부터 0.5배 → 장면 1.0초 = 소재 0.5초.
    let slow = json!({"speeds": [{"from": 0, "speed": 0.5}]});
    assert_eq!(raw(&scene_frame_png(&d, "slow", slow.clone(), "1.0")), src_05, "0.5배: 장면 1.0초가 소재 0.5초");
    assert_eq!(raw(&scene_frame_png(&d, "slow", slow, "0.5")), normal("0.25"), "0.5배: 장면 0.5초가 소재 0.25초");
    // 정지: 0.5~1.5초를 소재 0.5초에 멈추고 이어 달린다.
    let frz = json!({"speeds": [{"from": 0.5, "speed": 0}, {"from": 1.5, "speed": 1}]});
    for at in ["0.5", "0.8", "1.2", "1.4667"] {
        assert_eq!(raw(&scene_frame_png(&d, "frz", frz.clone(), at)), src_05, "정지 구간 {at}초는 소재 0.5초 프레임");
    }
    assert_eq!(raw(&scene_frame_png(&d, "frz", frz.clone(), "0.4667")), normal("0.4667"), "정지 직전은 보통 속도");
    assert_eq!(raw(&scene_frame_png(&d, "frz", frz.clone(), "1.9")), normal("0.9"), "정지가 풀리면 멈춘 자리(0.5초)부터 이어진다: 장면 1.9초 = 소재 0.9초");
    // 렌더(순차 경로)도 같은 결과: 정지 구간의 연속 프레임은 거의 같고 정지 앞뒤는 움직인다. 정지 구간 안 두 프레임 차 < 구간 밖 두 프레임 차.
    let dc = doc(json!({}), json!([clip_scene("a", frz)]));
    let p = write(&d, "frz-render.json", &dc);
    let out = d.join("frz.mp4").to_string_lossy().to_string();
    let (code, v, err) = run(&d, &["render", &p, "-o", &out, "--quality", "high"]);
    assert_eq!(code, 0, "{v} {err}");
    let grab = |t: &str| {
        let png = d.join(format!("g-{t}.png"));
        let st = Command::new("ffmpeg").args(["-y", "-v", "error", "-ss", t, "-i", &out, "-frames:v", "1"]).arg(&png).status().unwrap();
        assert!(st.success());
        raw(&png)
    };
    let diff = |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(x, y)| (*x as i64 - *y as i64).abs()).sum::<i64>() as f64 / a.len() as f64;
    let (f_a, f_b, m_a, m_b) = (grab("0.7"), grab("1.3"), grab("1.6"), grab("1.9"));
    assert!(diff(&f_a, &f_b) < 1.0, "정지 구간 안 두 프레임은 같다: {}", diff(&f_a, &f_b));
    assert!(diff(&m_a, &m_b) > 3.0, "정지가 풀린 뒤는 움직인다: {}", diff(&m_a, &m_b));
}

#[test]
fn speed_steps_are_validated() {
    let d = workdir("speeds-bad");
    let case = |name: &str, extra: Value| {
        let dc = doc(json!({}), json!([clip_scene("a", extra)]));
        run(&d, &["validate", &write(&d, name, &dc)])
    };
    let (code, v, _) = case("ok", json!({"speeds": [{"from": 0, "speed": 0.5}, {"from": 1.0, "speed": 0}]}));
    assert_eq!(code, 0, "{v}");
    let (code, v, _) = case("order", json!({"speeds": [{"from": 1.0, "speed": 1}, {"from": 0.5, "speed": 2}]}));
    assert_ne!(code, 0);
    assert!(problems(&v).contains("오름차순"), "{v}");
    let (code, v, _) = case("range", json!({"speeds": [{"from": 5.0, "speed": 1}]}));
    assert_ne!(code, 0);
    assert!(problems(&v).contains("장면 길이"), "{v}");
    let (code, v, _) = case("neg", json!({"speeds": [{"from": 0.5, "speed": -1}]}));
    assert_ne!(code, 0);
    assert!(problems(&v).contains("정지 프레임"), "{v}");
    // 소재(4초)를 넘겨 쓰는 속도는 거절: 2초 장면을 3배속이면 소재 6초
    let (code, v, _) = case("over", json!({"speeds": [{"from": 0, "speed": 3}]}));
    assert_ne!(code, 0);
    assert!(problems(&v).contains("소재 길이"), "{v}");
}

#[test]
fn speed_steps_keep_beat_cuts_and_sync_aligned() {
    let d = workdir("speeds-beat");
    let beats = json!({"track": 0, "mode": "grid", "times": [0.5, 1.0, 1.5, 2.0]});
    let audio = json!([{"source": "clip", "in": 0, "at": 0, "out": 3.0}]);
    let mut s1 = clip_scene("a", json!({"sync": true, "speeds": [{"from": 0.2, "speed": 0}, {"from": 0.4, "speed": 1}]}));
    s1.as_object_mut().unwrap().remove("seconds");
    s1["untilBeat"] = json!(1);
    let mut s2 = clip_scene("b", json!({"sync": true, "speeds": [{"from": 0.2, "speed": 0.5}]}));
    s2.as_object_mut().unwrap().remove("seconds");
    s2["untilBeat"] = json!(3);
    let p = write(&d, "b.json", &doc(json!({"audio": audio, "beats": beats}), json!([s1, s2])));
    let out = d.join("b.mp4").to_string_lossy().to_string();
    let (code, v, err) = run(&d, &["render", &p, "-o", &out]);
    assert_eq!(code, 0, "{v} {err}");
    for c in v["beats"]["cuts"].as_array().unwrap() {
        assert!(c["diffMs"].as_f64().unwrap().abs() <= 1000.0 / 30.0 / 2.0 + 1e-6, "속도 구간이 있어도 컷은 박자에 놓인다: {c}");
    }
    let (_, ins, _) = run(&d, &["inspect", &out]);
    assert_eq!(ins["streams"][0]["nb_read_frames"], "60", "장면 길이는 박자가 정한다(속도는 길이를 안 바꾼다): {ins}");
}

/// 한 줄(y)의 RGB 픽셀들.
fn row(png: &Path, y: u32, w: u32) -> Vec<(u8, u8, u8)> {
    let o = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(png).args(["-vf", &format!("crop={w}:1:0:{y}"), "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]).output().unwrap();
    o.stdout.chunks(3).map(|c| (c[0], c[1], c[2])).collect()
}

#[test]
fn soft_wipe_edges_blend_and_hard_edges_do_not() {
    let d = workdir("soft");
    let case = |name: &str, tr: Value| {
        let dc = doc(json!({}), json!([plain_scene("a", "#ff0000", Value::Null), plain_scene("b", "#0000ff", tr)]));
        frame_twice(&d, &dc, name, "1.2333")
    };
    // 전환 진행 0.5. 단단한 가장자리: 한 줄에 순수 빨강·파랑만 있다. 부드러운 가장자리: 사이에 섞인 색이 있고 양 끝은 순수.
    let hard = row(&case("hard", json!({"kind": "wipe", "seconds": 0.5})), 100, 320);
    assert!(hard.iter().all(|c| near(*c, (255, 0, 0), 3) || near(*c, (0, 0, 255), 3)), "직선 가장자리는 섞이지 않는다");
    let soft = row(&case("soft", json!({"kind": "wipe", "seconds": 0.5, "softness": 0.5})), 100, 320);
    assert!(near(soft[2], (255, 0, 0), 3) && near(soft[317], (0, 0, 255), 3), "양 끝은 순수: {:?} {:?}", soft[2], soft[317]);
    let mixed = soft.iter().filter(|c| c.0 > 40 && c.2 > 40).count();
    assert!(mixed > 60, "가장자리 띠가 섞인 색으로 채워진다: {mixed}칸");
    // 띠가 가운데 근처에서 부드럽게 이어진다(빨강이 단조 감소)
    assert!(soft.windows(2).all(|w| w[1].0 as i32 <= w[0].0 as i32 + 1), "빨강은 왼쪽→오른쪽으로 줄어든다");
}

#[test]
fn soft_wipe_in_shape_and_shape_shadow_render() {
    let d = workdir("shadow");
    let shape = |motion: Value| {
        let mut e = json!({"id": "r", "kind": "shape", "shape": {"type": "rect", "fill": "#00ff00"}, "box": {"x": 20, "y": 100, "w": 280, "h": 100}});
        if !motion.is_null() {
            e["motion"] = motion;
        }
        e
    };
    let one = |els: Value| {
        let mut s = plain_scene("a", "#000000", Value::Null);
        s["elements"] = els;
        doc(json!({}), json!([s]))
    };
    // wipe-in: 중간 시각에 단단한 가장자리는 순수 초록/검정, 부드러운 가장자리는 섞인 초록이 있다.
    let hard = row(&frame_twice(&d, &one(json!([shape(json!({"preset": "wipe-in", "duration": 1.0}))])), "wi-hard", "0.2"), 150, 320);
    assert!(hard.iter().all(|c| near(*c, (0, 255, 0), 3) || near(*c, (0, 0, 0), 3)), "단단한 가림막은 섞이지 않는다");
    let soft = row(&frame_twice(&d, &one(json!([shape(json!({"preset": "wipe-in", "duration": 1.0, "softness": 0.6}))])), "wi-soft", "0.2"), 150, 320);
    assert!(soft.iter().filter(|c| c.1 > 30 && c.1 < 225).count() > 20, "부드러운 가림막은 가장자리에 중간 밝기 띠가 있다");
    // 그림자: dx 30·dy 30, 흐림 0 → 도형(20..300, 100..200) 오른쪽 아래로 빨간 사각이 삐져나온다.
    let mut r = shape(Value::Null);
    r["box"] = json!({"x": 40, "y": 100, "w": 100, "h": 100});
    let mut with = r.clone();
    with["style"] = json!({"shadow": {"dx": 30, "dy": 30, "blur": 0, "color": "#ff0000"}});
    let f = frame_twice(&d, &one(json!([with.clone()])), "sh", "0.5");
    assert!(near(pixel(&f, 90, 150), (0, 255, 0), 3), "도형은 그림자 위에 그려진다");
    assert!(near(pixel(&f, 160, 220), (255, 0, 0), 3), "그림자는 오른쪽 아래로 밀린다");
    assert!(near(pixel(&f, 50, 220), (0, 0, 0), 3), "왼쪽 아래(그림자 밖)는 배경");
    // 번짐: blur 20 → 그림자 가장자리 밖에도 옅은 빨강이 번지고 안쪽 중심은 짙다.
    with["style"] = json!({"shadow": {"dx": 0, "dy": 0, "blur": 20, "color": "#ff0000"}});
    let fb = frame_twice(&d, &one(json!([with])), "sh-blur", "0.5");
    let edge = pixel(&fb, 144, 150);
    assert!(edge.0 > 20 && edge.0 < 230 && edge.1 < 5, "도형 밖 4px에 옅은 빨강 번짐: {edge:?}");
    assert!(near(pixel(&fb, 170, 150), (0, 0, 0), 3), "번짐 범위(흐림 반지름 10px) 밖은 배경");
    // 그림자 없는 같은 도형은 그 자리가 배경이다.
    let none = frame_twice(&d, &one(json!([r])), "sh-none", "0.5");
    assert!(near(pixel(&none, 150, 150), (0, 0, 0), 3));
}

#[test]
fn shadow_rules_and_softness_ranges_are_validated() {
    let d = workdir("shadow-bad");
    let mut s = plain_scene("a", "#000000", Value::Null);
    s["elements"] = json!([{"id": "ln", "kind": "shape", "shape": {"type": "line"}, "style": {"stroke": {"color": "#fff", "width": 4}, "shadow": {"color": "#000"}}, "box": {"x": 20, "y": 20, "w": 100, "h": 100}}]);
    let (code, v, _) = run(&d, &["validate", &write(&d, "a.json", &doc(json!({}), json!([s])))]);
    assert_ne!(code, 0);
    assert!(problems(&v).contains("그림자"), "{v}");
    let dc = doc(json!({}), json!([plain_scene("a", "#ff0000", Value::Null), plain_scene("b", "#0000ff", json!({"kind": "fade", "seconds": 0.3, "softness": 0.3}))]));
    let (code, v, _) = run(&d, &["validate", &write(&d, "b.json", &dc)]);
    assert_ne!(code, 0);
    assert!(problems(&v).contains("wipe에만"), "{v}");
    let dc = doc(json!({}), json!([plain_scene("a", "#ff0000", Value::Null), plain_scene("b", "#0000ff", json!({"kind": "wipe", "seconds": 0.3, "softness": 1.5}))]));
    let (code, v, _) = run(&d, &["validate", &write(&d, "c.json", &dc)]);
    assert_ne!(code, 0);
    assert!(problems(&v).contains("0~1"), "{v}");
}

// ---- 시세 영상 기능: 숫자 올라가기·그래프·일부 글자 강조·배경 움직임·원 ----

/// 프레임 PNG 전체에서 조건에 맞는 픽셀 수(rgb24).
fn count_px(png: &Path, f: impl Fn(u8, u8, u8) -> bool) -> usize {
    let o = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(png).args(["-f", "rawvideo", "-pix_fmt", "rgb24", "-"]).output().unwrap();
    o.stdout.chunks(3).filter(|c| f(c[0], c[1], c[2])).count()
}

/// 글자 요소 하나만 있는 2초 장면 문서(검정 배경).
fn one_text(extra: Value) -> Value {
    let mut e = json!({"id": "t", "kind": "text", "value": "x", "box": {"x": 10, "y": 200, "w": 300, "h": 120},
        "style": {"font": "display", "size": 48, "color": "#ffffff", "align": "left"}});
    for (k, v) in extra.as_object().unwrap() {
        e[k] = v.clone();
    }
    let mut s = plain_scene("a", "#000000", Value::Null);
    s["seconds"] = json!(2.0);
    s["elements"] = json!([e]);
    doc(json!({}), json!([s]))
}

#[test]
fn count_up_runs_from_start_to_final_text_and_keeps_symbols() {
    let d = workdir("count");
    let counted = |v: &str| one_text(json!({"value": v, "count": {"seconds": 1.0}}));
    let fixed = |v: &str| one_text(json!({"value": v}));
    for (final_v, zero) in [("$1,234.56 상승", "$0.00 상승"), ("▲ 3.2%", "▲ 0.0%"), ("7,000", "0")] {
        let a = frame_twice(&d, &counted(final_v), "c0", "0.0");
        let z = frame_twice(&d, &fixed(zero), "z0", "0.0");
        assert_eq!(std::fs::read(&a).unwrap(), std::fs::read(&z).unwrap(), "{final_v}: 시작 프레임은 {zero}");
        let end = frame_twice(&d, &counted(final_v), "c1", "1.5");
        let f = frame_twice(&d, &fixed(final_v), "f1", "1.5");
        assert_eq!(std::fs::read(&end).unwrap(), std::fs::read(&f).unwrap(), "{final_v}: 끝나면 끝값 글자와 같다");
        let mid = frame_twice(&d, &counted(final_v), "cm", "0.5");
        assert_ne!(std::fs::read(&mid).unwrap(), std::fs::read(&f).unwrap(), "{final_v}: 중간은 끝값이 아니다");
        assert_ne!(std::fs::read(&mid).unwrap(), std::fs::read(&z).unwrap(), "{final_v}: 중간은 시작값이 아니다");
    }
    // 시작값(from)과 delay: delay 동안은 시작값에 머문다
    let dl = one_text(json!({"value": "500", "count": {"from": 100, "seconds": 1.0, "delay": 0.5}}));
    let a = frame_twice(&d, &dl, "d0", "0.3");
    let z = frame_twice(&d, &fixed("100"), "d1", "0.0");
    assert_eq!(std::fs::read(&a).unwrap(), std::fs::read(&z).unwrap(), "delay 안에는 from 값");
}

#[test]
fn spans_color_only_the_marked_text() {
    let d = workdir("spans");
    let orange = |r: u8, g: u8, b: u8| r > 200 && (100..200).contains(&g) && b < 90;
    let plain = one_text(json!({"value": "나스닥 3.2% 상승"}));
    let sp = one_text(json!({"value": "나스닥 3.2% 상승", "spans": [{"text": "3.2%", "color": "#ff9f1c"}]}));
    let a = frame_twice(&d, &plain, "p", "0.5");
    let b = frame_twice(&d, &sp, "s", "0.5");
    assert_eq!(count_px(&a, orange), 0);
    let n = count_px(&b, orange);
    assert!(n > 100, "강조 구간만 주황: {n}");
    assert!(count_px(&b, |r, g, bb| r > 240 && g > 240 && bb > 240) > 100, "나머지는 그대로 흰색");
    // 숫자가 올라가는 중에도 강조색이 유지된다
    let both = one_text(json!({"value": "나스닥 3.2% 상승", "count": {"seconds": 1.0}, "spans": [{"text": "3.2%", "color": "#ff9f1c", "weight": 900}]}));
    let m = frame_twice(&d, &both, "m", "0.5");
    assert!(count_px(&m, orange) > 50, "올라가는 숫자도 강조색");
    // 굵기: 900이 400보다 칠한 면적이 넓다
    let heavy = one_text(json!({"value": "1234", "spans": [{"text": "1234", "weight": 900}]}));
    let light = one_text(json!({"value": "1234", "style": {"font": "display", "size": 48, "color": "#ffffff", "weight": 400}}));
    let (h, l) = (frame_twice(&d, &heavy, "h", "0.5"), frame_twice(&d, &light, "l", "0.5"));
    let lit = |p: &Path| count_px(p, |r, _, _| r > 128);
    assert!(lit(&h) > lit(&l), "굵기 900이 더 굵다: {} vs {}", lit(&h), lit(&l));
}

#[test]
fn charts_draw_progressively_and_bars_grow_from_the_floor() {
    let d = workdir("chart");
    let mk = |chart: Value| {
        let mut s = plain_scene("a", "#000000", Value::Null);
        s["seconds"] = json!(2.0);
        s["elements"] = json!([{"id": "c", "kind": "chart", "box": {"x": 20, "y": 100, "w": 280, "h": 200}, "chart": chart}]);
        doc(json!({}), json!([s]))
    };
    let green = |r: u8, g: u8, b: u8| g > 200 && r < 60 && b < 60;
    let line = mk(json!({"type": "line", "values": [0, 1, 0.5, 1], "color": "#00ff00", "seconds": 1.0}));
    let (s0, s_mid, s_end) = (frame_twice(&d, &line, "l0", "0.0"), frame_twice(&d, &line, "l1", "0.15"), frame_twice(&d, &line, "l2", "1.5"));
    assert_eq!(count_px(&s0, green), 0, "시작 프레임엔 선이 없다");
    let (m, e) = (count_px(&s_mid, green), count_px(&s_end, green));
    assert!(m > 20 && e > m * 3 / 2, "선이 점점 그려진다 {m} → {e}");
    // 아직 오른쪽 끝에는 도달하지 않았다
    let right_only = |p: &Path| {
        let o = Command::new("ffmpeg").args(["-v", "error", "-i"]).arg(p).args(["-vf", "crop=60:200:240:100", "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]).output().unwrap();
        o.stdout.chunks(3).filter(|c| green(c[0], c[1], c[2])).count()
    };
    assert_eq!(right_only(&s_mid), 0);
    assert!(right_only(&s_end) > 10);
    let filled = mk(json!({"type": "line", "values": [0, 1, 0.5, 1], "color": "#00ff00", "fill": "#00ff00", "seconds": 0}));
    let f = frame_twice(&d, &filled, "lf", "0.1");
    assert!(count_px(&f, |_, g, _| g > 20 && g < 200) > 2000, "선 아래가 옅게 채워진다");
    let bars = mk(json!({"type": "bar", "values": [1, 2, 3], "colors": ["#ff0000", "#00ff00", "#0000ff"], "seconds": 0}));
    let b = frame_twice(&d, &bars, "b", "0.1");
    assert!(near(pixel(&b, 67, 290), (255, 0, 0), 3), "첫 막대 빨강");
    assert!(near(pixel(&b, 160, 290), (0, 255, 0), 3), "둘째 막대 초록");
    assert!(near(pixel(&b, 253, 290), (0, 0, 255), 3), "셋째 막대 파랑");
    assert!(near(pixel(&b, 67, 150), (0, 0, 0), 3), "가장 작은 막대 위는 비어 있다");
    assert!(near(pixel(&b, 253, 105), (0, 0, 255), 3), "가장 큰 막대는 박스 꼭대기까지");
    let growing = mk(json!({"type": "bar", "values": [3, 3], "color": "#ffffff", "seconds": 1.0}));
    let g0 = frame_twice(&d, &growing, "g0", "0.0");
    assert_eq!(count_px(&g0, |r, _, _| r > 128), 0, "시작엔 막대가 없다");
    let g1 = frame_twice(&d, &growing, "g1", "1.5");
    assert!(count_px(&g1, |r, _, _| r > 128) > 10000, "끝나면 다 자랐다");
}

#[test]
fn ambient_background_moves_over_time_and_is_reproducible() {
    let d = workdir("ambient");
    let mk = |am: Value| {
        let mut s = plain_scene("a", "#000000", Value::Null);
        s["seconds"] = json!(3.0);
        s["background"]["ambient"] = am;
        doc(json!({}), json!([s]))
    };
    let still = mk(json!({"kind": "drift", "from": "#000000", "to": "#ffffff", "angle": 90, "swing": 0}));
    let a = frame_twice(&d, &still, "st", "0.0");
    let (top, bot) = (pixel(&a, 160, 2), pixel(&a, 160, 565));
    assert!(top.0 < 10 && bot.0 > 245, "위 {top:?} 아래 {bot:?}: 위에서 아래로 어두움→밝음");
    let b = frame_twice(&d, &still, "st2", "2.0");
    assert_eq!(std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap(), "swing·glow 없으면 움직이지 않는다");
    let moving = mk(json!({"kind": "drift", "from": "#0a1430", "to": "#18305c", "swing": 40, "period": 4, "glow": "#4d7cff", "glowOpacity": 0.4}));
    let (m0, m1) = (frame_twice(&d, &moving, "m0", "0.0"), frame_twice(&d, &moving, "m1", "1.0"));
    assert_ne!(std::fs::read(&m0).unwrap(), std::fs::read(&m1).unwrap(), "시간에 따라 변한다");
    // 장면이 이어져도 영상 전체 시각 기준: 둘째 장면 첫 프레임은 첫 장면 1프레임 뒤와 이어진다(처음으로 되돌아가지 않는다)
    let mut s1 = plain_scene("a", "#000000", Value::Null);
    s1["background"]["ambient"] = json!({"kind": "drift", "from": "#0a1430", "to": "#18305c", "swing": 40, "period": 4});
    let mut s2 = s1.clone();
    s2["id"] = json!("b");
    let two = doc(json!({}), json!([s1, s2]));
    let (e1, c0) = (frame_twice(&d, &two, "e1", "0.9667"), frame_twice(&d, &two, "e2", "1.0"));
    let one = frame_twice(&d, &two, "e0", "0.0");
    let diff = |x: &Path, y: &Path| std::fs::read(x).unwrap() != std::fs::read(y).unwrap();
    assert!(diff(&e1, &c0) && diff(&c0, &one), "둘째 장면은 처음 자리로 돌아가지 않고 이어진다");
}

#[test]
fn ellipse_circle_and_outline_shapes() {
    let d = workdir("ellipse");
    let mut s = plain_scene("a", "#000000", Value::Null);
    s["elements"] = json!([
        {"id": "c", "kind": "shape", "shape": {"type": "ellipse", "fill": "#00ff00"}, "box": {"x": 20, "y": 20, "w": 100, "h": 100}},
        {"id": "o", "kind": "shape", "shape": {"type": "ellipse"}, "style": {"stroke": {"color": "#ffffff", "width": 8}}, "box": {"x": 160, "y": 20, "w": 100, "h": 100}},
        {"id": "r", "kind": "shape", "shape": {"type": "rrect", "radius": 20}, "style": {"stroke": {"color": "#ff0000", "width": 6}}, "box": {"x": 20, "y": 200, "w": 200, "h": 100}},
        {"id": "e", "kind": "shape", "shape": {"type": "ellipse", "fill": "#0000ff"}, "box": {"x": 20, "y": 350, "w": 200, "h": 60}}
    ]);
    let dc = doc(json!({}), json!([s]));
    let (code, v, _) = run(&d, &["validate", &write(&d, "v.json", &dc)]);
    assert_eq!(code, 0, "{v}");
    let f = frame_twice(&d, &dc, "f", "0.5");
    assert!(near(pixel(&f, 70, 70), (0, 255, 0), 3), "원 중앙");
    assert!(near(pixel(&f, 22, 22), (0, 0, 0), 3), "원의 모서리 바깥은 배경");
    assert!(near(pixel(&f, 70, 22), (0, 255, 0), 40) || pixel(&f, 70, 22).1 > 150, "원 위쪽 끝은 칠해진다");
    assert!(near(pixel(&f, 210, 70), (0, 0, 0), 3), "테두리 원 안쪽은 비어 있다");
    assert!(near(pixel(&f, 161, 70), (255, 255, 255), 3), "테두리 원의 선");
    assert!(near(pixel(&f, 120, 200), (255, 0, 0), 3), "둥근 사각 테두리 윗선");
    assert!(near(pixel(&f, 120, 250), (0, 0, 0), 3), "둥근 사각 안쪽은 비어 있다");
    assert!(near(pixel(&f, 120, 380), (0, 0, 255), 3), "타원 중앙");
    assert!(near(pixel(&f, 22, 352), (0, 0, 0), 3), "타원 모서리 바깥");
}

#[test]
fn bad_count_spans_chart_and_ambient_are_rejected_and_layer_is_gone() {
    let d = workdir("badrich");
    let mut s = plain_scene("a", "#000000", Value::Null);
    s["background"]["ambient"] = json!({"kind": "wave", "from": "#zzz", "to": "#000000", "period": 0, "glowOpacity": 0.5});
    let bx = json!({"x": 10, "y": 10, "w": 200, "h": 100});
    let st = json!({"font": "display", "size": 40, "color": "#ffffff"});
    s["elements"] = json!([
        {"id": "t1", "kind": "text", "value": "숫자 없음", "count": {"seconds": 1}, "box": bx, "style": st},
        {"id": "t2", "kind": "text", "value": "3.2%", "spans": [{"text": "9.9%", "color": "#ff0000"}, {"text": "3", "color": "#nope"}, {"text": "%"}], "box": bx, "style": st},
        {"id": "c1", "kind": "chart", "box": bx},
        {"id": "c2", "kind": "chart", "box": bx, "chart": {"type": "pie", "values": []}},
        {"id": "c3", "kind": "chart", "box": bx, "chart": {"type": "bar", "values": [1, 2], "colors": ["#ff0000"], "width": 3}},
        {"id": "c4", "kind": "chart", "box": bx, "chart": {"type": "line", "values": [1]}},
        {"id": "sh", "kind": "shape", "shape": {"type": "rect", "fill": "#ffffff"}, "box": bx, "count": {"seconds": 1}}
    ]);
    let (code, v, _) = run(&d, &["validate", &write(&d, "bad.json", &doc(json!({}), json!([s])))]);
    assert_eq!(code, 2);
    let t = problems(&v);
    for want in ["drift만 가능", "ambient.period", "ambient.glowOpacity", "숫자(0~9)", "value 안에 없는 글자 구간", "color나 weight", "chart {type, values}", "line|bar", "유한한 숫자", "colors는 값과 같은 개수", "line에는 width", "값이 둘 이상", "글자 요소에만"] {
        assert!(t.contains(want), "{want} 없음: {t}");
    }
    // layer 필드는 스키마에서 뺐다 — 엔진이 거부하는 것과 어긋나지 않는다
    let schema = std::fs::read_to_string(format!("{}/../schema/videodoc.v1.schema.json", env!("CARGO_MANIFEST_DIR"))).unwrap();
    assert!(!schema.contains("\"layer\""));
    let mut lay = plain_scene("a", "#000000", Value::Null);
    lay["elements"] = json!([{"id": "x", "kind": "shape", "layer": 1, "shape": {"type": "rect", "fill": "#fff"}, "box": bx}]);
    let (code, _, _) = run(&d, &["validate", &write(&d, "layer.json", &doc(json!({}), json!([lay])))]);
    assert_ne!(code, 0, "layer는 받지 않는다");
}

/// 가짜 ffmpeg — NVENC 요청만 `on_nvenc`(sh)로 처리하고 나머지는 진짜에 넘긴다. GPU 없는 기계에서 GPU 길을 가른다.
fn fake_ffmpeg(dir: &Path, name: &str, on_nvenc: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let real = std::env::split_paths(&std::env::var_os("PATH").unwrap()).map(|d| d.join("ffmpeg")).find(|p| p.is_file()).unwrap();
    let bin = dir.join(name);
    std::fs::create_dir_all(&bin).unwrap();
    let f = bin.join("ffmpeg");
    let script = format!("#!/bin/sh\nREAL='{}'\ncase \" $* \" in *' h264_nvenc '*)\n{on_nvenc}\n;; esac\nexec \"$REAL\" \"$@\"\n", real.display());
    std::fs::write(&f, script).unwrap();
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
    bin
}

/// NVENC 인자를 libx264로 바꿔 진짜 ffmpeg로 인코드한다(「되는 GPU」 흉내).
const NVENC_AS_X264: &str = r#"n=$#
while [ $n -gt 0 ]; do
  a="$1"; shift; n=$((n-1))
  case "$a" in
    h264_nvenc) set -- "$@" libx264 ;;
    -tune|-rc|-cq|-b:v) shift; n=$((n-1)) ;;
    p[1-7]) set -- "$@" ultrafast ;;
    *) set -- "$@" "$a" ;;
  esac
done"#;

fn render_with_path(dir: &Path, doc: &str, bins: &[PathBuf], force_cpu: bool) -> Value {
    render_with_device_file(dir, doc, bins, force_cpu, None)
}

fn render_with_device_file(dir: &Path, doc: &str, bins: &[PathBuf], force_cpu: bool, device_file: Option<&Path>) -> Value {
    let mut paths = bins.to_vec();
    paths.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
    let mut c = Command::new(bin());
    c.args(["render", doc, "-o", "out.mp4"]).current_dir(dir).env("PATH", std::env::join_paths(paths).unwrap()).env_remove("VIDEO_FORCE_CPU").env_remove("VIDEO_DEVICE_FILE");
    if let Some(f) = device_file {
        c.env("VIDEO_DEVICE_FILE", f);
    }
    if force_cpu {
        c.env("VIDEO_FORCE_CPU", "1");
    }
    let o = c.output().unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_str(String::from_utf8_lossy(&o.stdout).lines().last().unwrap()).unwrap()
}

#[test]
fn nvenc를_못_하는_첫_ffmpeg를_건너뛰고_강제_cpu는_재지_않는다() {
    let d = workdir("gpu-pick");
    let p = write(&d, "doc.json", &doc(json!({}), json!([text_scene("s1", json!({"seconds": 1}), "가")])));
    let none = fake_ffmpeg(&d, "no-nvenc", "exit 1");
    let ok = fake_ffmpeg(&d, "nvenc", NVENC_AS_X264);

    let gpu = render_with_path(&d, &p, &[none.clone(), ok.clone()], false);
    assert_eq!(gpu["encode"], json!({"device": "gpu", "encoder": "h264_nvenc", "fallbackReason": null}));
    assert!(gpu["timings"]["encodeSeconds"].as_f64().unwrap() > 0.0);
    let (_, a, _) = run(&d, &["inspect", "out.mp4"]);

    let cpu = render_with_path(&d, &p, &[none, ok], true);
    assert_eq!(cpu["encode"], json!({"device": "cpu", "encoder": "libx264", "fallbackReason": null}));
    let (_, b, _) = run(&d, &["inspect", "out.mp4"]);
    assert_eq!(a["streams"], b["streams"]);
}

#[test]
fn gpu_인코드가_도중에_죽으면_cpu로_끝내고_까닭을_남긴다() {
    let d = workdir("gpu-die");
    let p = write(&d, "doc.json", &doc(json!({}), json!([text_scene("s1", json!({"seconds": 1}), "가")])));
    // 재기(lavfi 입력)는 통과시키고 실제 렌더(파이프 입력)에서 죽는다.
    let die = format!("case \" $* \" in *' lavfi '*) ;; *) head -c 1000000 >/dev/null; echo 'gpu boom' >&2; exit 1 ;; esac\n{NVENC_AS_X264}");
    let bin = fake_ffmpeg(&d, "dies", &die);
    let v = render_with_path(&d, &p, &[bin], false);
    assert_eq!(v["encode"]["device"], "cpu");
    assert!(v["encode"]["fallbackReason"].as_str().unwrap().contains("gpu boom"), "{v}");
    let (_, i, _) = run(&d, &["inspect", "out.mp4"]);
    assert_eq!(i["streams"][0]["nb_read_frames"], "30");
}

#[test]
fn 남긴_장치_결과가_있으면_다시_재지_않고_gpu가_죽으면_지운다() {
    let d = workdir("gpu-file");
    let p = write(&d, "doc.json", &doc(json!({}), json!([text_scene("s1", json!({"seconds": 1}), "가")])));
    let file = d.join("device.json");
    let log = d.join("probes");
    let die = d.join("die");
    // 재기(lavfi 입력)를 세고, `die`가 있으면 실제 렌더(파이프 입력)에서 죽는다.
    let script = format!(
        "case \" $* \" in *' lavfi '*) echo p >>'{}' ;; *) [ -e '{}' ] && {{ head -c 1000000 >/dev/null; exit 1; }} ;; esac\n{NVENC_AS_X264}",
        log.display(),
        die.display()
    );
    let bin = [fake_ffmpeg(&d, "nvenc", &script)];
    let probes = || std::fs::read_to_string(&log).map_or(0, |s| s.lines().count());

    // 강제 CPU는 파일을 만들지 않는다.
    render_with_device_file(&d, &p, &bin, true, Some(&file));
    assert!(!file.exists());

    for _ in 0..2 {
        let v = render_with_device_file(&d, &p, &bin, false, Some(&file));
        assert_eq!(v["encode"]["device"], "gpu", "{v}");
    }
    assert_eq!(probes(), 1);
    assert!(file.is_file());

    std::fs::write(&die, "").unwrap();
    let v = render_with_device_file(&d, &p, &bin, false, Some(&file));
    assert_eq!(v["encode"]["device"], "cpu", "{v}");
    assert!(!file.exists());
    assert_eq!(probes(), 1);

    // 쓸 수 없는 경로여도 렌더는 끝난다.
    std::fs::remove_file(&die).unwrap();
    let v = render_with_device_file(&d, &p, &bin, false, Some(&log.join("device.json")));
    assert_eq!(v["encode"]["device"], "gpu", "{v}");
}
