/**
 * @author Seok Kyun. Choi.
 * @since 2026-12-06
 */
import { keepPreviousData, useQuery } from '@tanstack/react-query';
import { ApiError, requestJson } from './http.js';
import type { Frame, Pick, Timeline, VideoSettings } from './model.js';
import { toSelections } from './model.js';

const EDITOR = 'video/apis/editor';
const ENGINE = 'video/apis';

/** AI의 번호별 결과 한 줄이다. */
export interface ItemResult {
  n: number;
  status: 'done' | 'failed' | 'ask';
  detail: string;
}

/** 전후 프레임 한 시각이다. */
export interface ComparedFrames {
  at: number;
  before: { url: string; version: number };
  after: { url: string; version: number };
}

/** 결과 말에 실린 구조다. */
export interface ResultPayload {
  documentId: string | null;
  version: number | null;
  previousVersion: number | null;
  settings?: string;
  items: ItemResult[];
  compare: ComparedFrames[];
}

/** 사람 말에 실린 구조다 — 보낼 때 붙인 고른 곳. */
export interface UserPayload {
  selections: Array<Omit<Pick, 'label'>>;
  at: number | null;
}

export interface ChatMessage {
  id: number;
  role: 'user' | 'assistant';
  kind: 'text' | 'status' | 'result' | 'error';
  content: string;
  payload: unknown;
  createdAt: string;
}

export interface ChatState {
  running: boolean;
  documentId: string | null;
  version: number | null;
  messages: ChatMessage[];
}

export interface ThreadSummary {
  thread: string;
  documentId: string | null;
  title: string;
  messages: number;
  updatedAt: string;
}

export const editorKeys = {
  engine: ['video-editor', 'engine'] as const,
  threads: ['video-editor', 'threads'] as const,
  chat: (thread: string) => ['video-editor', 'chat', thread] as const,
  settings: (doc: string | null, tick: number) => ['video-editor', 'settings', doc, tick] as const,
  timeline: (doc: string | null, version: number | null) => ['video-editor', 'timeline', doc, version] as const,
  frame: (doc: string | null, version: number | null, at: number) => ['video-editor', 'frame', doc, version, at] as const,
};

/** 엔진 상태와 모델을 부를 수 있는지다. `modelReady`를 모르는 엔진의 응답은 되는 것으로 본다. */
export interface EngineStatus {
  up: boolean;
  modelReady?: boolean;
  modelReason?: string | null;
}

/** 영상 엔진이 떠 있는가 — 연동 앱이 대신 확인한다. 연동 앱을 못 부르면 꺼진 것으로 본다. */
export function useEngineStatus() {
  return useQuery({
    queryKey: editorKeys.engine,
    refetchInterval: 10_000,
    queryFn: async (): Promise<EngineStatus> => {
      try {
        return await requestJson<EngineStatus>(`${EDITOR}/engine`);
      } catch {
        return { up: false };
      }
    },
  });
}

/** 영상 목록 — 채팅 밖에서 만든 문서도 나오도록 10초마다 다시 읽는다. */
export function useThreads() {
  return useQuery({ queryKey: editorKeys.threads, refetchInterval: 10_000, queryFn: () => requestJson<ThreadSummary[]>(`${EDITOR}/threads`) });
}

/** 대화 말 — AI가 일하는 동안(`running`) 1.5초마다 다시 읽는다. */
export function useChat(thread: string) {
  return useQuery({
    queryKey: editorKeys.chat(thread),
    refetchInterval: (query) => (query.state.data?.running ? 1_500 : false),
    queryFn: () => requestJson<ChatState>(`${EDITOR}/threads/${encodeURIComponent(thread)}/messages`),
  });
}

/** 말을 보낸다 — 고른 곳은 번호·요소 id·시각·위치·지금 값으로 간다. */
export async function sendMessage(thread: string, text: string, picks: Pick[], at: number): Promise<void> {
  await requestJson(`${EDITOR}/threads/${encodeURIComponent(thread)}/messages`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ text, at, selections: toSelections(picks) }),
  });
}

/** 앞 판으로 되돌린다 — 엔진이 앞 판 내용을 새 판으로 쌓는다(이력은 지워지지 않는다). */
export async function revertDocument(documentId: string): Promise<void> {
  await requestJson(`${ENGINE}/documents/${encodeURIComponent(documentId)}/revert`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: '{}' });
}

