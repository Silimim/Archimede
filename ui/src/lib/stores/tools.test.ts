import { describe, expect, it } from 'vitest';
import { toolHealth } from './tools.svelte';

describe('stato degli strumenti', () => {
  it('distingue assente, Docker fermo e disponibile', () => {
    expect(toolHealth(undefined)).toBe('unknown');
    expect(toolHealth({ id: 'git', found: false, path: null, daemon: null })).toBe('missing');
    expect(toolHealth({ id: 'docker', found: true, path: 'docker', daemon: 'stopped' })).toBe(
      'stopped',
    );
    expect(toolHealth({ id: 'docker', found: true, path: 'docker', daemon: 'running' })).toBe('ok');
    expect(toolHealth({ id: 'gh', found: true, path: 'gh', daemon: null })).toBe('ok');
  });
});

describe('stato reale di Docker (§6.4)', () => {
  const found = { id: 'docker', found: true, path: 'docker', daemon: 'running' } as const;
  const daemon = {
    reachable: true,
    version: '29.1.2',
    apiVersion: '1.52',
    platform: 'linux/amd64',
    rootDir: '/var/lib/docker',
    error: null,
  };

  it('il daemon letto con l’API prevale sul rilevamento nel PATH', () => {
    const down = {
      cli: 'docker',
      daemon: { ...daemon, reachable: false, error: 'connessione rifiutata' },
      buildx: null,
      buildxError: 'x',
    };
    expect(toolHealth(found, down)).toBe('stopped');
    expect(toolHealth(found, { cli: 'docker', daemon, buildx: 'v0.30.0', buildxError: null })).toBe(
      'ok',
    );
    expect(toolHealth(found, { ...down, cli: null })).toBe('missing');
    // Lo stato di Docker non riguarda gli altri strumenti.
    expect(toolHealth({ id: 'gh', found: false, path: null, daemon: null }, down)).toBe('missing');
  });
});
