// SPDX-License-Identifier: AGPL-3.0-only
import { afterEach, beforeEach, vi } from 'vitest';
import { forgetLoadedExperiments } from '../lib/experiments';
import '@testing-library/jest-dom/vitest';
import { initializeI18n } from '../i18n';
import { setConfirmPresenter } from '../lib/confirmAction';

// Mock @tauri-apps/api/core — all invoke() calls go through this
vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(),
  convertFileSrc: vi.fn((path: string) => `asset://localhost/${path}`),
}));

// Mock Tauri event system
vi.mock('@tauri-apps/api/event', () => ({
  listen: vi.fn(() => Promise.resolve(() => {})),
  emit: vi.fn(),
}));

// Mock Tauri plugin imports that components use
vi.mock('@tauri-apps/plugin-dialog', () => ({
  open: vi.fn(),
  save: vi.fn(),
  message: vi.fn(),
  ask: vi.fn(),
  confirm: vi.fn(),
}));

// Component tests answer "are you sure?" questions through a window.confirm
// spy; app/ui/lib/confirmAction.test.ts covers the dialog itself.
setConfirmPresenter((message) => Promise.resolve(window.confirm(message)));

vi.mock('@tauri-apps/plugin-fs', () => ({
  readDir: vi.fn(),
  readFile: vi.fn(),
  readTextFile: vi.fn(),
  writeFile: vi.fn(),
  writeTextFile: vi.fn(),
  exists: vi.fn(),
  mkdir: vi.fn(),
  remove: vi.fn(),
  rename: vi.fn(),
  copyFile: vi.fn(),
  stat: vi.fn(),
}));

vi.mock('@tauri-apps/plugin-shell', () => ({
  open: vi.fn(),
}));

await initializeI18n();

// The open screen and tabs are kept per browser tab so a refresh reopens it; each test
// starts as a fresh tab, not on the screen the test before it left.
beforeEach(() => {
  forgetLoadedExperiments();
  try {
    globalThis.sessionStorage?.removeItem('wenlan:current-view:v1');
    globalThis.sessionStorage?.removeItem('wenlan:open-tabs:v1');
    globalThis.sessionStorage?.removeItem('wenlan:right-group:v1');
    globalThis.sessionStorage?.removeItem('wenlan:parked-sides:v1');
  } catch { /* no storage */ }
});

// Every CodeMirror editor adds its own style rules to the document and never drops them.
// Finding an element by role reads all of them, so in a long test file each lookup got
// slower until a test hit its time limit. style-mod keeps its rules under this symbol.
afterEach(() => {
  if (typeof document === 'undefined') return;
  for (const key of Object.getOwnPropertySymbols(document)) {
    if (key.description !== 'styleSet') continue;
    const holder = document as unknown as Record<symbol, { styleTag?: HTMLElement }>;
    holder[key].styleTag?.remove();
    delete holder[key];
  }
});
