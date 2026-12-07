/// <reference types="vitest/config" />
import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';

// base './' — 빌드 결과의 자산 주소를 전부 상대로 낸다(`/apps/<id>/` 아래로 대신 전달돼도 깨지지 않게).
export default defineConfig({
  base: './',
  plugins: [react()],
  build: { outDir: 'dist', emptyOutDir: true },
  server: { proxy: { '/video': 'http://127.0.0.1:3500' } },
  test: { environment: 'jsdom', setupFiles: ['./src/test-setup.ts'], globals: false },
});
