// @vitest-environment jsdom
import { clearMocks, mockIPC } from '@tauri-apps/api/mocks';
import { afterEach, describe, expect, it } from 'vitest';
import type { AppInfo } from './bindings';
import { loadAppInfo, osLabel } from './app-info';

const sample: AppInfo = {
  version: '0.1.0',
  coreVersion: '0.1.0',
  os: 'windows',
  arch: 'x86_64',
  dataDir: 'C:\\Users\\dev\\AppData\\Local\\Archimede\\data',
  configDir: 'C:\\Users\\dev\\AppData\\Roaming\\Archimede\\config',
  schemaVersion: 1,
};

afterEach(() => {
  clearMocks();
});

describe('loadAppInfo', () => {
  it('restituisce le informazioni del comando app_info', async () => {
    const calls: string[] = [];
    mockIPC((cmd) => {
      calls.push(cmd);
      return sample;
    });

    await expect(loadAppInfo()).resolves.toEqual({ status: 'ready', info: sample });
    expect(calls).toEqual(['app_info']);
  });

  it('riporta l’errore tipizzato restituito dal comando', async () => {
    mockIPC(() => {
      throw { code: 'INTERNAL_INIT', message: 'database non apribile' };
    });

    await expect(loadAppInfo()).resolves.toEqual({
      status: 'error',
      error: { code: 'INTERNAL_INIT', message: 'database non apribile' },
    });
  });

  it('trasforma un guasto dell’IPC in uno stato di errore', async () => {
    mockIPC(() => {
      throw new Error('IPC non disponibile');
    });

    await expect(loadAppInfo()).resolves.toEqual({
      status: 'error',
      error: { code: 'INTERNAL_IPC', message: 'IPC non disponibile' },
    });
  });
});

describe('osLabel', () => {
  it.each([
    ['windows', 'Windows'],
    ['linux', 'Linux'],
    ['macos', 'macOS'],
    ['freebsd', 'freebsd'],
  ])('%s → %s', (os, label) => {
    expect(osLabel(os)).toBe(label);
  });
});
