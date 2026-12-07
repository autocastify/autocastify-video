/**
 * @author Seok Kyun. Choi.
 * @since 2026-12-06
 */
import { describe, expect, it } from 'vitest';
import {
  MAX_PICKS,
  addPick,
  boxToPercent,
  circled,
  elementCandidate,
  formatClock,
  anomalyLine,
  hitElement,
  nextNumber,
  pickColor,
  previewPayload,
  rangeCandidate,
  regionCandidate,
  settingsLine,
  toSelections,
  toggleElement,
  type Pick,
} from './model.js';

const title = { id: 's1/title', kind: 'text', start: 0.5, end: 3, text: '드디어 돌아온 모험', box: { x: 60, y: 1200, w: 960, h: 240 } };

describe('고른 곳 번호', () => {
  it('요소를 고르면 ① 글자 「…」로 붙고 같은 요소를 다시 고르면 빠진다', () => {
    const first = toggleElement([], elementCandidate(title, 2));
    expect(first).toHaveLength(1);
    expect(first[0]).toMatchObject({ n: 1, kind: 'element', ref: 's1/title', label: '글자 「드디어 돌아온 모험」', value: '드디어 돌아온 모험', at: 2 });
    expect(toggleElement(first, elementCandidate(title, 2.5))).toEqual([]);
  });

  it('번호는 비어 있는 가장 작은 것부터 쓰고 열 개가 차면 더하지 않는다', () => {
    let picks: Pick[] = [];
    for (let i = 0; i < MAX_PICKS; i += 1) picks = addPick(picks, { kind: 'range', label: `구간 ${i}`, start: i, end: i + 1 });
    expect(picks.map((p) => p.n)).toEqual([1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
    expect(addPick(picks, { kind: 'range', label: 'x', start: 0, end: 1 })).toBe(picks);
    const without2 = picks.filter((p) => p.n !== 2);
    expect(nextNumber(without2)).toBe(2);
    expect(addPick(without2, { kind: 'range', label: 'y', start: 0, end: 1 }).find((p) => p.label === 'y')?.n).toBe(2);
  });

  it('번호 글자와 색은 같은 번호를 같게 낸다', () => {
    expect(circled(1)).toBe('①');
    expect(circled(10)).toBe('⑩');
    expect(pickColor(1)).toBe(pickColor(4));
    expect(pickColor(1)).not.toBe(pickColor(2));
  });
});

describe('화면·타임라인에서 고르기', () => {
  it('점을 덮는 요소 중 맨 위(뒤에 나온 것)가 눌린다', () => {
    const elements = [
      { id: 'a', kind: 'shape', x: 0, y: 0, w: 500, h: 500 },
      { id: 'b', kind: 'text', x: 100, y: 100, w: 100, h: 100 },
    ];
    expect(hitElement(elements, { x: 150, y: 150 })?.id).toBe('b');
    expect(hitElement(elements, { x: 400, y: 400 })?.id).toBe('a');
    expect(hitElement(elements, { x: 900, y: 900 })).toBeNull();
  });

  it('아직 안 나온 요소(drawn:false)는 눌리지 않는다', () => {
    const elements = [
      { id: 'a', kind: 'shape', x: 0, y: 0, w: 500, h: 500 },
      { id: 'late', kind: 'text', x: 0, y: 0, w: 500, h: 500, drawn: false },
    ];
    expect(hitElement(elements, { x: 10, y: 10 })?.id).toBe('a');
  });

  it('이상 구간을 머리줄 한 줄로 쓴다', () => {
    expect(anomalyLine([])).toBeNull();
    expect(anomalyLine([{ start: 1.234 }, { start: 4 }])).toBe('검은·멈춘 구간 의심 2곳 (1.2초·4.0초)');
  });

  it('끌어서 영역을 고른다 — 방향이 거꾸로여도 같고 클릭 수준이면 고르지 않는다', () => {
    expect(regionCandidate({ x: 400, y: 500 }, { x: 100, y: 200 }, 2)).toMatchObject({ kind: 'region', box: { x: 100, y: 200, w: 300, h: 300 }, at: 2, label: '화면 영역 · 2.0초' });
    expect(regionCandidate({ x: 100, y: 100 }, { x: 104, y: 103 }, 2)).toBeNull();
  });

  it('끌어서 구간을 고른다 — 너무 짧으면 고르지 않는다', () => {
    expect(rangeCandidate(8.2, 7.8)).toMatchObject({ kind: 'range', start: 7.8, end: 8.2, label: '구간 7.8~8.2초' });
    expect(rangeCandidate(3, 3.05)).toBeNull();
  });

  it('박스를 화면 비율로, 시각을 시계 글자로 바꾼다', () => {
    expect(boxToPercent({ x: 108, y: 960, w: 540, h: 480 }, 1080, 1920)).toEqual({ left: '10%', top: '50%', width: '50%', height: '25%' });
    expect(formatClock(75.5)).toBe('01:15.50');
    expect(formatClock(-1)).toBe('00:00.00');
  });
});

describe('AI에게 가는 값', () => {
  const picks: Pick[] = [
    { n: 1, kind: 'element', label: '글자', ref: 's1/title', elementKind: 'text', start: 0.5, end: 3, box: { x: 60, y: 1200, w: 960, h: 240 }, value: '돌아온' },
    { n: 2, kind: 'region', label: '화면 영역', at: 2, box: { x: 1, y: 2, w: 3, h: 4 } },
  ];

  it('보내는 값에서 입력칸 표시 글은 빠진다', () => {
    expect(toSelections(picks)[0]).not.toHaveProperty('label');
    expect(toSelections(picks)[0]).toMatchObject({ n: 1, ref: 's1/title' });
  });

  it('「AI에게 가는 내용 보기」는 번호·요소 id·종류·시각·위치·지금 값을 보인다', () => {
    const text = previewPayload('크게', picks, 2, 'doc1', 3);
    expect(text).toContain('[영상 문서] id=doc1 · 최신 3판');
    expect(text).toContain('① 글자 · id=s1/title · 종류=text · 시각=0.50~3.00초 · 위치=x60 y1200 크기=960x240 · 지금 값="돌아온"');
    expect(text).toContain('② 화면 영역 · 시각=2.00초');
  });

  it('「AI에게 가는 내용 보기」에 따라가는 그림 줄이 서버와 같은 모양으로 보인다', () => {
    const marked = previewPayload('크게', picks, 2, 'doc1', 3);
    expect(marked).toContain('[첨부 그림] 빨간 상자와 번호가 고른 곳이다.');
    expect(marked).toContain('- 프레임 1.80초 · 표시 ①');
    expect(marked).toContain('- 프레임 2.00초 · 표시 ②');
    const plain = previewPayload('어때', [], 4.26, 'doc1', 3);
    expect(plain).toContain('- 프레임 4.30초(지금 시각)');
    expect(plain).toContain('- 대표 프레임 3장(15%·50%·85% 지점)');
    // 영상이 아직 없으면 그림도 없다.
    expect(previewPayload('만들어', [], 0, null, null)).not.toContain('[첨부 그림]');
  });

  it('머리줄 설정 한 줄', () => {
    expect(settingsLine({ version: 1, format: 'shorts-vertical', width: 1080, height: 1920, fps: 30, seconds: 12, quality: { name: 'standard' }, meta: { title: '모험' } })).toBe('세로 1080x1920 · 30프레임 · 화질 보통 · 제목 「모험」');
    expect(settingsLine({ version: 1, format: null, width: 800, height: 600, fps: 24, seconds: 1, quality: { name: 'custom' }, meta: { title: null } })).toBe('800x600 · 24프레임 · 화질 직접 지정');
  });
});
