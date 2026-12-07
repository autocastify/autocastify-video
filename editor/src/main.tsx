import { QueryClient, QueryClientProvider } from '@tanstack/react-query';
import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import './theme.css';
import { VideoEditor } from './VideoEditor.js';

const client = new QueryClient({ defaultOptions: { queries: { retry: false, refetchOnWindowFocus: false } } });

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <QueryClientProvider client={client}>
      <div className="app">
        <h1>영상 편집기</h1>
        <VideoEditor />
      </div>
    </QueryClientProvider>
  </StrictMode>,
);
