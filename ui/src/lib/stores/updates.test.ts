import { describe, expect, it } from 'vitest';
import { UpdatesStore, type UpdateBackend } from './updates.svelte';

const info = { currentVersion: '1.0.0', version: '1.0.1', notes: 'Correzioni' };

function backend(overrides: Partial<UpdateBackend> = {}): UpdateBackend {
  return {
    check: () => Promise.resolve({ status: 'ok', data: null }),
    install: () => Promise.resolve({ status: 'ok', data: null }),
    ...overrides,
  };
}

describe('aggiornamenti', () => {
  it('distingue aggiornato, disponibile e non configurato', async () => {
    const upToDate = new UpdatesStore(backend());
    await upToDate.check();
    expect(upToDate.phase).toBe('upToDate');

    const available = new UpdatesStore(
      backend({ check: () => Promise.resolve({ status: 'ok', data: info }) }),
    );
    await available.check();
    expect(available.phase).toBe('available');
    expect(available.info?.version).toBe('1.0.1');

    const disabled = new UpdatesStore(
      backend({
        check: () =>
          Promise.resolve({
            status: 'error',
            error: { code: 'UPDATE_DISABLED', message: 'non attivi' },
          }),
      }),
    );
    await disabled.check();
    expect(disabled.phase).toBe('disabled');
    expect(disabled.error).toBeNull();
  });

  it('installa solo la versione mostrata e riporta gli errori', async () => {
    const asked: string[] = [];
    const store = new UpdatesStore(
      backend({
        check: () => Promise.resolve({ status: 'ok', data: info }),
        install: (version) => {
          asked.push(version);
          return Promise.resolve({
            status: 'error',
            error: { code: 'UPDATE_FAILED', message: 'firma non valida' },
          });
        },
      }),
    );
    await store.install();
    expect(asked).toEqual([]);
    await store.check();
    await store.install();
    expect(asked).toEqual(['1.0.1']);
    expect(store.phase).toBe('error');
    expect(store.error).toBe('firma non valida');
  });

  it('un guasto dell’IPC diventa un errore visibile', async () => {
    const store = new UpdatesStore(backend({ check: () => Promise.reject(new Error('rotto')) }));
    await store.check();
    expect(store.phase).toBe('error');
    expect(store.error).toBe('rotto');
  });
});
