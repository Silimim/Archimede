/**
 * Stati di salute nella UI (§4, §6.3): colore, icona e testo (il colore non è mai l'unico
 * segnale) e geometria dell'anello segmentato in proporzione.
 */
import type { Health, HealthCounts, HealthSummary } from '../bindings';
import { t, tn, type MessageKey } from '../i18n';
import type { IconName } from './icons';

/** Dal peggiore al migliore: decide lo stato aggregato e l'ordine dei segmenti. */
export const SEVERITY: readonly Health[] = [
  'error',
  'analyzing',
  'running',
  'warning',
  'unknown',
  'idle',
];

export const HEALTH_META: Readonly<
  Record<Health, { color: string; icon: IconName; label: MessageKey }>
> = {
  idle: { color: 'var(--state-ok)', icon: 'ok', label: 'health.idle' },
  running: { color: 'var(--state-run)', icon: 'running', label: 'health.running' },
  warning: { color: 'var(--state-warn)', icon: 'warning', label: 'health.warning' },
  error: { color: 'var(--state-err)', icon: 'error', label: 'health.error' },
  analyzing: { color: 'var(--state-ai)', icon: 'ai', label: 'health.analyzing' },
  unknown: { color: 'var(--state-unknown)', icon: 'unknown', label: 'health.unknown' },
};

export function healthText(state: Health): string {
  return t(HEALTH_META[state].label);
}

/** Stato peggiore presente nei conteggi (`unknown` se vuoti). */
export function worstState(counts: HealthCounts): Health {
  return SEVERITY.find((s) => counts[s] > 0) ?? 'unknown';
}

/** Somma i conteggi di più nodi (aggregazione verso l'alto). */
export function sumCounts(list: readonly HealthCounts[]): HealthCounts {
  const out: HealthCounts = { unknown: 0, idle: 0, running: 0, warning: 0, error: 0, analyzing: 0 };
  for (const c of list) {
    for (const s of SEVERITY) {
      out[s] += c[s];
    }
  }
  return out;
}

export interface RingSegment {
  state: Health;
  /** Quota dell'anello (0–1). */
  share: number;
  /** Lunghezza del tratto visibile. */
  length: number;
  /** Offset lungo la circonferenza (da ore 12, senso orario). */
  offset: number;
}

/**
 * Segmenti dell'anello di stato: 2 errori su 7 servizi = 2/7 dell'anello rosso (§4).
 * Tra segmenti diversi resta uno spazio `gap`; un solo stato chiude l'anello.
 */
export function ringSegments(counts: HealthCounts, circumference: number, gap = 3): RingSegment[] {
  const present = SEVERITY.filter((s) => counts[s] > 0);
  const total = present.reduce((sum, s) => sum + counts[s], 0);
  if (total === 0) {
    return [];
  }
  if (present.length === 1) {
    const state = present[0] ?? 'unknown';
    return [{ state, share: 1, length: circumference, offset: 0 }];
  }
  const usable = circumference - gap * present.length;
  let offset = 0;
  return present.map((state) => {
    const share = counts[state] / total;
    const length = Math.max(1, usable * share);
    const seg = { state, share, length, offset };
    offset += length + gap;
    return seg;
  });
}

/** Descrizione testuale completa dello stato, per screen reader e tooltip. */
export function healthDescription(health: HealthSummary, totalLabel = true): string {
  const parts: string[] = [healthText(health.state)];
  const c = health.counts;
  const total = SEVERITY.reduce((s, k) => s + c[k], 0);
  if (totalLabel && total > 1) {
    const details: string[] = [];
    if (c.error > 0) details.push(tn('count.errors', c.error));
    if (c.warning > 0) details.push(tn('count.warnings', c.warning));
    if (c.running > 0) details.push(tn('count.running', c.running));
    if (c.analyzing > 0) details.push(tn('count.analyzing', c.analyzing));
    if (details.length > 0) {
      parts.push(details.join(', '));
    }
  }
  return parts.join(': ');
}
