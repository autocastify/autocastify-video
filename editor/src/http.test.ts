import { describe, expect, it } from 'vitest';
import { baseUrl } from './http.js';

describe('baseUrl', () => {
  it('폴더 주소는 그대로, 파일·끝 슬래시 없는 주소는 폴더로 맞춘다', () => {
    expect(baseUrl({ origin: 'http://h', pathname: '/' })).toBe('http://h/');
    expect(baseUrl({ origin: 'http://h', pathname: '/apps/video/' })).toBe('http://h/apps/video/');
    expect(baseUrl({ origin: 'http://h', pathname: '/apps/video/index.html' })).toBe('http://h/apps/video/');
  });
});
