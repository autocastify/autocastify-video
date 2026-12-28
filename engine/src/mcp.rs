//! MCP — JSON-RPC 2.0 한 겹. HTTP(`POST /mcp`, 3510)와 표준입출력(`video mcp`)이 같은 `handle`을 부른다.
//! 도구 이름은 autocast-remotion MCP(render_submit·render_status·render_still·declarative_validate·render_list·render_cancel)와 맞춘다.
use crate::ops::{self, Ctx};
use crate::util::ApiResult;
use serde_json::{json, Value};

const PROTOCOL: &str = "2025-03-26";

/// 서버가 처음에 AI에게 건네는 안내 — 빈 상태에서 영상을 만드는 순서.
const INSTRUCTIONS: &str = "JSON 장면 문서(VideoDoc v1)를 MP4로 그리는 영상 엔진이다. 엔진이 그릴 수 있는 것이 곧 스키마라 문서에 코드·식을 넣지 않는다.\n\
순서: ① authoring_guide(시안 → 허락 → 템플릿 → 영상 순서와 쓰는 법)와 describe_schema(스키마·어휘)를 먼저 읽는다 — 요청마다 시안을 새로 만들고(장면 구성+장면마다 render_still) 사람이 허락하면 그 시안대로 문서·템플릿을 새로 짠다. 예시 문서를 골라 값만 바꾸지 않는다. 같은 모양을 자료만 바꿔 여러 번 찍을 때는 template_save → template_render ② 소재가 필요하면 가진 이미지·영상 주소를 sources에 쓰고, 영상 박자에 맞추려면 extract_beats로 박자를 본다(게임 소재가 필요할 때만 소재 도구 find_trailer → scout_trailer → fetch_clip, find_game_assets를 쓴다) ③ 문서를 쓰고 declarative_validate로 거른다 \
④ create_document로 1판을 등록하고 고칠 때마다 add_version으로 판을 쌓는다(revert_version으로 되돌린다) ⑤ render_still·compare_frames로 눈으로 확인한다 ⑥ render_submit → render_status를 부르다 COMPLETED면 videoUrl과 끝난 MP4의 로컬 경로 result.file.path를 받는다. \
화질·규격·제목은 get_settings가 한 번에 보여 주고, 규격은 create_document의 format, 화질은 render_submit의 quality, 제목·설명·태그는 문서의 meta로 정한다.";

