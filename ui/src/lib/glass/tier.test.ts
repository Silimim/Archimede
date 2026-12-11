import { describe, expect, it, vi } from 'vitest';
import {
  analyzeFrames,
  applyProbe,
  baseTier,
  detectEngine,
  detectOs,
  LIVE_GLASS_MAX,
  LiveGlassBudget,
  PROBE_MIN_SAMPLES,
  resolveTier,
  type Environment,
  type FrameStats,
} from './tier';

const WEBVIEW2 =
  'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0';
const WEBKITGTK =
  'Mozilla/5.0 (X11; Ubuntu; Linux x86_64) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Safari/605.1.15';
const FIREFOX = 'Mozilla/5.0 (X11; Linux x86_64; rv:133.0) Gecko/20100101 Firefox/133.0';

const windows: Environment = {
  os: 'windows',
  engine: 'chromium',
  backdropFilter: true,
  cores: 8,
  reducedTransparency: false,
};

function stats(p95: number, samples = 90): FrameStats {
  return { samples, mean: p95 * 0.8, p50: p95 * 0.8, p95, max: p95, longFrames: 0 };
}

describe('rilevamento dell’ambiente', () => {
  it('riconosce il motore dallo user agent', () => {
    expect(detectEngine(WEBVIEW2)).toBe('chromium');
    expect(detectEngine(WEBKITGTK)).toBe('webkit');
    expect(detectEngine(FIREFOX)).toBe('gecko');
    expect(detectEngine('curl/8')).toBe('unknown');
  });

  it('preferisce il sistema riportato da Rust allo user agent', () => {
    expect(detectOs('linux', WEBVIEW2)).toBe('linux');
    expect(detectOs(null, WEBVIEW2)).toBe('windows');
    expect(detectOs(null, WEBKITGTK)).toBe('linux');
    expect(detectOs('freebsd', 'Macintosh; Intel Mac OS X 14_0')).toBe('macos');
    expect(detectOs(null, '')).toBe('unknown');
  });
});

describe('tier di partenza', () => {
  it('Windows con backdrop-filter parte da Alto', () => {
    expect(baseTier(windows)).toEqual({ tier: 'alto', reason: 'default' });
  });

  it('WebKitGTK su Linux usa il finto vetro (Bilanciato)', () => {
    expect(baseTier({ ...windows, os: 'linux', engine: 'webkit' })).toEqual({
      tier: 'bilanciato',
      reason: 'webkitLinux',
    });
  });

  it('senza backdrop-filter o con pochi core scende a Bilanciato', () => {
    expect(baseTier({ ...windows, backdropFilter: false }).reason).toBe('noBackdrop');
    expect(baseTier({ ...windows, cores: 2 })).toEqual({ tier: 'bilanciato', reason: 'fewCores' });
    expect(baseTier({ ...windows, cores: null }).tier).toBe('alto');
  });

  it('la richiesta di meno trasparenza ha la precedenza', () => {
    expect(
      baseTier({ ...windows, os: 'linux', engine: 'webkit', reducedTransparency: true }),
    ).toEqual({ tier: 'prestazioni', reason: 'reducedTransparency' });
  });
});

describe('misura dei frame', () => {
  it('scarta gli intervalli non rappresentativi', () => {
    const s = analyzeFrames([16, 17, 16, 0, -1, Number.NaN, 400, 16, 50]);
    expect(s.samples).toBe(5);
    expect(s.max).toBe(50);
    expect(s.longFrames).toBe(1);
    expect(s.p50).toBe(16);
  });

  it('restituisce zeri senza campioni', () => {
    expect(analyzeFrames([])).toEqual({
      samples: 0,
      mean: 0,
      p50: 0,
      p95: 0,
      max: 0,
      longFrames: 0,
    });
  });

  it('calcola il 95° percentile', () => {
    const intervals = [
      ...Array.from({ length: 90 }, () => 16),
      ...Array.from({ length: 10 }, () => 30),
    ];
    const s = analyzeFrames(intervals);
    expect(s.p95).toBe(30);
    expect(s.mean).toBeCloseTo(17.4, 1);
    expect(s.p50).toBe(16);
  });

  it('frame lenti abbassano il tier di un livello, molto lenti fino a Prestazioni', () => {
    const alto = { tier: 'alto' as const, reason: 'default' as const };
    expect(applyProbe(alto, stats(16))).toBe(alto);
    expect(applyProbe(alto, stats(25))).toEqual({ tier: 'bilanciato', reason: 'slowFrames' });
    expect(applyProbe({ tier: 'bilanciato', reason: 'webkitLinux' }, stats(25))).toEqual({
      tier: 'prestazioni',
      reason: 'slowFrames',
    });
    expect(applyProbe(alto, stats(45))).toEqual({ tier: 'prestazioni', reason: 'verySlowFrames' });
  });

  it('non abbassa oltre Prestazioni e ignora misure troppo corte', () => {
    const low = { tier: 'prestazioni' as const, reason: 'fewCores' as const };
    expect(applyProbe(low, stats(30))).toBe(low);
    const alto = { tier: 'alto' as const, reason: 'default' as const };
    expect(applyProbe(alto, stats(60, PROBE_MIN_SAMPLES - 1))).toBe(alto);
    expect(applyProbe(alto, null)).toBe(alto);
  });
});

describe('decisione finale', () => {
  it('la scelta manuale vince su ambiente e misura', () => {
    const linux: Environment = { ...windows, os: 'linux', engine: 'webkit' };
    expect(resolveTier('alto', linux, stats(80))).toEqual({
      tier: 'alto',
      auto: false,
      reason: 'manual',
    });
  });

  it('in automatico combina ambiente e misura', () => {
    expect(resolveTier('auto', windows, stats(16))).toEqual({
      tier: 'alto',
      auto: true,
      reason: 'default',
    });
    expect(resolveTier('auto', windows, stats(30))).toEqual({
      tier: 'bilanciato',
      auto: true,
      reason: 'slowFrames',
    });
  });
});

describe('budget del blur live', () => {
  it('concede al massimo quattro superfici, le prime arrivate', () => {
    const budget = new LiveGlassBudget();
    expect(budget.max).toBe(LIVE_GLASS_MAX);
    for (const id of ['a', 'b', 'c', 'd']) {
      expect(budget.acquire(id)).toBe(true);
    }
    expect(budget.acquire('e')).toBe(false);
    expect(budget.acquire('a')).toBe(true);
    expect(budget.count).toBe(4);
    budget.release('b');
    expect(budget.acquire('e')).toBe(true);
  });

  it('avvisa gli iscritti solo quando il numero cambia', () => {
    const budget = new LiveGlassBudget(2);
    const listener = vi.fn();
    const stop = budget.subscribe(listener);
    expect(listener).toHaveBeenLastCalledWith(0);
    budget.acquire('a');
    budget.acquire('a');
    budget.release('missing');
    expect(listener).toHaveBeenCalledTimes(2);
    stop();
    budget.release('a');
    expect(listener).toHaveBeenCalledTimes(2);
  });
});
