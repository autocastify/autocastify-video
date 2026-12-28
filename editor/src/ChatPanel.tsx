/**
 * @author Seok Kyun. Choi.
 * @since 2026-12-06
 */
import { useEffect, useRef, type KeyboardEvent } from 'react';
import { resolveUrl } from './http.js';
import type { ChatMessage, ItemResult, ResultPayload, UserPayload } from './api.js';
import { circled, pickColor, previewPayload, selectionLabel, type Pick } from './model.js';

interface ChatPanelProps {
  messages: ChatMessage[];
  running: boolean;
  engineUp: boolean;
  /** 모델을 못 부르는 까닭 — 있으면 입력칸에 보이고 보내기를 막는다(적던 글은 남는다). */
  modelBlocked: string | null;
  picks: Pick[];
  text: string;
  now: number;
  documentId: string | null;
  version: number | null;
  /** 지금 최신 판 — 마지막 결과가 이 판이면 「앞 판으로 되돌리기」를 보인다. */
  latestVersion: number | null;
  error: string | null;
  onText: (value: string) => void;
  onRemovePick: (n: number) => void;
  onSend: () => void;
  onRevert: () => void;
}

const STATUS_WORD: Record<ItemResult['status'], string> = { done: '고침', failed: '못 고침', ask: '되물음' };

/** 번호 칩 — 색이 화면 테두리·타임라인 막대와 이어진다. */
function Chip({ n, label }: { n: number; label?: string }) {
  return (
    <span className="ve-ref" style={{ ['--c' as string]: pickColor(n) }}>
      {circled(n)}
      {label ? ` ${label}` : ''}
    </span>
  );
}

function Compare({ result }: { result: ResultPayload }) {
  if (!result.compare.length) return null;
  return (
    <div className="ve-thumbs" data-testid="ve-compare">
      {result.compare.flatMap((pair) => [
        <figure key={`${pair.at}-b`}>
          <img src={resolveUrl(pair.before.url)} alt={`${pair.at}초 ${pair.before.version}판`} />
          {pair.at.toFixed(1)}초 · {pair.before.version}판
        </figure>,
        <figure key={`${pair.at}-a`}>
          <img src={resolveUrl(pair.after.url)} alt={`${pair.at}초 ${pair.after.version}판`} />
          {pair.at.toFixed(1)}초 · {pair.after.version}판
        </figure>,
      ])}
    </div>
  );
}

/** 채팅 — 만드는 동안 진행 줄, 답으로 새 판·번호별 결과·전후 프레임·되돌리기, 아래에 고른 곳 번호가 붙는 입력칸. */
export function ChatPanel({ messages, running, engineUp, modelBlocked, picks, text, now, documentId, version, latestVersion, error, onText, onRemovePick, onSend, onRevert }: ChatPanelProps) {
  const endRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    endRef.current?.scrollIntoView?.({ block: 'end' });
  }, [messages.length, running]);

  const lastResultId = [...messages].reverse().find((m) => m.kind === 'result')?.id;
  const canSend = engineUp && !modelBlocked && !running && (text.trim().length > 0 || picks.length > 0);
  const onKey = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (event.key === 'Enter' && !event.shiftKey && !event.nativeEvent.isComposing) {
      event.preventDefault();
      if (canSend) onSend();
    }
  };

  return (
    <div className="ve-chat">
      <div className="ve-log" role="log" aria-live="polite">
        {messages.length === 0 ? <p className="ve-hint">무엇을 만들지 적는다. 예: 「상품 이미지 5장으로 세로 15초 소개 영상 만들어줘」</p> : null}
        {messages.map((message) => {
          if (message.kind === 'status') {
            return (
              <div key={message.id} className="ve-status">
                {message.content}
              </div>
            );
          }
          if (message.role === 'user') {
            const payload = message.payload as UserPayload | null;
            return (
              <div key={message.id} className="ve-msg me">
                <div className="ve-who">나</div>
                {(payload?.selections ?? []).map((selection) => (
                  <Chip key={selection.n} n={selection.n} label={selectionLabel(selection)} />
                ))}{' '}
                {message.content}
              </div>
            );
          }
          if (message.kind === 'error') {
            return (
              <div key={message.id} className="ve-msg ai err">
                <div className="ve-who">AI</div>
                {message.content}
              </div>
            );
          }
          const result = message.payload as ResultPayload | null;
          return (
            <div key={message.id} className="ve-msg ai" data-testid="ve-result">
              <div className="ve-who">AI</div>
              {message.content}
              {result?.settings ? <div className="ve-setline">정한 설정 · {result.settings}</div> : null}
              {result?.version ? (
                <div className="ve-ver">
                  <b>{result.version}판</b>
                  {result.previousVersion ? <span className="ve-note">앞 판 {result.previousVersion}판은 남아 있다</span> : null}
                  {message.id === lastResultId && result.previousVersion && latestVersion === result.version ? (
                    <button type="button" className="ve-ghost" onClick={onRevert}>
                      앞 판으로 되돌리기
                    </button>
                  ) : null}
                </div>
              ) : null}
              {result?.items.length ? (
                <ul className="ve-res">
                  {result.items.map((item) => (
                    <li key={item.n}>
                      <Chip n={item.n} /> <span className={item.status}>{STATUS_WORD[item.status]}</span> — {item.detail}
                    </li>
                  ))}
                </ul>
              ) : null}
              {result ? <Compare result={result} /> : null}
            </div>
          );
        })}
        {running ? <div className="ve-status run">AI가 일하는 중…</div> : null}
        <div ref={endRef} />
      </div>
      <div className="ve-composer">
        <div className="ve-line">
          {picks.map((pick) => (
            <span key={pick.n} className="ve-ref" style={{ ['--c' as string]: pickColor(pick.n) }} data-testid={`ve-pick-${pick.n}`}>
              {circled(pick.n)} {pick.label}
              <button type="button" aria-label={`${circled(pick.n)} 빼기`} onClick={() => onRemovePick(pick.n)}>
                ×
              </button>
            </span>
          ))}
          <textarea
            value={text}
            onChange={(event) => onText(event.target.value)}
            onKeyDown={onKey}
            rows={2}
            disabled={!engineUp}
            placeholder={picks.length ? '고른 곳에 대해 말을 적는다' : '무엇을 만들거나 고칠지 적는다. 화면이나 타임라인에서 고르면 여기에 붙는다.'}
            aria-label="영상 편집 말"
          />
        </div>
        {modelBlocked ? (
          <div className="ve-error" role="status">
            {modelBlocked}
          </div>
        ) : null}
        {error ? <div className="ve-error">{error}</div> : null}
        <div className="ve-tools">
          <button type="button" className="ve-go" onClick={onSend} disabled={!canSend}>
            보내기
          </button>
          <span className="ve-note">엔터로 보낸다 · 고르지 않고 말만 보내면 영상 전체에 대한 말이다</span>
        </div>
        <details className="ve-payload">
          <summary>AI에게 가는 내용 보기</summary>
          <pre>{previewPayload(text, picks, now, documentId, version)}</pre>
        </details>
      </div>
    </div>
  );
}
