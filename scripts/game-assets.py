#!/usr/bin/env python3
"""엔진 MCP 도구 find_game_assets로 게임 소재(로고·스크린샷)를 찾아 결과 JSON을 찍는다.

    game-assets.py <스팀 appid 또는 게임 이름> [스크린샷 수]

임시 엔진 서버(`video serve --port 0 --mcp-port 0`)를 띄워 MCP(`POST /mcp`, tools/call)만으로 부르고 끝나면 내린다.
연동 앱 주소는 환경 변수 AUTOCAST_INTEGRATION_URL(기본 http://127.0.0.1:3360). 결과는 연동 API 응답 그대로다(logo·banner·hero·screenshots[]·colors·missing).
숫자만 주면 appid, 아니면 이름으로 찾는다. 못 찾으면 종료 코드 3.
"""
import json
import os
import subprocess
import sys
import tempfile
import urllib.request

root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
who = sys.argv[1]
limit = int(sys.argv[2]) if len(sys.argv) > 2 else 6
args = {"screenshotLimit": limit}
args["appid" if who.isdigit() else "name"] = who

data = tempfile.mkdtemp(prefix="video-assets-")
proc = subprocess.Popen(
    [root + "/engine/target/release/video", "serve", "--port", "0", "--mcp-port", "0", "--base", root, "--data", data],
    stderr=subprocess.PIPE, text=True,
)
try:
    mcp = None
    for line in proc.stderr:
        if line.startswith("MCP"):
            mcp = line.strip().split("127.0.0.1:")[1].split("/")[0]
            break
    if not mcp:
        sys.exit("엔진 서버가 MCP 포트를 알리지 않았다")
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "find_game_assets", "arguments": args}}).encode()
    req = urllib.request.Request(f"http://127.0.0.1:{mcp}/mcp", body, {"Content-Type": "application/json"})
    res = json.load(urllib.request.urlopen(req, timeout=180))["result"]
    text = res["content"][0]["text"]
    if res.get("isError"):
        sys.exit("find_game_assets 실패: " + text)
    out = json.loads(text)
    print(json.dumps(out, ensure_ascii=False))
    sys.exit(0 if out.get("status") == "FOUND" else 3)
finally:
    proc.terminate()
    proc.wait()
