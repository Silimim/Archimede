import { describe, expect, it } from 'vitest';
import { job, step } from '../jobs.fixtures';
import { JobsStore } from './jobs.svelte';
import { ui } from './ui.svelte';

function failedStep(service: string) {
  return { ...step(`${service}#1`, service, 'failed'), attempts: 3 };
}

describe('store dei job (dock)', () => {
  it('tiene attivi e recenti; il dock mostra il più recente se nulla è selezionato', () => {
    const store = new JobsStore();
    expect(store.selected).toBeNull();
    store.apply(job('a', 1, 'succeeded'));
    store.apply(job('b', 2, 'running'));
    expect(store.active.map((j) => j.id)).toEqual(['b']);
    expect(store.selected?.id).toBe('b');
    store.select('a');
    expect(store.selected?.id).toBe('a');
    store.apply(job('b', 2, 'failed'));
    expect(store.active).toEqual([]);
  });

  it('collega il menu ai job: ultimo job e job da riprovare per servizio', () => {
    const store = new JobsStore();
    store.apply(job('ok', 1, 'succeeded', [{ ...failedStep('svc/a'), status: 'succeeded' }]));
    store.apply(job('ko', 2, 'partially_failed', [failedStep('svc/b')]));
    expect(store.latestFor(new Set(['svc/a']))?.id).toBe('ok');
    expect(store.retryableFor(new Set(['svc/a']))).toBeNull();
    expect(store.retryableFor(new Set(['svc/a', 'svc/b']))?.id).toBe('ko');
  });

  it('"mostra log" apre il dock sul log dello step', () => {
    const store = new JobsStore();
    store.apply(job('a', 1, 'failed', [failedStep('svc/a')]));
    ui.dockExpanded = false;
    store.showLog('a', 'svc/a#1');
    expect(ui.dockExpanded).toBe(true);
    expect(store.view).toBe('log');
    expect(store.logStep).toBe('svc/a#1');
    store.select('a');
    expect(store.view).toBe('summary');
    expect(store.logStep).toBeNull();
  });

  it('Ctrl+. senza job attivi non annulla nulla; senza Tauri le azioni rispondono DEMO_MODE', async () => {
    const store = new JobsStore();
    store.apply(job('a', 1, 'succeeded'));
    expect(store.cancelActive()).toBe(false);
    const r = await store.start({ kind: 'fetch', nodeId: 'x', policy: 'continue_on_error' });
    expect(r.ok).toBe(false);
    if (!r.ok) expect(r.error.code).toBe('DEMO_MODE');
  });
});
