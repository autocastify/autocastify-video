/**
 * @author Seok Kyun. Choi.
 * @since 2026-12-06
 */

/** 화면 위치·크기(문서 해상도 픽셀)다. */
export interface Box {
  x: number;
  y: number;
  w: number;
  h: number;
}

/** 타임라인 줄의 막대 하나다(엔진 `GET /documents/:id/timeline`). */
export interface TimelineItem {
  id: string;
  kind: string;
  start: number;
  end: number;
  text?: string | null;
  box?: Box | null;
  scene?: string;
}

export interface TimelineLane {
  id: string;
  label: string;
  items: TimelineItem[];
}

export interface Timeline {
  documentId: string;
  version: number;
  seconds: number;
  fps: number;
  width: number;
  height: number;
  lanes: TimelineLane[];
  beats: { times: number[] };
}

/** 한 시각에 보이는 요소다(엔진 `POST /frames`의 `elements[]`). */
export interface FrameElement extends Box {
  id: string;
  kind: string;
  text?: string | null;
  /** 문서에 적힌 원래 칸 — `x·y·w·h`는 그 시각에 실제 그려진 자리(모션·글자 실제 폭 반영)다. AI가 고치는 대상은 이 칸이다. */
  box?: Box;
  /** 거짓이면 아직 아무것도 안 나온 요소(모션 시작 전)다 — 화면에서 고르지 않는다. */
  drawn?: boolean;
}

export interface Frame {
  at: number;
  url: string;
  version: number;
  width: number;
  height: number;
  elements: FrameElement[];
}

/** 영상 설정(엔진 `GET /documents/:id/settings`) 중 머리줄에 쓰는 것이다. */
export interface VideoSettings {
  version: number;
  format: string | null;
  width: number;
  height: number;
  fps: number;
  seconds: number;
  quality: { name: string };
  meta: { title: string | null };
}

/** 채팅 입력에 붙는 고른 곳 하나다 — 번호 `n`이 화면 테두리·타임라인 막대와 이어진다. */
export interface Pick {
  n: number;
  kind: 'element' | 'region' | 'range';
  /** 입력칸 표시 글(① 글자 「…」). */
  label: string;
  ref?: string;
  elementKind?: string;
  start?: number;
  end?: number;
  at?: number;
  box?: Box;
  value?: unknown;
}

/** 한 번에 붙일 수 있는 고른 곳의 수 — 번호 표시(①~⑩)가 이 범위다. */
export const MAX_PICKS = 10;

const CIRCLED = '①②③④⑤⑥⑦⑧⑨⑩';
export const circled = (n: number): string => CIRCLED[n - 1] ?? `(${n})`;

/** 번호의 색 — 세 가지를 돌려 쓴다(시안 `--pin1~3`). */
export const pickColor = (n: number): string => `var(--pin${((n - 1) % 3) + 1})`;

const KIND_LABEL: Record<string, string> = { text: '글자', image: '이미지', shape: '도형', video: '영상', scene: '장면', audio: '소리', effect: '효과' };
export const kindLabel = (kind: string): string => KIND_LABEL[kind] ?? kind;

/** 비어 있는 가장 작은 번호 — 다 찼으면 null. */
export function nextNumber(picks: Pick[]): number | null {
  for (let n = 1; n <= MAX_PICKS; n += 1) if (!picks.some((pick) => pick.n === n)) return n;
  return null;
}

/** 요소를 골랐다 — 이미 골랐으면 뺀다(같은 요소 주소). 번호가 다 찼으면 그대로 둔다. */
export function toggleElement(picks: Pick[], candidate: Omit<Pick, 'n'>): Pick[] {
  const existing = picks.find((pick) => pick.kind === 'element' && pick.ref === candidate.ref);
  if (existing) return picks.filter((pick) => pick !== existing);
  const n = nextNumber(picks);
  return n === null ? picks : [...picks, { ...candidate, n }].sort((a, b) => a.n - b.n);
}

/** 영역·구간을 더한다. 번호가 다 찼으면 그대로 둔다. */
export function addPick(picks: Pick[], candidate: Omit<Pick, 'n'>): Pick[] {
  const n = nextNumber(picks);
  return n === null ? picks : [...picks, { ...candidate, n }].sort((a, b) => a.n - b.n);
}

const clip = (text: string, max: number): string => (text.length > max ? `${text.slice(0, max)}…` : text);

/** 타임라인 막대나 화면 요소에서 요소 고르기 후보를 만든다. */
export function elementCandidate(item: { id: string; kind: string; start?: number; end?: number; text?: string | null; box?: Box | null }, at: number): Omit<Pick, 'n'> {
  const name = kindLabel(item.kind);
  return {
    kind: 'element',
    label: item.text ? `${name} 「${clip(item.text, 12)}」` : `${name} ${item.id}`,
    ref: item.id,
    elementKind: item.kind,
    ...(item.start !== undefined ? { start: item.start } : {}),
    ...(item.end !== undefined ? { end: item.end } : {}),
    at,
    ...(item.box ? { box: item.box } : {}),
    ...(item.text ? { value: item.text } : {}),
  };
}

