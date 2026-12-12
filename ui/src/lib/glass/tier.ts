/**
 * Glass a livelli (§12.3): scelta del tier in base a piattaforma, funzionalità del motore
 * di rendering e tempi di frame misurati all'avvio. Logica pura, testata con Vitest.
 */

export type Tier = 'alto' | 'bilanciato' | 'prestazioni';
export type Quality = 'auto' | Tier;
export type Engine = 'chromium' | 'webkit' | 'gecko' | 'unknown';
export type Os = 'windows' | 'linux' | 'macos' | 'unknown';

export const TIERS: readonly Tier[] = ['alto', 'bilanciato', 'prestazioni'];

/** Ciò che si sa dell'ambiente prima di misurare. */
export interface Environment {
  os: Os;
  engine: Engine;
  /** `backdrop-filter` supportato (anche con prefisso). */
  backdropFilter: boolean;
  /** Core logici della CPU, se noti. */
  cores: number | null;
  /** L'utente ha chiesto meno trasparenza al sistema. */
  reducedTransparency: boolean;
}

/** Statistiche dei frame misurati (intervalli tra frame, in ms). */
export interface FrameStats {
  samples: number;
  mean: number;
  p50: number;
  p95: number;
  max: number;
  /** Frame oltre i 33 ms (sotto i 30 fps). */
  longFrames: number;
}

/** Motivo della scelta, come chiave i18n con parametri. */
export type TierReason =
  | 'manual'
  | 'default'
  | 'noBackdrop'
  | 'webkitLinux'
  | 'fewCores'
  | 'reducedTransparency'
  | 'slowFrames'
  | 'verySlowFrames';

export interface TierDecision {
  tier: Tier;
  /** Scelto automaticamente (qualità "Auto"). */
  auto: boolean;
  reason: TierReason;
}

/** Motore di rendering dallo user agent. WebKitGTK non contiene "Chrome". */
export function detectEngine(userAgent: string): Engine {
  if (/Edg\/|Chrome\/|Chromium\//.test(userAgent)) {
    return 'chromium';
  }
  if (/Firefox\//.test(userAgent)) {
    return 'gecko';
  }
  if (/AppleWebKit\//.test(userAgent)) {
    return 'webkit';
  }
  return 'unknown';
}

/** Sistema operativo dal valore di `app_info` (Rust) o, in mancanza, dallo user agent. */
export function detectOs(fromRust: string | null, userAgent: string): Os {
  if (fromRust === 'windows' || fromRust === 'linux' || fromRust === 'macos') {
    return fromRust;
  }
  if (/Windows/.test(userAgent)) {
    return 'windows';
  }
  if (/Mac OS X|Macintosh/.test(userAgent)) {
    return 'macos';
  }
  if (/Linux|X11/.test(userAgent)) {
    return 'linux';
  }
  return 'unknown';
}

/** Tier iniziale, prima della misura dei frame. */
export function baseTier(env: Environment): { tier: Tier; reason: TierReason } {
  if (env.reducedTransparency) {
    return { tier: 'prestazioni', reason: 'reducedTransparency' };
  }
  if (!env.backdropFilter) {
    return { tier: 'bilanciato', reason: 'noBackdrop' };
  }
  // WebKitGTK: blur live lento, e rotto con alcune GPU NVIDIA (§3.3).
  if (env.engine === 'webkit' && env.os === 'linux') {
    return { tier: 'bilanciato', reason: 'webkitLinux' };
  }
  if (env.cores !== null && env.cores <= 2) {
    return { tier: 'bilanciato', reason: 'fewCores' };
  }
  return { tier: 'alto', reason: 'default' };
}

/** Soglie della misura all'avvio (ms per frame, 95° percentile). */
export const PROBE_SLOW_P95 = 22;
export const PROBE_VERY_SLOW_P95 = 40;
/** Sotto questo numero di frame la misura non è affidabile e viene ignorata. */
export const PROBE_MIN_SAMPLES = 30;

/** Abbassa il tier se i frame misurati sono lenti. Non lo alza mai. */
export function applyProbe(
  current: { tier: Tier; reason: TierReason },
  stats: FrameStats | null,
): { tier: Tier; reason: TierReason } {
  if (!stats || stats.samples < PROBE_MIN_SAMPLES) {
    return current;
  }
  if (stats.p95 > PROBE_VERY_SLOW_P95) {
    return { tier: 'prestazioni', reason: 'verySlowFrames' };
  }
  if (stats.p95 > PROBE_SLOW_P95) {
    const lower =
      TIERS[Math.min(TIERS.indexOf(current.tier) + 1, TIERS.length - 1)] ?? current.tier;
    return lower === current.tier ? current : { tier: lower, reason: 'slowFrames' };
  }
  return current;
}

/** Decisione finale: la scelta manuale vince sempre su quella automatica. */
export function resolveTier(
  quality: Quality,
  env: Environment,
  stats: FrameStats | null,
): TierDecision {
  if (quality !== 'auto') {
    return { tier: quality, auto: false, reason: 'manual' };
  }
  const decided = applyProbe(baseTier(env), stats);
  return { ...decided, auto: true };
}

/**
 * Statistiche degli intervalli tra frame. Gli intervalli enormi (finestra nascosta,
 * debugger, primo frame) non sono rappresentativi e vengono scartati.
 */
export function analyzeFrames(intervals: readonly number[], outlierMs = 250): FrameStats {
  const valid = intervals.filter((v) => Number.isFinite(v) && v > 0 && v < outlierMs);
  if (valid.length === 0) {
    return { samples: 0, mean: 0, p50: 0, p95: 0, max: 0, longFrames: 0 };
  }
  const sorted = [...valid].sort((a, b) => a - b);
  const at = (q: number): number =>
    sorted[Math.min(sorted.length - 1, Math.floor(q * (sorted.length - 1)))] ?? 0;
  const sum = valid.reduce((a, b) => a + b, 0);
  return {
    samples: valid.length,
    mean: sum / valid.length,
    p50: at(0.5),
    p95: at(0.95),
    max: sorted[sorted.length - 1] ?? 0,
    longFrames: valid.filter((v) => v > 33.4).length,
  };
}

/** Numero massimo di superfici con blur live contemporanee (§12.3). */
export const LIVE_GLASS_MAX = 4;

/**
 * Slot di blur live: le superfici grandi li chiedono, le altre ricadono sul finto vetro.
 * Le prime arrivate vincono; uno slot liberato torna disponibile.
 */
export class LiveGlassBudget {
  readonly max: number;
  #holders = new Set<string>();
  #listeners = new Set<(count: number) => void>();

  constructor(max = LIVE_GLASS_MAX) {
    this.max = max;
  }

  get count(): number {
    return this.#holders.size;
  }

  acquire(id: string): boolean {
    if (this.#holders.has(id)) {
      return true;
    }
    if (this.#holders.size >= this.max) {
      return false;
    }
    this.#holders.add(id);
    this.#emit();
    return true;
  }

  release(id: string): void {
    if (this.#holders.delete(id)) {
      this.#emit();
    }
  }

  subscribe(listener: (count: number) => void): () => void {
    this.#listeners.add(listener);
    listener(this.count);
    return () => this.#listeners.delete(listener);
  }

  #emit(): void {
    for (const l of this.#listeners) {
      l(this.count);
    }
  }
}

export const liveGlass = new LiveGlassBudget();
