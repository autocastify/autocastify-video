import { setupServer } from 'msw/node';

/** 테스트용 가짜 엔진 — 각 테스트가 `server.use(...)`로 응답을 세운다. */
export const server = setupServer();