/** 두 점(문서 해상도 픽셀)으로 화면 영역 고르기 후보를 만든다 — 너무 작으면(클릭 수준) null. */
export function regionCandidate(a: { x: number; y: number }, b: { x: number; y: number }, at: number, minSize = 24): Omit<Pick, 'n'> | null {
  const box: Box = { x: Math.min(a.x, b.x), y: Math.min(a.y, b.y), w: Math.abs(a.x - b.x), h: Math.abs(a.y - b.y) };
  if (box.w < minSize || box.h < minSize) return null;
  const rounded = { x: Math.round(box.x), y: Math.round(box.y), w: Math.round(box.w), h: Math.round(box.h) };
  return { kind: 'region', label: `화면 영역 · ${at.toFixed(1)}초`, at, box: rounded };
}

/** 두 시각으로 구간 고르기 후보를 만든다 — 너무 짧으면(클릭 수준) null. */
export function rangeCandidate(a: number, b: number, minLength = 0.1): Omit<Pick, 'n'> | null {
  const start = Math.min(a, b);
  const end = Math.max(a, b);
  if (end - start < minLength) return null;
  const r = (v: number) => Math.round(v * 100) / 100;
  return { kind: 'range', label: `구간 ${r(start).toFixed(1)}~${r(end).toFixed(1)}초`, start: r(start), end: r(end) };
}

/** 그 점(문서 해상도 픽셀)을 덮는 맨 위 요소 — 뒤에 나온 요소가 위다. */
export function hitElement(elements: FrameElement[], point: { x: number; y: number }): FrameElement | null {
  for (let i = elements.length - 1; i >= 0; i -= 1) {
    const el = elements[i];
    if (el.drawn === false) continue;
    if (point.x >= el.x && point.x <= el.x + el.w && point.y >= el.y && point.y <= el.y + el.h) return el;
  }
  return null;
}

/** 이상 구간을 머리줄 한 줄로 — 예: 검은·멈춘 구간 의심 2곳 (1.2초·4.0초). */
export function anomalyLine(anomalies: Array<{ start: number }>): string | null {
  if (!anomalies.length) return null;
  const times = anomalies.slice(0, 3).map((a) => `${a.start.toFixed(1)}초`).join('·');
  return `검은·멈춘 구간 의심 ${anomalies.length}곳 (${times}${anomalies.length > 3 ? ' …' : ''})`;
}

/** 「GPU 12초」 — 무엇으로 얼마나 걸려 렌더했는지. 결과에 `encode`가 없는 옛 작업은 null이다. */
export function encodeLine(result: { renderSeconds?: number; encode?: { device: 'gpu' | 'cpu' } } | null | undefined): string | null {
  if (!result?.encode || result.renderSeconds === undefined) return null;
  return `${result.encode.device.toUpperCase()} ${Math.round(result.renderSeconds)}초`;
}

/** 박스를 화면 비율(%)로 바꾼다. */
export function boxToPercent(box: Box, width: number, height: number): { left: string; top: string; width: string; height: string } {
  return { left: `${(box.x / width) * 100}%`, top: `${(box.y / height) * 100}%`, width: `${(box.w / width) * 100}%`, height: `${(box.h / height) * 100}%` };
}

/** 시각을 0~1 비율로(길이 0이면 0). */
export const timeToRatio = (t: number, total: number): number => (total > 0 ? Math.min(1, Math.max(0, t / total)) : 0);

/** 시각을 「분:초.백분의일초」로 쓴다. */
export function formatClock(t: number): string {
  const safe = Math.max(0, t);
  const m = Math.floor(safe / 60);
  const s = safe - m * 60;
  return `${String(m).padStart(2, '0')}:${s.toFixed(2).padStart(5, '0')}`;
}

/** 말풍선 안 번호 옆에 보이는 글 — 서버에 저장된 고른 곳(입력칸 표시 글 없이)에서 다시 만든다. */
export function selectionLabel(selection: Omit<Pick, 'label'>): string {
  if (selection.kind === 'element') {
    const name = kindLabel(selection.elementKind ?? 'element');
    return typeof selection.value === 'string' && selection.value ? `${name} 「${clip(selection.value, 12)}」` : `${name} ${selection.ref ?? ''}`.trim();
  }
  if (selection.kind === 'region') return `화면 영역${selection.at !== undefined ? ` · ${selection.at.toFixed(1)}초` : ''}`;
  return `구간 ${(selection.start ?? 0).toFixed(1)}~${(selection.end ?? 0).toFixed(1)}초`;
}

