/**
 * @author Seok Kyun. Choi.
 * @since 2026-12-06
 */
import './video-editor.css';
import { useQueryClient } from '@tanstack/react-query';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { ChatPanel } from './ChatPanel.js';
import { Monitor } from './Monitor.js';
import { TimelinePanel } from './TimelinePanel.js';
import { editorKeys, isEngineDown, revertDocument, sendMessage, useChat, useEngineStatus, useAnomalies, useFrame, usePreviewRender, useSettings, useThreads, useTimeline } from './api.js';
import { anomalyLine, encodeLine, settingsLine, type Pick } from './model.js';

const newThreadId = (): string => `v-${crypto.randomUUID()}`;

/** 주소의 `?t=<대화 줄기>`를 읽고 쓴다 — 라우터 없이 주소만 바꾼다(화면 경로는 그대로). */
function useThreadParam(fallback: string): [string, (value: string) => void] {
  const [thread, setThreadState] = useState(() => new URLSearchParams(window.location.search).get('t') ?? fallback);
  const setThread = useCallback((value: string) => {
    const url = new URL(window.location.href);
    url.searchParams.set('t', value);
    window.history.replaceState(null, '', url);
    setThreadState(value);
  }, []);
  return [thread, setThread];
}

/**
 * 영상 편집기 — 기본은 채팅이다. 말로 영상을 새로 만들고 고치며, 미리보기 화면과 타임라인에서 고른 곳은 채팅 입력의 번호 표시로 붙는다.
 * 사람이 막대를 끌어 직접 고치는 편집은 없다(고치는 것은 AI, 사람은 고르고 말한다).
 */
