# 시험 소재

`fixture-testsrc.mp4`는 ffmpeg 시험 영상(게임 영상이 아니다 — 엔진 동작 확인용)이다. 만든 명령:

    ffmpeg -f lavfi -i "testsrc2=size=1920x1080:rate=30:duration=10" -pix_fmt yuv420p testdata/fixture-testsrc.mp4

`intro-first.json`은 `examples/`의 문서를 시스템 서체·시험 소재로 바꾼 것, `bad.json`은 검증이 거절해야 하는 문서다.
