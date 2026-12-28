/**
 * @author Seok Kyun. Choi.
 * @since 2026-12-06
 */
import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { createEvent, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { http, HttpResponse } from 'msw';
import { describe, expect, it, vi } from 'vitest';
import { server } from './mocks.js';
import { VideoEditor } from './VideoEditor.js';

// jsdom은 영상 재생을 구현하지 않는다.
HTMLMediaElement.prototype.pause = () => {};
HTMLMediaElement.prototype.play = () => Promise.resolve();

const title = { box: { x: 60, y: 800, w: 960, h: 240 }, element: 'title', end: 3, id: 's1/title', kind: 'text', scene: 's1', start: 0.5, text: '안녕 모험' };

/** 엔진·연동 앱 응답을 한 번에 세운다 — `up`이 거짓이면 엔진이 꺼진 것이다. */
function serve({ up, withVideo, sent, ready = false, prefix = '' }: { up: boolean; withVideo: boolean; sent?: unknown[]; ready?: boolean; prefix?: string }) {
  const EDITOR = `${prefix}/video/apis/editor`;
  const ENGINE = `${prefix}/video/apis`;
  server.use(
    http.get(`${EDITOR}/engine`, () => HttpResponse.json({ up })),
    http.get(`${EDITOR}/threads`, () => HttpResponse.json([])),
    http.get(`${EDITOR}/threads/:thread/messages`, () =>
      HttpResponse.json({
        running: false,
        documentId: withVideo ? 'd1' : null,
        version: withVideo ? 2 : null,
        messages: withVideo
          ? [
              { id: 1, role: 'user', kind: 'text', content: '글자를 키워줘', payload: { selections: [], at: null }, createdAt: '2026-12-06T00:00:00Z' },
              { id: 2, role: 'assistant', kind: 'status', content: '새 판 쌓기 ✓', payload: null, createdAt: '2026-12-06T00:00:01Z' },
              {
                id: 3,
                role: 'assistant',
                kind: 'result',
                content: '고쳤습니다.',
                payload: { documentId: 'd1', version: 2, previousVersion: 1, items: [{ n: 1, status: 'done', detail: '크기 96→120' }], compare: [{ at: 2, before: { url: '/video/apis/files/frames/b.png', version: 1 }, after: { url: '/video/apis/files/frames/a.png', version: 2 } }] },
                createdAt: '2026-12-06T00:00:02Z',
              },
            ]
          : [],
      }),
    ),
    http.post(`${EDITOR}/threads/:thread/messages`, async ({ request }) => {
      sent?.push(await request.json());
      return HttpResponse.json({ accepted: true, messageId: 9 }, { status: 202 });
    }),
    http.get(`${ENGINE}/documents/d1/settings`, () => HttpResponse.json({ version: 2, format: 'shorts-vertical', width: 1080, height: 1920, fps: 30, seconds: 3, quality: { name: 'standard' }, meta: { title: '모험' } })),
    http.get(`${ENGINE}/documents/d1/timeline`, () => HttpResponse.json({ documentId: 'd1', version: 2, seconds: 3, fps: 30, width: 1080, height: 1920, beats: { times: [] }, lanes: [{ id: 'elements/0', label: '요소 1', items: [title] }] })),
    http.post("/video/apis/frames", () => HttpResponse.json({ at: 0, url: '/video/apis/files/frames/f.png', version: 2, width: 1080, height: 1920, elements: [{ id: 's1/title', kind: 'text', text: '안녕 모험', x: 60, y: 800, w: 960, h: 240 }] })),
    http.post(`${ENGINE}/renders`, () => HttpResponse.json({ id: 'r1', status: ready ? 'COMPLETED' : 'QUEUED', ...(ready ? { videoUrl: '/video/apis/renders/r1/video' } : {}) }, { status: 202 })),
    http.get(`${ENGINE}/renders/r1`, () => HttpResponse.json(ready ? { id: 'r1', status: 'COMPLETED', videoUrl: '/video/apis/renders/r1/video' } : { id: 'r1', status: 'RENDERING' })),
    http.get(`${ENGINE}/renders/r1/inspection`, () => HttpResponse.json({ anomalies: { black: [{ start: 1.2, end: 1.8, intended: false }], frozen: [{ start: 2, end: 3, intended: true }] } })),
    http.get(`${prefix}/video/apis/files/frames/:name`, () => new HttpResponse(null, { status: 204 })),
  );
}

function renderEditor(path = '/') {
  window.history.replaceState(null, '', `${path}?t=th1`);
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  return render(
    <QueryClientProvider client={client}>
        <VideoEditor />
    </QueryClientProvider>,
  );
}

/** jsdom의 포인터 이벤트는 좌표를 받지 않아 값을 직접 심는다. */
function pointer(element: HTMLElement, type: 'pointerDown' | 'pointerMove' | 'pointerUp', x: number, y: number) {
  const event = createEvent[type](element, { pointerId: 1 });
  Object.defineProperty(event, 'clientX', { value: x });
  Object.defineProperty(event, 'clientY', { value: y });
  fireEvent(element, event);
}

/** 모니터 화면의 크기를 270x480으로 만든다(jsdom은 크기가 0이다). */
function sizeScreen(element: HTMLElement) {
  element.getBoundingClientRect = () => ({ left: 0, top: 0, width: 270, height: 480, right: 270, bottom: 480, x: 0, y: 0, toJSON: () => ({}) });
}

describe('영상 편집기', () => {
  it('엔진이 꺼져 있으면 깨지지 않고 「엔진이 꺼져 있다」를 보이며 보내기를 막는다', async () => {
    serve({ up: false, withVideo: false });
    renderEditor();
    expect(await screen.findByRole('alert')).toHaveTextContent('영상 엔진이 꺼져 있다');
    expect(screen.getByRole('button', { name: '보내기' })).toBeDisabled();
    expect(screen.getByLabelText('영상 편집 말')).toBeDisabled();
    // 빈 줄은 그대로 그려진다.
    expect(screen.getByText('배경 영상')).toBeInTheDocument();
  });

  it('빈 상태에서는 말만 적어 보낸다 — 고른 곳 없이 영상 전체에 대한 말', async () => {
    const sent: unknown[] = [];
    serve({ up: true, withVideo: false, sent });
    renderEditor();
    await waitFor(() => expect(screen.getByLabelText('영상 편집 말')).toBeEnabled());
    fireEvent.change(screen.getByLabelText('영상 편집 말'), { target: { value: '모험 소개 영상 만들어줘' } });
    fireEvent.click(screen.getByRole('button', { name: '보내기' }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toMatchObject({ text: '모험 소개 영상 만들어줘', selections: [] });
  });

  it('머리줄에 설정 한 줄이 늘 보이고, 답에는 새 판·번호별 결과·전후 프레임·되돌리기가 온다', async () => {
    serve({ up: true, withVideo: true });
    renderEditor();
    expect(await screen.findByTestId('ve-settings')).toHaveTextContent('세로 1080x1920 · 30프레임 · 화질 보통 · 제목 「모험」');
    const result = await screen.findByTestId('ve-result');
    expect(result).toHaveTextContent('2판');
    expect(result).toHaveTextContent('고침');
    expect(result).toHaveTextContent('크기 96→120');
    expect(await screen.findByTestId('ve-compare')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: '앞 판으로 되돌리기' })).toBeInTheDocument();
  });

  it('타임라인 막대와 화면 영역을 고르면 입력칸에 같은 번호로 붙고, 보낼 때 요소 id·시각·위치·지금 값이 간다', async () => {
    const sent: unknown[] = [];
    serve({ up: true, withVideo: true, sent });
    renderEditor();
    const clip = await screen.findByTitle(/s1\/title/);
    pointer(clip, 'pointerDown', 100, 0);
    pointer(clip, 'pointerUp', 100, 0);
    expect(await screen.findByTestId('ve-pick-1')).toHaveTextContent('① 글자 「안녕 모험」');
    expect(clip.className).toContain('picked');

    // 화면의 빈 자리를 끌어 영역을 고른다 — 요소(y 800~1040)를 피해 위쪽.
    const monitor = await screen.findByTestId('ve-screen');
    sizeScreen(monitor);
    await waitFor(() => expect(monitor.querySelector('img')).not.toBeNull());
    pointer(monitor, 'pointerDown', 27, 48);
    pointer(monitor, 'pointerMove', 135, 144);
    pointer(monitor, 'pointerUp', 135, 144);
    expect(await screen.findByTestId('ve-pick-2')).toHaveTextContent('② 화면 영역');
    expect(screen.getByTestId('ve-sel-2')).toBeInTheDocument();
    // 요소 ①은 지금 프레임에 보이므로 화면에도 같은 번호 테두리가 있다.
    expect(screen.getByTestId('ve-sel-1')).toBeInTheDocument();

    fireEvent.change(screen.getByLabelText('영상 편집 말'), { target: { value: '크게, 그리고 밝게' } });
    fireEvent.click(screen.getByRole('button', { name: '보내기' }));
    await waitFor(() => expect(sent).toHaveLength(1));
    const body = sent[0] as { text: string; selections: Array<Record<string, unknown>> };
    expect(body.text).toBe('크게, 그리고 밝게');
    expect(body.selections[0]).toMatchObject({ n: 1, kind: 'element', ref: 's1/title', elementKind: 'text', start: 0.5, end: 3, value: '안녕 모험' });
    expect(body.selections[1]).toMatchObject({ n: 2, kind: 'region', box: { x: 108, y: 192, w: 432, h: 384 } });
    expect(body.selections[0]).not.toHaveProperty('label');
    // 보낸 뒤 입력칸의 번호 표시는 비워진다.
    await waitFor(() => expect(screen.queryByTestId('ve-pick-1')).toBeNull());
  });

  it('화면 위 요소를 누르면 그 요소가 골라진다', async () => {
    serve({ up: true, withVideo: true });
    renderEditor();
    const monitor = await screen.findByTestId('ve-screen');
    sizeScreen(monitor);
    await waitFor(() => expect(monitor.querySelector('img')).not.toBeNull());
    // 문서 좌표 (540, 920) = 화면 (135, 230)
    pointer(monitor, 'pointerDown', 135, 230);
    pointer(monitor, 'pointerUp', 135, 230);
    expect(await screen.findByTestId('ve-pick-1')).toHaveTextContent('① 글자 「안녕 모험」');
  });

  it('미리보기 렌더가 끝나면 영상으로 바뀌고, 의도 아닌 검은·멈춘 구간만 머리줄에 보인다', async () => {
    serve({ up: true, withVideo: true, ready: true });
    renderEditor();
    const video = await screen.findByTestId('ve-video');
    expect(video).toHaveAttribute('src', 'http://localhost:3000/video/apis/renders/r1/video');
    expect(await screen.findByTestId('ve-anomalies')).toHaveTextContent('검은·멈춘 구간 의심 1곳 (1.2초)');
    // encode 없는 옛 작업에는 장치 칩이 없다.
    expect(screen.queryByTestId('ve-encode')).not.toBeInTheDocument();
  });

  it('끝난 미리보기 렌더의 인코드 장치와 걸린 시간을 머리줄에 보인다', async () => {
    serve({ up: true, withVideo: true, ready: true });
    server.use(
      http.post('/video/apis/renders', () =>
        HttpResponse.json({ id: 'r1', status: 'COMPLETED', videoUrl: '/video/apis/renders/r1/video', result: { renderSeconds: 12.3, encode: { device: 'gpu', encoder: 'h264_nvenc', fallbackReason: null } } }, { status: 202 }),
      ),
    );
    renderEditor();
    expect(await screen.findByTestId('ve-encode')).toHaveTextContent('GPU 12초');
  });

  it('아직 안 나온 요소(drawn:false)는 화면에서 고르지 않고, 고른 요소는 문서 칸(box)으로 AI에 간다', async () => {
    const sent: unknown[] = [];
    serve({ up: true, withVideo: true, sent });
    server.use(
      http.post("/video/apis/frames", () =>
        HttpResponse.json({
          at: 0,
          url: '/video/apis/files/frames/f.png',
          version: 2,
          width: 1080,
          height: 1920,
          elements: [
            { id: 's1/title', kind: 'text', text: '안녕 모험', x: 100, y: 820, w: 800, h: 200, box: { x: 60, y: 800, w: 960, h: 240 }, drawn: true },
            { id: 's1/late', kind: 'text', text: '늦게', x: 0, y: 0, w: 1080, h: 1920, box: { x: 0, y: 0, w: 1080, h: 1920 }, drawn: false },
          ],
        }),
      ),
    );
    renderEditor();
    const monitor = await screen.findByTestId('ve-screen');
    sizeScreen(monitor);
    await waitFor(() => expect(monitor.querySelector('img')).not.toBeNull());
    // 문서 좌표 (540, 920): 실제 그려진 자리 안. 위쪽 (540, 100)은 drawn:false 요소가 덮지만 고르지 않아 영역 끌기가 된다.
    pointer(monitor, 'pointerDown', 135, 230);
    pointer(monitor, 'pointerUp', 135, 230);
    expect(await screen.findByTestId('ve-pick-1')).toHaveTextContent('① 글자 「안녕 모험」');
    fireEvent.change(screen.getByLabelText('영상 편집 말'), { target: { value: '키워' } });
    fireEvent.click(screen.getByRole('button', { name: '보내기' }));
    await waitFor(() => expect(sent).toHaveLength(1));
    const body = sent[0] as { selections: Array<Record<string, unknown>> };
    expect(body.selections[0]).toMatchObject({ box: { x: 60, y: 800, w: 960, h: 240 } });
  });

  it('목록을 10초마다 다시 읽고, 줄기 없는 문서를 고르면 그 문서의 타임라인과 미리보기가 보인다', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      serve({ up: true, withVideo: false });
      const threads: unknown[] = [];
      server.use(
        http.get('/video/apis/editor/threads', () => HttpResponse.json(threads)),
        http.get('/video/apis/editor/threads/d-d1/messages', () => HttpResponse.json({ running: false, documentId: 'd1', version: 2, messages: [] })),
      );
      renderEditor();
      await waitFor(() => expect(screen.getByLabelText('영상 편집 말')).toBeEnabled());
      expect(screen.queryByRole('option', { name: '밖에서 만든 영상' })).toBeNull();
      threads.push({ thread: 'd-d1', documentId: 'd1', title: '밖에서 만든 영상', messages: 0, updatedAt: '2026-12-06T00:00:00Z' });
      await vi.advanceTimersByTimeAsync(10_000);
      await screen.findByRole('option', { name: '밖에서 만든 영상' });
      fireEvent.change(screen.getByLabelText('영상 고르기'), { target: { value: 'd-d1' } });
      expect(await screen.findByTitle(/s1\/title/)).toBeInTheDocument();
      const monitor = await screen.findByTestId('ve-screen');
      await waitFor(() => expect(monitor.querySelector('img')).not.toBeNull());
    } finally {
      vi.useRealTimers();
    }
  });

  it('모델을 못 부르면 까닭을 보이고 보내기를 막으며, 되면 새로 고치지 않아도 풀린다', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const sent: unknown[] = [];
      serve({ up: true, withVideo: true, sent });
      let ready = false;
      server.use(http.get('/video/apis/editor/engine', () => HttpResponse.json({ up: true, modelReady: ready, modelReason: ready ? null : 'AI 앱에 닿지 않는다' })));
      renderEditor();
      expect(await screen.findByText('AI 앱에 닿지 않는다')).toBeInTheDocument();
      const input = screen.getByLabelText('영상 편집 말');
      fireEvent.change(input, { target: { value: '키워 줘' } });
      expect(screen.getByRole('button', { name: '보내기' })).toBeDisabled();
      fireEvent.keyDown(input, { key: 'Enter' });
      // 타임라인·미리보기는 그대로다.
      expect(await screen.findByTitle(/s1\/title/)).toBeInTheDocument();
      const monitor = await screen.findByTestId('ve-screen');
      await waitFor(() => expect(monitor.querySelector('img')).not.toBeNull());
      expect(sent).toHaveLength(0);

      ready = true;
      await vi.advanceTimersByTimeAsync(10_000);
      await waitFor(() => expect(screen.getByRole('button', { name: '보내기' })).toBeEnabled());
      expect(screen.queryByText('AI 앱에 닿지 않는다')).toBeNull();
      expect(input).toHaveValue('키워 줘');
    } finally {
      vi.useRealTimers();
    }
  });

  it('/apps/video/ 같은 대신 전달 아래에서도 말·타임라인·프레임·영상 요청이 그 아래로 간다', async () => {
    const seen: string[] = [];
    server.events.on('request:start', ({ request }) => seen.push(new URL(request.url).pathname));
    serve({ up: true, withVideo: true, ready: true, prefix: '/apps/video' });
    renderEditor('/apps/video/');
    const video = await screen.findByTestId('ve-video');
    expect(video).toHaveAttribute('src', 'http://localhost:3000/apps/video/video/apis/renders/r1/video');
    await waitFor(() => expect(seen.some((p) => p.endsWith('/documents/d1/timeline'))).toBe(true));
    await waitFor(() => expect(seen.some((p) => p.endsWith('/frames'))).toBe(true));
    expect(seen.length).toBeGreaterThan(4);
    expect(seen.every((p) => p.startsWith('/apps/video/video/apis/'))).toBe(true);
  });
});
