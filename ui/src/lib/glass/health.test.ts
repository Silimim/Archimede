import { describe, expect, it } from 'vitest';
import type { HealthCounts } from '../bindings';
import { summary } from '../demo';
import {
  healthDescription,
  healthText,
  ringSegments,
  SEVERITY,
  sumCounts,
  worstState,
} from './health';

const EMPTY: HealthCounts = { unknown: 0, idle: 0, running: 0, warning: 0, error: 0, analyzing: 0 };
const counts = (c: Partial<HealthCounts>): HealthCounts => ({ ...EMPTY, ...c });

describe('aggregazione dello stato', () => {
  it('lo stato peggiore segue la priorità della specifica', () => {
    expect(SEVERITY[0]).toBe('error');
    expect(worstState(counts({ idle: 5, warning: 1 }))).toBe('warning');
    expect(worstState(counts({ idle: 5, running: 1, warning: 2 }))).toBe('running');
    expect(worstState(counts({ running: 1, error: 1 }))).toBe('error');
    expect(worstState(EMPTY)).toBe('unknown');
  });

  it('somma i conteggi dei figli', () => {
    expect(sumCounts([counts({ idle: 2 }), counts({ idle: 1, error: 1 }), EMPTY])).toEqual(
      counts({ idle: 3, error: 1 }),
    );
    expect(sumCounts([])).toEqual(EMPTY);
  });
});

describe('anello segmentato', () => {
  it('2 errori su 7 servizi colorano 2/7 dell’anello', () => {
    const segs = ringSegments(counts({ idle: 5, error: 2 }), 703, 3);
    expect(segs.map((s) => s.state)).toEqual(['error', 'idle']);
    expect(segs[0]?.share).toBeCloseTo(2 / 7);
    const usable = 703 - 3 * 2;
    expect(segs[0]?.length).toBeCloseTo((usable * 2) / 7);
    expect(segs[1]?.offset).toBeCloseTo((segs[0]?.length ?? 0) + 3);
    const total = segs.reduce((s, x) => s + x.length, 0) + 3 * segs.length;
    expect(total).toBeCloseTo(703);
  });

  it('un solo stato chiude l’anello, nessuno stato non disegna nulla', () => {
    expect(ringSegments(counts({ idle: 3 }), 100)).toEqual([
      { state: 'idle', share: 1, length: 100, offset: 0 },
    ]);
    expect(ringSegments(EMPTY, 100)).toEqual([]);
  });

  it('un segmento minuscolo resta visibile', () => {
    const segs = ringSegments(counts({ idle: 10_000, error: 1 }), 100);
    expect(segs[0]?.length).toBeGreaterThanOrEqual(1);
  });
});

describe('testo dello stato', () => {
  it('il colore non è l’unico segnale: c’è sempre un testo', () => {
    for (const s of SEVERITY) {
      expect(healthText(s)).not.toBe('');
    }
  });

  it('descrive i dettagli quando ci sono più servizi', () => {
    const text = healthDescription(summary({ idle: 4, error: 2, warning: 1 }));
    expect(text).toContain(healthText('error'));
    expect(text).toContain('2 errori');
    expect(text).toContain('1 da controllare');
    expect(healthDescription(summary({ error: 1 }))).toBe(healthText('error'));
    expect(healthDescription(summary({ error: 3 }), false)).toBe(healthText('error'));
  });
});
