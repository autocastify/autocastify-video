/**
 * @author Seok Kyun. Choi.
 * @since 2026-12-06
 */
import { useRef, useState, type PointerEvent, type RefObject } from 'react';
import { resolveUrl } from './http.js';
import { boxToPercent, circled, elementCandidate, formatClock, hitElement, pickColor, regionCandidate, toggleElement, addPick, type Frame, type Pick } from './model.js';

interface MonitorProps {
  frame: Frame | undefined;
  /** 문서 해상도 — 영상이 아직 없으면 세로 쇼츠 비율로 빈 화면을 둔다. */
  width: number;
  height: number;
  now: number;
  total: number;
  playing: boolean;
  picks: Pick[];
  hasVideo: boolean;
  /** 미리보기 렌더가 끝나 소리 나는 영상을 틀 수 있으면 그 주소 — 없으면 프레임 그림을 보인다. */
  videoUrl?: string;
  /** 영상이 만들어지는 중이면 참 — 「영상 준비 중」을 보인다. */
  preparing?: boolean;
  videoRef?: RefObject<HTMLVideoElement | null>;
  onPicks: (next: Pick[]) => void;
  onTogglePlay: () => void;
}

interface Drag {
  from: { x: number; y: number };
  to: { x: number; y: number };
}

/**
 * 미리보기 모니터 — 지금 시각의 프레임을 보이고, 화면 위에서 요소를 누르거나 빈 자리를 네모로 끌어 채팅에 붙일 곳을 고른다.
 * 요소·영역 좌표는 문서 해상도 픽셀이다(엔진이 프레임과 함께 요소 위치를 낸다).
 */
export function Monitor({ frame, width, height, now, total, playing, picks, hasVideo, videoUrl, preparing, videoRef, onPicks, onTogglePlay }: MonitorProps) {
  const ref = useRef<HTMLDivElement>(null);
  const [drag, setDrag] = useState<Drag | null>(null);
  const downRef = useRef<{ from: { x: number; y: number }; hitId: string | null } | null>(null);
  const elements = frame?.elements ?? [];

  const point = (event: PointerEvent): { x: number; y: number } => {
    const rect = ref.current!.getBoundingClientRect();
    return { x: ((event.clientX - rect.left) / rect.width) * width, y: ((event.clientY - rect.top) / rect.height) * height };
  };

  const onDown = (event: PointerEvent) => {
    if (!hasVideo || !frame) return;
    const from = point(event);
    downRef.current = { from, hitId: hitElement(elements, from)?.id ?? null };
    ref.current?.setPointerCapture?.(event.pointerId);
  };

  const onMove = (event: PointerEvent) => {
    const down = downRef.current;
    if (!down || down.hitId) return;
    setDrag({ from: down.from, to: point(event) });
  };

  const onUp = (event: PointerEvent) => {
    const down = downRef.current;
    downRef.current = null;
    setDrag(null);
    if (!down || !frame) return;
    const to = point(event);
    if (down.hitId) {
      const hit = elements.find((el) => el.id === down.hitId)!;
      // AI에게 가는 위치는 문서의 원래 칸(box)이다 — 고치는 대상이 그 칸이기 때문. 화면 테두리는 실제 그려진 자리(x·y·w·h)를 쓴다.
      onPicks(toggleElement(picks, elementCandidate({ ...hit, start: undefined, end: undefined, box: hit.box ?? { x: hit.x, y: hit.y, w: hit.w, h: hit.h } }, now)));
      return;
    }
    const region = regionCandidate(down.from, to, now);
    if (region) onPicks(addPick(picks, region));
  };

  return (
    <div className="ve-monitor">
      <div ref={ref} className={`ve-screen ${hasVideo ? '' : 'blank'}`} style={{ aspectRatio: `${width} / ${height}` }} onPointerDown={onDown} onPointerMove={onMove} onPointerUp={onUp} data-testid="ve-screen">
        {hasVideo && videoUrl ? <video ref={videoRef} src={resolveUrl(videoUrl)} playsInline preload="auto" data-testid="ve-video" /> : null}
        {hasVideo && videoUrl ? null : frame ? <img src={resolveUrl(frame.url)} alt={`${formatClock(now)} 화면`} draggable={false} /> : <div className="ve-empty">{hasVideo ? '그리는 중…' : '영상이 만들어지면\n여기에 나온다'}</div>}
        {hasVideo && preparing && !videoUrl ? <span className="ve-preparing">영상 준비 중…</span> : null}
        {hasVideo
          ? picks.map((pick) => {
              const element = pick.kind === 'element' ? elements.find((el) => el.id === pick.ref) : undefined;
              const box = pick.kind === 'region' && pick.at !== undefined && Math.abs(pick.at - now) <= 0.15 ? pick.box : element;
              if (!box) return null;
              return (
                <div key={pick.n} className={`ve-sel ${pick.kind === 'region' ? 'area' : ''}`} style={{ ...boxToPercent(box, width, height), ['--c' as string]: pickColor(pick.n) }} data-testid={`ve-sel-${pick.n}`}>
                  <i>
                    {circled(pick.n)} {pick.kind === 'region' ? '영역' : '글자'}
                  </i>
                </div>
              );
            })
          : null}
        {drag ? (
          <div
            className="ve-sel area drag"
            style={{ ...boxToPercent({ x: Math.min(drag.from.x, drag.to.x), y: Math.min(drag.from.y, drag.to.y), w: Math.abs(drag.from.x - drag.to.x), h: Math.abs(drag.from.y - drag.to.y) }, width, height), ['--c' as string]: 'var(--primary)' }}
          />
        ) : null}
      </div>
      <div className="ve-transport">
        <button type="button" className="ve-btn" onClick={onTogglePlay} disabled={!hasVideo} aria-label={playing ? '멈춤' : '재생'}>
          {playing ? '❚❚ 멈춤' : '▶ 재생'}
        </button>
        <span>
          {formatClock(now)} / {formatClock(total)}
        </span>
      </div>
    </div>
  );
}
