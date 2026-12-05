# autocastify-video

JSON 장면 문서 하나에서 게임 소개 영상 수준의 MP4를 화면 없이 직접 그리는 네이티브 합성 엔진. autocastify와 HTTP로 연동하며 Remotion과 병행하다가 새 엔진이 다 맡으면 Remotion을 대체한다.

- 설계: [docs/design.md](docs/design.md)
- 기준 영상 기법 표(완료 기준): [docs/reference-techniques.md](docs/reference-techniques.md)
- 작업 계획: [docs/tasks/README.md](docs/tasks/README.md)

상태: 설계 단계. 엔진 구현은 Rust 툴체인·ffmpeg 설치 뒤 시작한다.
