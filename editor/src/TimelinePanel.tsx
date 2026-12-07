/**
 * @author Seok Kyun. Choi.
 * @since 2026-12-06
 */
import { useRef, useState, type PointerEvent } from 'react';
import { addPick, elementCandidate, pickColor, rangeCandidate, timeToRatio, toggleElement, type Pick, type Timeline, type TimelineItem } from './model.js';

interface TimelinePanelProps {
  timeline: Timeline | undefined;
  now: number;
  picks: Pick[];
  onPicks: (next: Pick[]) => void;
  onSeek: (t: number) => void;
}

/** 영상이 아직 없을 때 비어 있는 줄을 보이는 이름이다. */
const EMPTY_LANES = ['배경 영상', '글자', '효과·전환', '소리'];

const laneLabel = (id: string, label: string): string => {
  if (id === 'scenes') return '장면·배경';
  if (id === 'effects') return '효과·전환';
  if (id.startsWith('audio')) return `소리${id.includes('/') ? ` ${Number(id.split('/')[1]) + 1}` : ''}`;
  return label;
};

const clipClass = (item: TimelineItem, laneId: string): string => {
  if (laneId === 'scenes') return 've-clip';
  if (laneId === 'effects') return 've-clip fx';
  if (laneId.startsWith('audio')) return 've-clip au';
  return item.kind === 'text' ? 've-clip t' : 've-clip';
};

/**
 * 타임라인 — 줄별 막대(장면·요소·효과·소리)와 박자 표시. 눈금을 눌러 끌면 재생 머리가 움직이고,
 * 막대를 누르면 그 요소가, 빈 줄을 끌면 그 시간 구간이 채팅에 붙을 곳으로 골라진다.
 */
export function TimelinePanel({ timeline, now, picks, onPicks, onSeek }: TimelinePanelProps) {
  const total = timeline?.seconds ?? 0;
  const rulerRef = useRef<HTMLDivElement>(null);
  const modeRef = useRef<{ kind: 'seek' } | { kind: 'range'; from: number } | { kind: 'clip'; item: TimelineItem } | null>(null);
  const [range, setRange] = useState<{ from: number; to: number } | null>(null);

  const timeOf = (event: PointerEvent): number => {
    const rect = rulerRef.current!.getBoundingClientRect();
    return Math.min(total, Math.max(0, ((event.clientX - rect.left) / rect.width) * total));
  };

  const itemOf = (target: EventTarget): TimelineItem | null => {
    const el = (target as HTMLElement).closest?.('[data-clip]') as HTMLElement | null;
    if (!el || !timeline) return null;
    const [laneId, index] = (el.dataset.clip ?? '').split('|');
    return timeline.lanes.find((lane) => lane.id === laneId)?.items[Number(index)] ?? null;
  };

  const onDown = (event: PointerEvent<HTMLDivElement>) => {
    if (!timeline || total <= 0) return;
    const t = timeOf(event);
    const target = event.target as HTMLElement;
    if (target.closest('[data-ruler]')) {
      modeRef.current = { kind: 'seek' };
      onSeek(t);
    } else {
      const item = itemOf(target);
      modeRef.current = item ? { kind: 'clip', item } : { kind: 'range', from: t };
    }
    event.currentTarget.setPointerCapture?.(event.pointerId);
  };

  const onMove = (event: PointerEvent<HTMLDivElement>) => {
    const mode = modeRef.current;
    if (!mode || total <= 0) return;
    const t = timeOf(event);
    if (mode.kind === 'seek') onSeek(t);
    else if (mode.kind === 'range') setRange({ from: mode.from, to: t });
  };

  const onUp = (event: PointerEvent<HTMLDivElement>) => {
    const mode = modeRef.current;
    modeRef.current = null;
    setRange(null);
    if (!mode || total <= 0) return;
    const t = timeOf(event);
    if (mode.kind === 'clip') {
      const { item } = mode;
      onPicks(toggleElement(picks, elementCandidate(item, now)));
    } else if (mode.kind === 'range') {
      const candidate = rangeCandidate(mode.from, t);
      if (candidate) onPicks(addPick(picks, candidate));
      else onSeek(t);
    }
  };

  const tickCount = total > 0 ? Math.min(7, Math.floor(total) + 1) : 0;
  const ticks: number[] = Array.from({ length: tickCount }, (_unused, i) => (tickCount === 1 ? 0 : (total / (tickCount - 1)) * i));
  const percent = (t: number) => `${timeToRatio(t, total) * 100}%`;

  return (
    <div className="ve-tl" data-testid="ve-timeline" onPointerDown={onDown} onPointerMove={onMove} onPointerUp={onUp}>
      <div className="ve-ruler">
        <span />
        <div ref={rulerRef} className="ve-ticks" data-ruler>
          {ticks.map((t) => (
            <span key={t} style={{ left: percent(t) }}>
              {Number.isInteger(t) ? t : t.toFixed(1)}
              {t === total ? '초' : ''}
            </span>
          ))}
        </div>
      </div>
      <div className="ve-lanes">
        {timeline
          ? timeline.lanes.map((lane) => (
              <div key={lane.id} className="ve-track">
                <span className="name">{laneLabel(lane.id, lane.label)}</span>
                <div className="ve-lane">
                  {lane.items.map((item, index) => {
                    const pick = picks.find((p) => p.kind === 'element' && p.ref === item.id);
                    return (
                      <div
                        key={`${item.id}-${index}`}
                        className={`${clipClass(item, lane.id)} ${pick ? 'picked' : ''}`}
                        style={{ left: percent(item.start), width: `${(timeToRatio(item.end, total) - timeToRatio(item.start, total)) * 100}%`, ['--c' as string]: pick ? pickColor(pick.n) : undefined }}
                        data-clip={`${lane.id}|${index}`}
                        title={`${item.id} · ${item.start.toFixed(1)}~${item.end.toFixed(1)}초`}
                      >
                        {item.text ?? item.id}
                      </div>
                    );
                  })}
                </div>
              </div>
            ))
          : EMPTY_LANES.map((name) => (
              <div key={name} className="ve-track">
                <span className="name">{name}</span>
                <div className="ve-lane none" />
              </div>
            ))}
        {timeline && timeline.beats.times.length > 0 ? (
          <div className="ve-track">
            <span className="name">박자</span>
            <div className="ve-lane">
              {timeline.beats.times.map((t) => (
                <i key={t} className="ve-beat" style={{ left: percent(t) }} />
              ))}
            </div>
          </div>
        ) : null}
        <div className="ve-over">
          {picks
            .filter((p) => p.kind === 'range' && p.start !== undefined && p.end !== undefined)
            .map((p) => (
              <div key={p.n} className="ve-range" style={{ left: percent(p.start!), width: `${(timeToRatio(p.end!, total) - timeToRatio(p.start!, total)) * 100}%`, ['--c' as string]: pickColor(p.n) }} data-testid={`ve-range-${p.n}`} />
            ))}
          {range ? <div className="ve-range drag" style={{ left: percent(Math.min(range.from, range.to)), width: `${Math.abs(timeToRatio(range.to, total) - timeToRatio(range.from, total)) * 100}%`, ['--c' as string]: 'var(--primary)' }} /> : null}
          {timeline ? <div className="ve-head" style={{ left: percent(now) }} data-testid="ve-head" /> : null}
        </div>
      </div>
    </div>
  );
}