fn tools() -> Value {
    let doc_or_id = json!({
        "document": {"type": "object", "description": "영상 문서(VideoDoc v1) JSON 전체. documentId와 함께 쓰지 않는다"},
        "documentId": {"type": "string", "description": "create_document로 등록한 문서 id. document 대신 쓴다"},
        "version": {"type": "integer", "description": "documentId의 판 번호(생략하면 최신 판)"}
    });
    let with = |extra: Value, required: Value| {
        let mut p = doc_or_id.as_object().unwrap().clone();
        for (k, v) in extra.as_object().unwrap() {
            p.insert(k.clone(), v.clone());
        }
        json!({"type": "object", "properties": p, "required": required})
    };
    json!([
        {"name": "describe_schema", "description": "영상 문서를 쓰기 전에 먼저 읽는다(쓰는 법은 authoring_guide도 먼저 읽는다) — JSON 스키마 전문(schema/videodoc.v1.schema.json)·그릴 수 있는 요소·효과·전환·모션 이름 목록·서체 경로·박자 참조 규칙·최소 예시·화질 단계와 규격 묶음. 엔진이 그릴 수 있는 것이 곧 스키마다.",
         "inputSchema": {"type": "object", "properties": {}}, "annotations": {"readOnlyHint": true}},
        {"name": "declarative_validate", "description": "영상 문서를 렌더 전에 검증한다(렌더 없음). 구조·소재 존재와 길이·서체 글리프(한글)·박스가 화면 안인지·박자 참조·id 중복을 모아 {ok, problems:[{path,message}]}로 돌려준다. ok면 frames·seconds·beats(박자 시각, 컷별 오차)·settings. 소재가 http 주소면 처음 한 번 내려받는다. document 또는 documentId.",
         "inputSchema": with(json!({"format": {"type": "string", "description": "document에 width·height·fps가 없을 때 채울 규격 이름: shorts-vertical|landscape|square"}}), json!([])), "annotations": {"readOnlyHint": true}},
        {"name": "render_still", "description": "영상의 한 시각(at, 초)을 PNG 한 장으로 그리고 그 시각에 보이는 요소별 화면 위치·크기(elements: id=<장면id>/<요소id>, x·y·w·h = 그 시각 실제 그려진 자리(모션·글자 폭 반영), box = 문서 원래 박스, drawn)를 낸다. 결과 확인용. 이미지가 함께 온다.",
         "inputSchema": with(json!({"at": {"type": "number", "description": "초"}}), json!(["at"])), "annotations": {"readOnlyHint": true}},
        {"name": "render_submit", "description": "렌더를 큐에 제출한다(검증을 통과해야 한다 — 문제는 오류 details). 응답의 id(job_id도 같은 값)를 render_status로 조회한다. quality는 'preview'|'standard'(기본)|'high' 또는 {name, x264Preset, crf}. upload {bucket, objectKey}를 주면 끝난 MP4를 autocastify 파일 저장소에 올려 result.file{id, contentUrl, url}로 준다(버킷은 미리 있어야 한다). 올리지 않아도 끝나면 result.file.path에 이 PC의 MP4 절대 경로가 있다. 문서의 meta(제목·설명·태그)는 렌더에 쓰이지 않는다. 코어를 따로 두고 잇는 환경이면 target(영문·숫자·._- 64자까지)으로 어느 코어에서 렌더할지 고른다 — 아니면 주지 않는다.",
         "inputSchema": with(json!({
            "target": {"type": "string"}, "quality": {"description": "화질 단계 이름 또는 {name, x264Preset, crf} 객체. 기본 standard(veryfast, crf 16)", "oneOf": [{"type": "string", "enum": ["preview", "standard", "high"]}, {"type": "object"}]},
            "upload": {"type": "object", "description": "결과를 파일 저장소에 올린다", "properties": {"bucket": {"type": "string"}, "objectKey": {"type": "string"}}, "required": ["bucket", "objectKey"]},
            "sourceRunId": {"type": "string"}, "sourceStep": {"type": "string"}}), json!([]))},
        {"name": "render_status", "description": "렌더 작업 하나의 상태(QUEUED·RENDERING·COMPLETED·FAILED·CANCELLED)·progress(0~1)·오류를 본다. COMPLETED면 videoUrl(REST 서버 기준 경로)과 result(렌더 시간·박자·파일)가 있다. 끝난 MP4의 이 PC 절대 경로는 result.file.path(크기 result.file.bytes) — 로컬 파일을 받는 다른 도구(영상 올리기 등)에 그대로 넘긴다. 파일은 엔진이 지우지 않는다(데이터 폴더 `renders/`). result.encode{device: gpu|cpu, encoder, fallbackReason}는 무엇으로 인코드했는지, result.timings{decodeSeconds, drawSeconds, encodeSeconds}는 단계별로 기다린 시간이다.",
         "inputSchema": {"type": "object", "properties": {"id": {"type": "string"}}, "required": ["id"]}, "annotations": {"readOnlyHint": true}},
        {"name": "job_status", "description": "렌더 작업을 여러 도구가 함께 쓰는 작업 조회 꼴로 본다 — {job_id, state(queued·running·done·failed·cancelled), progress(0~1), error?{cause,message}, result?}. 내용은 render_status와 같은 작업이고, done이면 result.file.path에 끝난 MP4의 이 PC 절대 경로, result.encode·result.timings에 인코드 장치(gpu|cpu)와 단계별 시간이 있다.",
         "inputSchema": {"type": "object", "properties": {"job_id": {"type": "string"}}, "required": ["job_id"]}, "annotations": {"readOnlyHint": true}},
        {"name": "render_list", "description": "렌더 작업 목록(최근 것이 앞). status로 거른다.",
         "inputSchema": {"type": "object", "properties": {"status": {"type": "string", "enum": ["QUEUED", "RENDERING", "COMPLETED", "FAILED", "CANCELLED"]}}}, "annotations": {"readOnlyHint": true}},
        {"name": "render_cancel", "description": "대기·진행 중인 작업만 취소한다. 끝난 작업의 결과는 지우지 않는다.",
         "inputSchema": {"type": "object", "properties": {"id": {"type": "string"}}, "required": ["id"]}},
        {"name": "inspect_result", "description": "완료된 렌더의 MP4를 검사한다 — 코덱·해상도·fps·프레임 수·길이·소리 스트림, 요청한 프레임 수와 맞는지(frameCountMatches), 검은 프레임·멈춘 구간(anomalies: 구간 시각·장면·intended — 소재 클립 없는 장면의 정지·검정이면 intended=true, 아니면 suspicious로 센다).",
         "inputSchema": {"type": "object", "properties": {"id": {"type": "string"}}, "required": ["id"]}, "annotations": {"readOnlyHint": true}},
        {"name": "get_timeline", "description": "영상 문서의 타임라인 요약 — 줄(lanes: scenes·elements/n·effects·audio/n)별 요소 목록(id=<장면id>/<요소id>, 종류, 시작·끝 초, 글자, 박스, 모션)과 박자 시각. 요소 id는 문서를 고쳐도 바뀌지 않는다.",
         "inputSchema": with(json!({}), json!([])), "annotations": {"readOnlyHint": true}},
        {"name": "get_settings", "description": "지금 판의 설정 전부 — width·height·fps·규격 이름·길이·장면 수·소리 트랙 수·meta(제목·설명·태그)·기본 화질, 그리고 고를 수 있는 화질 단계·규격 묶음 목록(catalog).",
         "inputSchema": with(json!({}), json!([])), "annotations": {"readOnlyHint": true}},
        {"name": "extract_beats", "description": "소재(파일 경로나 http 주소)의 소리에서 박자 시각(초, 소재 start 기준 상대)을 뽑는다. mode: auto(기본: 일정한 박자면 격자, 아니면 강한 타격점)|grid|onset. 못 뽑으면 beats가 null이다 — 문서의 beats.times에 시각을 직접 적는다. 컷·글자를 박자에 맞추려면 문서에서 untilBeat·onBeat 등으로 참조한다.",
         "inputSchema": {"type": "object", "properties": {"source": {"type": "string"}, "start": {"type": "number"}, "duration": {"type": "number"}, "mode": {"type": "string", "enum": ["auto", "grid", "onset"]}, "minConfidence": {"type": "number"}}, "required": ["source"]}, "annotations": {"readOnlyHint": true}},
        {"name": "authoring_guide", "description": "영상 문서를 쓰기 전에 먼저 읽는다 — 어떤 영상이든 쓰는 법(화면 채우기 cover·초점, 장면 수·길이·박자 맞춤, 전환·도형·이미지·가림막 글자의 쓰임, 숫자·그래프, 글자 크기·안전 영역)과 시안 → 허락 → 템플릿 → 영상 순서. 요소·효과 쓰임 예시 문서(usageExamples)가 딸려 오지만 고르거나 채워 쓰는 틀이 아니다. 정본은 이 도구 하나다.",
         "inputSchema": with(json!({}), json!([])), "annotations": {"readOnlyHint": true}},
        {"name": "template_save", "description": "시안을 사람이 허락한 뒤, 그 시안대로 새로 만든 영상 문서를 템플릿으로 저장한다. 문서 글자 값 어디든 자료 자리 {{이름}}을 둔다(값 전체가 \"{{이름}}\"이면 숫자·참거짓 그대로). 같은 모양으로 반복되는 장면은 repeatScene에 그 장면 id를 주면 행(rows)마다 복제되고, 그 장면 안에서 {{_index}}(1부터)를 쓴다. sample {data, rows}(견본 자료)로 채운 문서가 검증을 통과해야 저장된다. 템플릿은 본보기가 아니라 이 시안 전용으로 만든다.",
         "inputSchema": {"type": "object", "properties": {"name": {"type": "string", "description": "영문·숫자·-·_"}, "description": {"type": "string"}, "document": {"type": "object", "description": "자료 자리를 둔 영상 문서"}, "repeatScene": {"type": "string"}, "sample": {"type": "object", "properties": {"data": {"type": "object"}, "rows": {"type": "array", "items": {"type": "object"}}}}, "format": {"type": "string"}}, "required": ["name", "document", "sample"]}},
        {"name": "template_list", "description": "저장한 템플릿 목록(이름·설명·채울 자료 자리 params·repeatScene).",
         "inputSchema": {"type": "object", "properties": {}}, "annotations": {"readOnlyHint": true}},
        {"name": "template_get", "description": "템플릿 하나(문서·params·견본 자료)를 읽는다.",
         "inputSchema": {"type": "object", "properties": {"template": {"type": "string"}}, "required": ["template"]}, "annotations": {"readOnlyHint": true}},
        {"name": "template_fill", "description": "템플릿에 자료(data 공통 값, rows 반복 행)를 넣어 영상 문서를 만들고 검증한다(렌더 없음). 자료가 모자라면 MISSING_DATA와 빠진 이름을 낸다.",
         "inputSchema": {"type": "object", "properties": {"template": {"type": "string"}, "data": {"type": "object"}, "rows": {"type": "array", "items": {"type": "object"}}, "format": {"type": "string"}}, "required": ["template"]}, "annotations": {"readOnlyHint": true}},
        {"name": "template_render", "description": "템플릿에 자료를 넣어 문서를 등록하고 렌더를 제출한다 — 응답의 job_id를 render_status로 조회한다(긴 일 — 끝난 MP4의 경로는 render_status COMPLETED의 result.file.path). quality·upload는 render_submit과 같다. 끝나면 inspect_result로 검사한다. 코어를 따로 두고 잇는 환경이면 target(영문·숫자·._- 64자까지)으로 어느 코어에서 렌더할지 고른다 — 아니면 주지 않는다.",
         "inputSchema": {"type": "object", "properties": {"template": {"type": "string"}, "data": {"type": "object"}, "rows": {"type": "array", "items": {"type": "object"}}, "format": {"type": "string"}, "target": {"type": "string"}, "quality": {}, "upload": {"type": "object"}}, "required": ["template"]}},
        {"name": "find_trailer", "description": "[소재 도구 — 게임·영화 예고편이 필요할 때] 작품 제목으로 공식 YouTube 예고편(videoId)을 찾는다(autocastify 연동 API). 제목만 줘도 주요 제작·유통사 채널에서 찾는다 — NOT_FOUND면 makerNames(제작·유통사 영문 이름)나 channelIds를 준다. 결과의 videoId를 먼저 scout_trailer에 줘 쓸 만한 구간 후보를 본 뒤 fetch_clip에 준다(예고편 앞은 제작사 로고·검은 도입이라 in:0을 그대로 쓰지 않는다).",
         "inputSchema": {"type": "object", "properties": {"title": {"type": "string"}, "season": {"type": "string"}, "makerNames": {"type": "array", "items": {"type": "string"}, "description": "제작·유통사 이름들(영상 채널 이름과 정규화해 일치, 최대 10)"}, "channelIds": {"type": "array", "items": {"type": "string"}, "description": "공식 YouTube 채널 id(UC…) 목록 — 주면 makerNames보다 우선"}, "key": {"type": "string", "description": "캐시 키 `<출처>:<작품 키>`(생략하면 제목으로 만든다)"}}, "required": ["title"]}, "annotations": {"readOnlyHint": true}},
        {"name": "scout_trailer", "description": "[소재 도구 — 예고편 소재] 예고편 한 편(videoId)의 쓸 만한 구간 후보와 건너뛸 구간(제작사 로고·등급 표시·검은 도입·끝 카드)을 잰 값(밝기·움직임·컷 밀도·소리 세기)으로 돌려주고, 후보 프레임을 모은 접촉 시트(그림 한 장, url·이미지)를 함께 준다. fetch_clip 전에 먼저 부른다 — 후보의 start·duration을 fetch_clip에 그대로 주고, 장면마다 다른 후보를 써 여러 구간을 나눠 쓴다. 영상 전체는 낮은 화질(기본 360p)로 한 번만 받아 캐시한다(같은 영상은 다시 받지 않는다). 후보는 길이 length(기본 5초)·개수 max(기본 5). source(파일·주소)를 주면 videoId 대신 그것을 훑는다. 시험 영상은 로컬 확인용이다.",
         "inputSchema": {"type": "object", "properties": {"videoId": {"type": "string", "description": "find_trailer 결과의 videoId"}, "source": {"type": "string", "description": "videoId 대신 훑을 파일 경로·http 주소"}, "length": {"type": "number", "description": "후보 길이(초) 1~20, 기본 5"}, "max": {"type": "integer", "description": "후보 수 1~10, 기본 5"}, "maxHeight": {"type": "integer", "description": "훑어볼 사본 화질(기본 360)"}, "scanSeconds": {"type": "number", "description": "앞에서부터 훑을 길이(초, 기본 300)"}, "sheet": {"type": "boolean", "description": "false면 접촉 시트를 만들지 않는다"}}}, "annotations": {"readOnlyHint": true}},
        {"name": "fetch_clip", "description": "[소재 도구] 예고편이면 먼저 scout_trailer로 구간 후보를 보고 그 start·duration을 준다 — start 0(in:0)을 그대로 쓰면 제작사 로고·검은 도입만 담긴다. YouTube 영상의 한 구간(start초부터 duration초)을 받아 파일 저장소 버킷(bucket으로 고른다, 생략하면 엔진 기본 버킷)에 올리고 소재 주소(videoUrl)를 돌려준다. 그 주소를 문서의 sources.<이름>.path에 그대로 쓴다. 같은 objectKey가 있으면 다시 받지 않는다. 시험 영상은 로컬 확인용이다 — 유튜브·사이트에 올리지 않는다.",
         "inputSchema": {"type": "object", "properties": {"videoId": {"type": "string"}, "start": {"type": "number"}, "duration": {"type": "number"}, "bucket": {"type": "string"}, "objectKey": {"type": "string"}, "maxHeight": {"type": "integer"}}, "required": ["videoId", "duration"]}},
        {"name": "find_game_assets", "description": "[소재 도구 — 게임 소재가 필요할 때] 게임 하나의 로고(배경 투명 PNG)·배너·히어로·스크린샷·대표 색을 스팀 공개 상점에서 받아 파일 저장소에 올리고 주소(url)를 돌려준다(autocastify 연동 API). appid(스팀) 또는 name(스팀 상점 이름과 같은 것만 — 콘솔 전용·번역 이름은 NOT_FOUND라 appid를 준다) 중 하나가 필요하다. 결과의 logo·screenshots[].url을 문서 sources.<이름>(kind: image)의 path에 그대로 쓰고 image 요소로 얹는다. hasAlpha가 true인 것이 배경 없는 로고다. logo가 없으면 missing에 까닭이 오니 banner를 쓰되 가장자리를 녹인다. 저작권은 판정하지 않는다(notice) — 시험 영상은 로컬 확인용이다.",
         "inputSchema": {"type": "object", "properties": {"appid": {"type": "string", "description": "스팀 appid(숫자). 이름과 함께 주면 appid가 우선"}, "name": {"type": "string", "description": "게임 이름 — 스팀 상점 이름과 같아야 한다"}, "screenshotLimit": {"type": "integer", "description": "받을 스크린샷 수 상한(기본 6, 최대 20)"}, "refresh": {"type": "boolean", "description": "true면 캐시를 무시하고 다시 받는다"}}}, "annotations": {"readOnlyHint": false}},
        {"name": "create_document", "description": "새 영상 문서를 등록한다(1판). 쓰기 전에 authoring_guide를 먼저 읽는다. 검증을 통과해야 한다. format(shorts-vertical|landscape|square)을 주면 문서에 없는 width·height·fps를 그 규격으로 채운다. 응답의 id(documentId)로 판을 쌓는다.",
         "inputSchema": {"type": "object", "properties": {"name": {"type": "string"}, "document": {"type": "object"}, "format": {"type": "string"}, "note": {"type": "string"}}, "required": ["name", "document"]}},
        {"name": "add_version", "description": "등록한 문서에 새 판(2판·3판…)을 쌓는다. document는 문서 전체다(바뀐 부분만이 아니다). 검증을 통과해야 한다. 앞 판은 그대로 남는다.",
         "inputSchema": {"type": "object", "properties": {"documentId": {"type": "string"}, "document": {"type": "object"}, "format": {"type": "string"}, "note": {"type": "string"}}, "required": ["documentId", "document"]}},
        {"name": "revert_version", "description": "앞 판으로 되돌린다 — toVersion(없으면 최신 바로 앞 판)의 내용을 새 판으로 한 번 더 쌓는다. 이력은 지워지지 않는다.",
         "inputSchema": {"type": "object", "properties": {"documentId": {"type": "string"}, "toVersion": {"type": "integer"}}, "required": ["documentId"]}},
        {"name": "get_document", "description": "등록한 문서의 한 판(생략하면 최신)과 판 이력을 읽는다.",
         "inputSchema": {"type": "object", "properties": {"documentId": {"type": "string"}, "version": {"type": "integer"}}, "required": ["documentId"]}, "annotations": {"readOnlyHint": true}},
        {"name": "list_documents", "description": "등록한 문서 목록(최근 수정이 앞).",
         "inputSchema": {"type": "object", "properties": {}}, "annotations": {"readOnlyHint": true}},
        {"name": "compare_frames", "description": "같은 시각(at, 초)의 프레임을 두 판에서 전·후로 뽑는다(before 기본: after 바로 앞 판, after 기본: 최신 판). 이미지 두 장이 함께 온다.",
         "inputSchema": {"type": "object", "properties": {"documentId": {"type": "string"}, "at": {"type": "number"}, "before": {"type": "integer"}, "after": {"type": "integer"}}, "required": ["documentId", "at"]}, "annotations": {"readOnlyHint": true}}
    ])
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn base64(b: &[u8]) -> String {
    let mut o = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        o.push(B64[(n >> 18) as usize & 63] as char);
        o.push(B64[(n >> 12) as usize & 63] as char);
        o.push(if c.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        o.push(if c.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    o
}

/// base64 → 바이트(표준 알파벳, 공백·줄바꿈은 건너뛴다). 틀린 글자가 있으면 None.
pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' | b' ' => continue,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

fn image(path: &str) -> Option<Value> {
    std::fs::read(path).ok().map(|b| json!({"type": "image", "data": base64(&b), "mimeType": "image/png"}))
}

fn text(v: &Value) -> Value {
    json!({"type": "text", "text": serde_json::to_string_pretty(v).unwrap_or_default()})
}

/// 도구 하나를 부른다. 성공이면 content 목록, 실패면 공통 에러 페이로드.
fn call(ctx: &Ctx, name: &str, a: &Value) -> ApiResult<Vec<Value>> {
    let id = |a: &Value| a.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
    Ok(match name {
        "describe_schema" => vec![text(&ops::describe())],
        "authoring_guide" => vec![text(&ops::authoring_guide())],
        "declarative_validate" => vec![text(&ops::validate(ctx, a)?)],
        "render_still" => {
            let (v, path) = ops::frame(ctx, a)?;
            let mut c = vec![text(&v)];
            c.extend(image(&path));
            c
        }
        "render_submit" => {
            let mut job = ops::submit_render(ctx, a)?;
            job["job_id"] = job["id"].clone();
            vec![text(&job)]
        }
        "job_status" => vec![text(&ops::job_status(ctx, a)?)],
        "render_status" => vec![text(&ctx.jobs.get(&id(a))?)],
        "render_list" => vec![text(&ctx.jobs.list(a.get("status").and_then(|v| v.as_str())))],
        "render_cancel" => vec![text(&ctx.jobs.cancel(&id(a))?)],
        "inspect_result" => vec![text(&ops::inspect_render(ctx, &id(a))?)],
        "get_timeline" => vec![text(&ops::timeline_of(ctx, a)?)],
        "get_settings" => vec![text(&ops::settings_of(ctx, a)?)],
        "extract_beats" => vec![text(&ops::beats(ctx, a)?)],
        "find_trailer" => vec![text(&ops::find_trailer(ctx, a)?)],
        "scout_trailer" => {
            let (v, png) = ops::scout_trailer(ctx, a)?;
            let mut c = vec![text(&v)];
            c.extend(png.as_deref().and_then(image));
            c
        }
        "fetch_clip" => vec![text(&ops::fetch_clip(ctx, a)?)],
        "find_game_assets" => vec![text(&ops::find_game_assets(ctx, a)?)],
        "template_save" => vec![text(&ops::template_save(ctx, a)?)],
        "template_list" => vec![text(&ops::template_list(ctx)?)],
        "template_get" => vec![text(&ops::template_get(ctx, a)?)],
        "template_fill" => vec![text(&ops::template_fill(ctx, a)?)],
        "template_render" => vec![text(&ops::template_render(ctx, a)?)],
        "create_document" => vec![text(&ops::document_create(ctx, a)?)],
        "add_version" => vec![text(&ops::document_add_version(ctx, a)?)],
        "revert_version" => vec![text(&ops::document_revert(ctx, a)?)],
        "get_document" => vec![text(&ops::document_get(ctx, a)?)],
        "list_documents" => vec![text(&ops::document_list(ctx)?)],
        "compare_frames" => {
            let (v, paths) = ops::compare(ctx, a)?;
            let mut c = vec![text(&v)];
            c.extend(paths.iter().filter_map(|p| image(p)));
            c
        }
        _ => return Err(crate::util::ApiError::bad("UNKNOWN_TOOL", format!("없는 도구: {name}"))),
    })
}

/// JSON-RPC 메시지 하나를 처리한다. 알림(id 없음)이면 None.
pub fn handle(ctx: &Ctx, msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(|m| m.as_str()).unwrap_or("");
    let reply = |result: Value| id.clone().map(|id| json!({"jsonrpc": "2.0", "id": id, "result": result}));
    let fail = |code: i64, message: String| id.clone().map(|id| json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}}));
    match method {
        "initialize" => reply(json!({
            "protocolVersion": PROTOCOL,
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {"name": "autocastify-video", "version": env!("CARGO_PKG_VERSION")},
            "instructions": INSTRUCTIONS,
        })),
        "ping" => reply(json!({})),
        "tools/list" => reply(json!({"tools": tools()})),
        "tools/call" => {
            let p = msg.get("params").cloned().unwrap_or(Value::Null);
            let name = p.get("name").and_then(|n| n.as_str()).unwrap_or("");
            let args = p.get("arguments").cloned().filter(|a| a.is_object()).unwrap_or_else(|| json!({}));
            reply(match call(ctx, name, &args) {
                Ok(content) => json!({"content": content}),
                Err(e) => json!({"isError": true, "content": [text(&e.body())]}),
            })
        }
        m if m.starts_with("notifications/") => None,
        "" => fail(-32600, "method가 없다".into()),
        m => fail(-32601, format!("모르는 method: {m}")),
    }
}

/// 표준입출력 MCP — 줄마다 JSON-RPC 한 개.
pub fn stdio(ctx: &Ctx) -> anyhow::Result<()> {
    use std::io::{BufRead, Write};
    if ctx.engine.is_local() {
        crate::media::warm_device();
    }
    let out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<Value>(&line) {
            Ok(m) => handle(ctx, &m),
            Err(e) => Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": e.to_string()}})),
        };
        if let Some(r) = resp {
            let mut o = out.lock();
            writeln!(o, "{r}")?;
            o.flush()?;
        }
    }
    Ok(())
}
