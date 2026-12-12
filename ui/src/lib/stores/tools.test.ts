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
