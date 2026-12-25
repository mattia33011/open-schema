import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import './styles.css';
import App from './App';
import { core } from './api/core';
import { lang } from './lib/lang';

async function start() {
  // E2E tests inject a fake Tauri backend; only in dev builds and in `--mode e2e` builds (used to
  // measure performance), never in the production build.
  if ((import.meta.env.DEV || import.meta.env.MODE === 'e2e') && '__OPEN_SCHEMA_E2E__' in window) {
    (await import('./e2e/mock')).installMock();
  }
  document.documentElement.lang = lang();
  await core.setLanguage(lang()).catch(() => { /* the core keeps its default */ });
  createRoot(document.getElementById('root')!).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
}

start();
