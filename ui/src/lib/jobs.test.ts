import { describe, expect, it } from 'vitest';
import type { LogLine } from './bindings';
import { job, step } from './jobs.fixtures';
import {
  LogBuffer,
  formatDuration,
  formatLogTime,
  jobDuration,
  jobHealth,
  jobProgress,
  jobsTouching,
  planCounts,
  stepHealth,
  stepsByService,
  upsertJob,
  visibleRange,
  type Job,
  type JobPlan,
} from './jobs';

function line(stepId: string, seq: number, text = `riga ${seq}`, attempt = 1): LogLine {
  return { stepId, attempt, seq, ts: 0, stream: 'out', text };
}

describe('elenco dei job', () => {
  it('ordina dal più recente e sostituisce gli aggiornamenti', () => {
    let list = upsertJob([], job('a', 1, 'running'));
    list = upsertJob(list, job('b', 2, 'succeeded'));
    list = upsertJob(list, job('a', 1, 'failed'));
    expect(list.map((j) => `${j.id}:${j.status}`)).toEqual(['b:succeeded', 'a:failed']);
  });

  it('oltre il limite cadono i conclusi più vecchi, mai quelli attivi', () => {
    let list: Job[] = [];
    list = upsertJob(list, job('old-running', 0, 'running'), 3);
    for (let i = 1; i <= 5; i++) list = upsertJob(list, job(`j${i}`, i, 'succeeded'), 3);
    expect(list.map((j) => j.id)).toEqual(['j5', 'j4', 'old-running']);
  });

  it('progresso, stati e raggruppamento per servizio', () => {
    const j = job('x', 0, 'running', [
      step('1', 'svc/a', 'succeeded'),
      step('2', 'svc/a', 'running'),
      step('3', 'svc/b', 'failed'),
      step('4', 'svc/c', 'pending'),
    ]);
    expect(jobProgress(j)).toEqual({ done: 2, total: 4, ratio: 0.5 });
    expect(stepHealth('failed')).toBe('error');
    expect(stepHealth('running')).toBe('running');
    expect(jobHealth('partially_failed')).toBe('error');
    expect(jobHealth('succeeded')).toBe('idle');
    const groups = stepsByService(j);
    expect(groups.map((g) => [g.service.id, g.steps.length])).toEqual([
      ['svc/a', 2],
      ['svc/b', 1],
      ['svc/c', 1],
    ]);
  });

  it('trova i job che toccano un insieme di servizi', () => {
    const list = [
      job('new', 2, 'failed', [step('1', 'svc/b', 'failed')]),
      job('old', 1, 'succeeded', [step('1', 'svc/a', 'succeeded')]),
    ];
    expect(jobsTouching(list, new Set(['svc/a'])).map((j) => j.id)).toEqual(['old']);
    expect(jobsTouching(list, new Set(['svc/a', 'svc/b'])).map((j) => j.id)).toEqual([
      'new',
      'old',
    ]);
    expect(jobsTouching(list, new Set(['svc/z']))).toEqual([]);
  });

  it('durate leggibili', () => {
    expect(formatDuration(null)).toBe('–');
    expect(formatDuration(850)).toBe('850 ms');
    expect(formatDuration(65_000)).toBe('1 min 5 s');
    expect(jobDuration(job('d', 1000, 'succeeded'))).toBe(1500);
    expect(jobDuration(job('r', 1000, 'running'), 4000)).toBe(3000);
  });

  it('conta gli esiti del piano', () => {
    const plan = {
      services: [
        { outcome: { kind: 'run' } },
        { outcome: { kind: 'run' } },
        { outcome: { kind: 'skip' } },
        { outcome: { kind: 'fail' } },
      ],
    } as unknown as JobPlan;
    expect(planCounts(plan)).toEqual({ run: 2, noop: 0, skip: 1, fail: 1 });
  });
});

describe('buffer del log', () => {
  it('scarta i duplicati tra storico e diretta', () => {
    const b = new LogBuffer();
    expect(b.push([line('s1', 1), line('s1', 2), line('s2', 3)])).toBe(3);
    // La diretta riparte da righe già ricevute con lo storico.
    expect(b.push([line('s1', 2), line('s2', 3), line('s1', 4)])).toBe(1);
    expect(b.length).toBe(4);
    // Un nuovo tentativo dello stesso step ha la sua sequenza.
    expect(b.push([line('s1', 1, 'retry', 2)])).toBe(1);
  });

  it('filtra per step e testo', () => {
    const b = new LogBuffer();
    b.push([line('s1', 1, 'Fetching origin'), line('s2', 2, 'fatal: boom'), line('s1', 3, 'done')]);
    expect(b.filter('s1', '')).toEqual([0, 2]);
    expect(b.filter(null, 'FATAL')).toEqual([1]);
    expect(b.filter('s1', 'fatal')).toEqual([]);
  });

  it('ha una capacità limitata e conta le righe perse', () => {
    const b = new LogBuffer(100);
    const lines = Array.from({ length: 200 }, (_, i) => line('s', i + 1));
    b.push(lines, 7);
    expect(b.length).toBe(100);
    expect(b.at(0)?.seq).toBe(101);
    expect(b.dropped).toBe(107);
    b.clear();
    expect(b.length).toBe(0);
    expect(b.dropped).toBe(0);
  });

  it('regge 10.000 righe al secondo per lotti da 50 ms senza costi quadratici', () => {
    const b = new LogBuffer();
    const started = performance.now();
    let seq = 0;
    // Un minuto di log a 10k righe/s: 1200 lotti da 500 righe.
    for (let batch = 0; batch < 1200; batch++) {
      const lines: LogLine[] = [];
      for (let i = 0; i < 500; i++) lines.push(line('s', ++seq));
      b.push(lines);
    }
    expect(b.length).toBeLessThanOrEqual(125_000);
    expect(b.dropped + b.length).toBe(600_000);
    expect(performance.now() - started).toBeLessThan(5000);
  });
});

describe('lista virtualizzata', () => {
  it('rende solo le righe visibili più un margine', () => {
    expect(visibleRange(0, 180, 18, 0)).toEqual({ start: 0, end: 0 });
    expect(visibleRange(0, 180, 18, 1000)).toEqual({ start: 0, end: 18 });
    expect(visibleRange(1800, 180, 18, 1000)).toEqual({ start: 92, end: 118 });
    expect(visibleRange(18_000, 180, 18, 1000)).toEqual({ start: 992, end: 1000 });
  });

  it('formatta l’ora delle righe', () => {
    expect(formatLogTime(null)).toBe('');
    expect(formatLogTime(new Date(2026, 0, 2, 3, 4, 5, 6).getTime())).toBe('03:04:05.006');
  });
});
