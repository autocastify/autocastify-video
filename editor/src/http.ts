/** 편집기가 엔진을 부르는 얇은 fetch 도구 — 주소는 전부 이 화면이 떠 있는 곳 기준 상대 경로다(`/apps/<id>/` 같은 대신 전달 아래에서도 맞는다). */

/** API 오류 — 상태 코드와 응답 본문(JSON이면 파싱한 값)을 함께 가진다. */
export class ApiError extends Error {
  constructor(
    message: string,
    public readonly status: number,
    public readonly body?: unknown,
  ) {
    super(message);
    this.name = 'ApiError';
  }
}

/** 화면이 떠 있는 폴더 주소(끝에 `/`). 대신 전달 경로가 어떻든 이 아래로 요청한다. */
export function baseUrl(loc: Pick<Location, 'origin' | 'pathname'> = window.location): string {
  const dir = loc.pathname.endsWith('/') ? loc.pathname : loc.pathname.slice(0, loc.pathname.lastIndexOf('/') + 1);
  return `${loc.origin}${dir}`;
}

/** `/video/apis/…` 같은 절대 경로나 상대 경로를 화면 폴더 기준 주소로 바꾼다. 이미 http(s)이면 그대로. */
export function resolveUrl(path: string): string {
  if (/^https?:\/\//.test(path)) return path;
  return `${baseUrl()}${path.replace(/^\/+/, '')}`;
}

function errorMessage(body: unknown, status: number): string {
  const b = body as { message?: unknown; error?: { message?: unknown } } | null;
  const message = b?.error?.message ?? b?.message;
  return typeof message === 'string' && message ? message : `요청에 실패했다. (${status})`;
}

/** JSON 응답을 받는다. 주소는 {@link resolveUrl}을 거친다. */
export async function requestJson<T>(path: string, init?: RequestInit): Promise<T> {
  const response = await fetch(resolveUrl(path), init);
  if (!response.ok) {
    const body = (await response.json().catch(() => null)) as unknown;
    throw new ApiError(errorMessage(body, response.status), response.status, body);
  }
  if (response.status === 204) return undefined as T;
  return (await response.json()) as T;
}