/** 서버에 보내는 고른 곳 — `label`(입력칸 표시 글)은 빼고 값만 싣는다. */
export function toSelections(picks: Pick[]): Array<Omit<Pick, 'label'>> {
  return picks.map((pick) => {
    const copy: Partial<Pick> = { ...pick };
    delete copy.label;
    return copy as Omit<Pick, 'label'>;
  });
}

const FORMAT_LABEL: Record<string, string> = { 'shorts-vertical': '세로', landscape: '가로', square: '정사각' };
const QUALITY_LABEL: Record<string, string> = { preview: '미리보기', standard: '보통', high: '높음', custom: '직접 지정' };

/** 머리줄에 늘 보이는 영상 설정 한 줄 — 예: 세로 1080x1920 · 30프레임 · 화질 보통 · 제목 「…」. */
export function settingsLine(settings: VideoSettings): string {
  const shape = settings.format ? (FORMAT_LABEL[settings.format] ?? settings.format) : '';
  const size = `${shape ? `${shape} ` : ''}${settings.width}x${settings.height}`;
  const parts = [size, `${settings.fps}프레임`, `화질 ${QUALITY_LABEL[settings.quality.name] ?? settings.quality.name}`];
  if (settings.meta.title) parts.push(`제목 「${settings.meta.title}」`);
  return parts.join(' · ');
}

const FRAME_RATIOS = [0.15, 0.5, 0.85];
/** 서버가 고른 곳이 있을 때 싣는 프레임의 상한 — 서버 `MAX_SELECTION_FRAMES`와 같다. */
const MAX_SELECTION_FRAMES = 4;

/**
 * 모델에 따라가는 프레임 그림의 「첨부 그림」 줄이다 — 서버(`apps/autocast-integration-api/src/video-editor/video-frames.ts`의 `frameNoteLines`)가 만드는 줄과 같은 모양이다.
 * 바꾸면 양쪽을 함께 고친다. 영상 문서가 아직 없으면 그림도 없다.
 */
export function frameNoteLines(picks: Pick[], now: number, documentId: string | null): string[] {
  if (!documentId) return [];
  const header = '[첨부 그림] 빨간 상자와 번호가 고른 곳이다. 상자 좌표·값이 정본이고 그림은 겹침·가독성·배경 내용을 보는 용도다.';
  if (picks.length > 0) {
    const groups = new Map<number, number[]>();
    for (const pick of picks) {
      const raw = pick.start !== undefined && pick.end !== undefined ? (pick.start + pick.end) / 2 : (pick.at ?? pick.start ?? pick.end ?? now);
      const at = Math.max(0, Math.round(raw * 10) / 10);
      groups.set(at, [...(groups.get(at) ?? []), pick.n]);
    }
    return [header, ...[...groups.entries()].slice(0, MAX_SELECTION_FRAMES).map(([at, ns]) => `- 프레임 ${at.toFixed(2)}초 · 표시 ${ns.map(circled).join('')}`)];
  }
  const lines: string[] = [];
  if (now > 0) lines.push(`- 프레임 ${(Math.round(now * 10) / 10).toFixed(2)}초(지금 시각)`);
  lines.push(`- 대표 프레임 ${FRAME_RATIOS.length}장(${FRAME_RATIOS.map((r) => `${Math.round(r * 100)}%`).join('·')} 지점)`);
  return [header, ...lines];
}

/** 한 줄 말을 번호 표시와 함께 서버가 모델에 보내는 모습으로 풀어 보여 준다(「AI에게 가는 내용 보기」). */
export function previewPayload(text: string, picks: Pick[], now: number, documentId: string | null, version: number | null): string {
  const lines = [text.trim() || '(말 없음)'];
  if (documentId) lines.push(`[영상 문서] id=${documentId}${version ? ` · 최신 ${version}판` : ''}`);
  lines.push(`[지금 시각] ${now.toFixed(2)}초`);
  for (const pick of picks) {
    const bits = [`${circled(pick.n)} ${pick.label}`];
    if (pick.ref) bits.push(`id=${pick.ref}`);
    if (pick.elementKind) bits.push(`종류=${pick.elementKind}`);
    if (pick.start !== undefined || pick.end !== undefined) bits.push(`시각=${(pick.start ?? 0).toFixed(2)}~${(pick.end ?? pick.start ?? 0).toFixed(2)}초`);
    else if (pick.at !== undefined) bits.push(`시각=${pick.at.toFixed(2)}초`);
    if (pick.box) bits.push(`위치=x${pick.box.x} y${pick.box.y} 크기=${pick.box.w}x${pick.box.h}`);
    if (pick.value !== undefined) bits.push(`지금 값=${JSON.stringify(pick.value)}`);
    lines.push(`- ${bits.join(' · ')}`);
  }
  lines.push(...frameNoteLines(picks, now, documentId));
  return lines.join('\n');
}