export function useSettings(documentId: string | null, tick: number) {
  return useQuery({
    queryKey: editorKeys.settings(documentId, tick),
    enabled: documentId !== null,
    queryFn: () => requestJson<VideoSettings>(`${ENGINE}/documents/${encodeURIComponent(documentId!)}/settings`),
  });
}

export function useTimeline(documentId: string | null, version: number | null) {
  return useQuery({
    queryKey: editorKeys.timeline(documentId, version),
    enabled: documentId !== null && version !== null,
    queryFn: () => requestJson<Timeline>(`${ENGINE}/documents/${encodeURIComponent(documentId!)}/timeline?version=${version}`),
  });
}

/** 한 시각의 프레임(엔진이 그린다) — 시각은 호출하는 쪽이 칸에 맞춰 넘기고, 새 프레임이 올 때까지 앞 프레임을 보인다. */
export function useFrame(documentId: string | null, version: number | null, at: number) {
  return useQuery({
    queryKey: editorKeys.frame(documentId, version, at),
    enabled: documentId !== null && version !== null,
    placeholderData: keepPreviousData,
    staleTime: Infinity,
    queryFn: () =>
      requestJson<Frame>(`${ENGINE}/frames`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ documentId, version, at }),
      }),
  });
}

/** 서버가 돌려준 코드로 엔진이 꺼졌는지 가린다. */
export const isEngineDown = (error: unknown): boolean => error instanceof ApiError && (error.status === 503 || error.status === 502 || error.status === 504);

/** 엔진 렌더 작업 중 편집기가 쓰는 것이다. */
export interface RenderJob {
  id: string;
  status: 'QUEUED' | 'RENDERING' | 'COMPLETED' | 'FAILED' | 'CANCELLED';
  videoUrl?: string;
  error?: string | null;
  /** 끝난 작업의 결과 — `encode`는 이 필드가 생기기 전의 작업에는 없다. */
  result?: { renderSeconds?: number; encode?: { device: 'gpu' | 'cpu' } } | null;
}

const wait = (ms: number, signal: AbortSignal): Promise<void> =>
  new Promise((resolve, reject) => {
    const timer = setTimeout(resolve, ms);
    signal.addEventListener('abort', () => {
      clearTimeout(timer);
      reject(new DOMException('aborted', 'AbortError'));
    });
  });

/** 미리보기 화질 렌더를 제출하고 끝날 때까지 기다린다 — 판마다 한 번이다. 끝나면 `videoUrl`로 소리 나는 영상을 재생한다. */
export function usePreviewRender(documentId: string | null, version: number | null) {
  return useQuery({
    queryKey: ['video-editor', 'preview-render', documentId, version] as const,
    enabled: documentId !== null && version !== null,
    staleTime: Infinity,
    gcTime: 10 * 60_000,
    retry: false,
    queryFn: async ({ signal }): Promise<RenderJob> => {
      let job = await requestJson<RenderJob>(`${ENGINE}/renders`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ documentId, version, quality: 'preview' }),
        signal,
      });
      while (job.status === 'QUEUED' || job.status === 'RENDERING') {
        await wait(1_000, signal);
        job = await requestJson<RenderJob>(`${ENGINE}/renders/${encodeURIComponent(job.id)}`, { signal });
      }
      if (job.status !== 'COMPLETED') throw new Error(job.error || '미리보기 영상을 만들지 못했다.');
      return job;
    },
  });
}

/** 결과 검사의 검은·멈춘 구간 한 곳이다. */
export interface Anomaly {
  start: number;
  end: number;
  scene?: string | null;
  intended: boolean;
}

/** 끝난 렌더의 이상 구간 — 의도가 아닌 것(suspicious)만 센다. */
export function useAnomalies(renderId: string | null) {
  return useQuery({
    queryKey: ['video-editor', 'inspection', renderId] as const,
    enabled: renderId !== null,
    staleTime: Infinity,
    retry: false,
    queryFn: async (): Promise<Anomaly[]> => {
      const body = await requestJson<{ anomalies?: { black?: Anomaly[]; frozen?: Anomaly[] } }>(`${ENGINE}/renders/${encodeURIComponent(renderId!)}/inspection`);
      return [...(body.anomalies?.black ?? []), ...(body.anomalies?.frozen ?? [])].filter((a) => !a.intended).sort((a, b) => a.start - b.start);
    },
  });
}