export function VideoEditor() {
  const queryClient = useQueryClient();
  const [fallbackThread] = useState(newThreadId);
  const [thread, setThread] = useThreadParam(fallbackThread);

  const engine = useEngineStatus();
  const engineUp = engine.data?.up === true;
  const modelBlocked = engineUp && engine.data?.modelReady === false ? (engine.data.modelReason ?? '지금은 AI 모델을 부를 수 없다.') : null;
  const threads = useThreads();
  const chat = useChat(thread);
  const messages = chat.data?.messages ?? [];
  const documentId = chat.data?.documentId ?? null;
  const running = chat.data?.running ?? false;

  // 판이 바뀌는 때(새 말·되돌리기)마다 설정을 다시 읽어 지금 최신 판과 머리줄 값을 얻는다.
  const [revertTick, setRevertTick] = useState(0);
  const settings = useSettings(documentId && engineUp ? documentId : null, messages.length * 100 + revertTick);
  const version = settings.data?.version ?? chat.data?.version ?? null;
  const timeline = useTimeline(documentId && engineUp ? documentId : null, version);

  const total = timeline.data?.seconds ?? settings.data?.seconds ?? 0;
  const width = timeline.data?.width ?? settings.data?.width ?? 1080;
  const height = timeline.data?.height ?? settings.data?.height ?? 1920;
  const fps = timeline.data?.fps ?? settings.data?.fps ?? 30;

  const [now, setNow] = useState(0);
  const [playing, setPlaying] = useState(false);
  const [picks, setPicks] = useState<Pick[]>([]);
  const [text, setText] = useState('');
  const [error, setError] = useState<string | null>(null);

  // 미리보기 영상 — 판마다 엔진이 미리보기 화질로 한 번 렌더하고, 끝나면 그 MP4를 소리와 함께 튼다. 그 전에는 프레임 그림으로 보인다.
  const preview = usePreviewRender(documentId && engineUp ? documentId : null, version);
  const videoUrl = preview.data?.videoUrl;
  const encodeText = encodeLine(preview.data?.result);
  const anomalies = useAnomalies(preview.data?.id ?? null);
  const anomalyText = anomalyLine(anomalies.data ?? []);
  const videoRef = useRef<HTMLVideoElement | null>(null);

  // 재생 — 영상이 있으면 영상 시계를, 없으면 실제 시간으로 재생 머리를 옮긴다. 프레임은 멈춘 시각에만 엔진이 그려 요소 위치를 얻는다.
  useEffect(() => {
    const video = videoUrl ? videoRef.current : null;
    if (!video) return;
    if (playing) void video.play().catch(() => setPlaying(false));
    else video.pause();
  }, [playing, videoUrl]);

  // 멈춘 상태에서 시각을 옮기면(타임라인 누르기·끌기) 영상도 그 시각으로 간다.
  useEffect(() => {
    const video = videoUrl ? videoRef.current : null;
    if (video && !playing && Math.abs(video.currentTime - now) > 0.02) video.currentTime = now;
  }, [now, playing, videoUrl]);

  useEffect(() => {
    if (!playing || total <= 0) return;
    let raf = 0;
    let last = performance.now();
    const tick = (time: number) => {
      const dt = (time - last) / 1000;
      last = time;
      let finished = false;
      const video = videoUrl ? videoRef.current : null;
      setNow((current) => {
        const next = video ? video.currentTime : current + dt;
        if (next >= total || video?.ended) {
          finished = true;
          return total;
        }
        return next;
      });
      if (finished) setPlaying(false);
      else raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [playing, total, videoUrl]);

  const frameAt = useMemo(() => {
    const step = playing ? 0.1 : 1 / fps;
    return Math.round(Math.min(now, Math.max(0, total - 0.001)) / step) * step;
  }, [now, playing, fps, total]);
  const frame = useFrame(documentId && engineUp && !(playing && videoUrl) ? documentId : null, version, Number(frameAt.toFixed(3)));

  const seek = useCallback((t: number) => {
    setPlaying(false);
    setNow(t);
  }, []);

  const send = async () => {
    setError(null);
    try {
      await sendMessage(thread, text.trim() || '(고른 곳에 대한 말 없음)', picks, now);
      setText('');
      setPicks([]);
      await queryClient.invalidateQueries({ queryKey: editorKeys.chat(thread) });
      await queryClient.invalidateQueries({ queryKey: editorKeys.threads });
    } catch (cause) {
      setError(isEngineDown(cause) ? '영상 엔진이 꺼져 있어 보내지 못했다.' : cause instanceof Error ? cause.message : '보내지 못했다.');
    }
  };

  const revert = async () => {
    if (!documentId) return;
    setError(null);
    try {
      await revertDocument(documentId);
      setRevertTick((tick) => tick + 1);
      await queryClient.invalidateQueries({ queryKey: ['video-editor', 'timeline'] });
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : '되돌리지 못했다.');
    }
  };

  const pickThread = (value: string) => {
    setPicks([]);
    setNow(0);
    setPlaying(false);
    setThread(value || newThreadId());
  };

  const hasVideo = documentId !== null && engineUp;
  const title = settings.data?.meta.title ?? (documentId ? '영상' : '새 영상');

  return (
    <div className="ve" data-testid="video-editor">
      {!engine.isPending && !engineUp ? (
        <div className="ve-down" role="alert">
          영상 엔진이 꺼져 있다. 엔진이 켜지면 이어서 쓸 수 있다{documentId ? ' — 대화는 그대로 남아 있다' : ''}.
        </div>
      ) : null}
      <div className="ve-bar">
        <b>{title}</b>
        {version ? <span className="ve-chip">{version}판</span> : <span className="ve-chip">아직 판 없음</span>}
        {settings.data ? <span className="ve-chip" data-testid="ve-settings">{settingsLine(settings.data)}</span> : null}
        {encodeText ? <span className="ve-chip" data-testid="ve-encode">{encodeText}</span> : null}
        {anomalyText ? <span className="ve-chip" data-testid="ve-anomalies">{anomalyText}</span> : null}
        <span className="ve-sp" />
        {picks.length ? <span className="ve-chip">고른 곳 {picks.length}</span> : null}
        <select value={thread} onChange={(event) => pickThread(event.target.value)} aria-label="영상 고르기">
          {!threads.data?.some((t) => t.thread === thread) ? <option value={thread}>새 영상</option> : null}
          {threads.data?.map((t) => (
            <option key={t.thread} value={t.thread}>
              {t.title || '(제목 없음)'}
            </option>
          ))}
        </select>
        <button type="button" className="ve-ghost" onClick={() => pickThread('')}>
          새 영상
        </button>
      </div>
      <div className="ve-top">
        <Monitor
          frame={hasVideo ? frame.data : undefined}
          width={width}
          height={height}
          now={now}
          total={total}
          playing={playing}
          picks={picks}
          hasVideo={hasVideo}
          videoUrl={videoUrl}
          preparing={preview.isFetching}
          videoRef={videoRef}
          onPicks={setPicks}
          onTogglePlay={() => {
            if (now >= total) setNow(0);
            setPlaying((value) => !value);
          }}
        />
        <ChatPanel
          messages={messages}
          running={running}
          engineUp={engineUp}
          modelBlocked={modelBlocked}
          picks={picks}
          text={text}
          now={now}
          documentId={documentId}
          version={version}
          latestVersion={version}
          error={error}
          onText={setText}
          onRemovePick={(n) => setPicks((current) => current.filter((pick) => pick.n !== n))}
          onSend={() => void send()}
          onRevert={() => void revert()}
        />
      </div>
      <TimelinePanel timeline={hasVideo ? timeline.data : undefined} now={now} picks={picks} onPicks={setPicks} onSeek={seek} />
    </div>
  );
}
