/**
 * Logica pura dei job nella UI (§6.5, §8): elenco ordinato, progresso, stati, raggruppamento
 * per servizio e buffer dei log con deduplica. Nessun IPC qui: lo store e i componenti la
 * usano, i test la verificano senza Tauri.
 */
import type {
  BranchUnion_Serialize,
  ExecutionPolicy,
  Health,
  JobPlan_Serialize,
  JobRequest_Deserialize,
  JobStatus,
  JobSummary_Serialize,
  LogLine,
  OpError_Serialize,
  ServiceRef,
  StepStatus,
  StepSummary_Serialize,
} from './bindings';
import type { MessageKey } from './i18n';

export type Job = JobSummary_Serialize;
export type Step = StepSummary_Serialize;
export type JobRequest = JobRequest_Deserialize;
export type JobPlan = JobPlan_Serialize;
export type OpError = OpError_Serialize;
export type BranchUnion = BranchUnion_Serialize;

/** Job tenuti nella UI (quelli in corso restano sempre). */
export const MAX_JOBS = 50;

export function isActive(job: Job): boolean {
  return job.status === 'running';
}

/** Inserisce o sostituisce un job; dal più recente; oltre `MAX_JOBS` cadono i più vecchi conclusi. */
export function upsertJob(list: readonly Job[], job: Job, max = MAX_JOBS): Job[] {
  const next = list.filter((j) => j.id !== job.id);
  next.push(job);
  next.sort((a, b) => (b.createdAt ?? 0) - (a.createdAt ?? 0) || (a.id < b.id ? 1 : -1));
  if (next.length <= max) {
    return next;
  }
  const out: Job[] = [];
  let finished = 0;
  for (const j of next) {
    if (isActive(j)) {
      out.push(j);
    } else if (finished < max - countActive(next)) {
      out.push(j);
      finished++;
    }
  }
  return out;
}

function countActive(list: readonly Job[]): number {
  return list.filter(isActive).length;
}

const DONE: readonly StepStatus[] = ['succeeded', 'failed', 'skipped', 'cancelled', 'interrupted'];

/** Step conclusi / step totali. */
export function jobProgress(job: Job): { done: number; total: number; ratio: number } {
  const total = job.steps.length;
  const done = job.steps.filter((s) => DONE.includes(s.status)).length;
  return { done, total, ratio: total === 0 ? 1 : done / total };
}

/** Colore/icona di uno step con gli stati di salute del design system. */
export function stepHealth(status: StepStatus): Health {
  switch (status) {
    case 'queued':
    case 'running':
    case 'retrying':
      return 'running';
    case 'failed':
      return 'error';
    case 'cancelled':
    case 'interrupted':
      return 'warning';
    case 'succeeded':
    case 'skipped':
      return 'idle';
    case 'pending':
      return 'unknown';
  }
}

export function jobHealth(status: JobStatus): Health {
  switch (status) {
    case 'running':
      return 'running';
    case 'succeeded':
      return 'idle';
    case 'failed':
    case 'partially_failed':
      return 'error';
    case 'cancelled':
    case 'interrupted':
      return 'warning';
  }
}

export const STEP_LABEL: Readonly<Record<StepStatus, MessageKey>> = {
  pending: 'step.pending',
  queued: 'step.queued',
  running: 'step.running',
  retrying: 'step.retrying',
  succeeded: 'step.succeeded',
  failed: 'step.failed',
  skipped: 'step.skipped',
  cancelled: 'step.cancelled',
  interrupted: 'step.interrupted',
};

export const JOB_LABEL: Readonly<Record<JobStatus, MessageKey>> = {
  running: 'job.running',
  succeeded: 'job.succeeded',
  failed: 'job.failed',
  partially_failed: 'job.partiallyFailed',
  cancelled: 'job.cancelled',
  interrupted: 'job.interrupted',
};

export const POLICY_LABEL: Readonly<Record<ExecutionPolicy, MessageKey>> = {
  continue_on_error: 'policy.continue',
  fail_fast: 'policy.failFast',
  all_or_nothing: 'policy.allOrNothing',
};

/** Step raggruppati per servizio, nell'ordine del job. */
export function stepsByService(job: Job): { service: ServiceRef; steps: Step[] }[] {
  const groups = new Map<string, { service: ServiceRef; steps: Step[] }>();
  for (const step of job.steps) {
    const group = groups.get(step.service.id);
    if (group) {
      group.steps.push(step);
    } else {
      groups.set(step.service.id, { service: step.service, steps: [step] });
    }
  }
  return [...groups.values()];
}

/** Job che toccano almeno uno dei servizi indicati (l'ordine dell'elenco resta). */
export function jobsTouching(jobs: readonly Job[], serviceIds: ReadonlySet<string>): Job[] {
  return jobs.filter((j) => j.steps.some((s) => serviceIds.has(s.service.id)));
}

/** Step falliti che hanno un report (non i bloccati dal preflight senza log?). */
export function failedSteps(job: Job): Step[] {
  return job.steps.filter((s) => s.status === 'failed' && s.error !== null);
}

/** Durata leggibile: `850 ms`, `12 s`, `3 min 5 s`, `1 h 2 min`. */
export function formatDuration(ms: number | null | undefined): string {
  if (ms === null || ms === undefined || !Number.isFinite(ms) || ms < 0) {
    return '–';
  }
  if (ms < 1000) {
    return `${Math.round(ms)} ms`;
  }
  const s = Math.round(ms / 1000);
  if (s < 60) {
    return `${s} s`;
  }
  const m = Math.floor(s / 60);
  if (m < 60) {
    return s % 60 === 0 ? `${m} min` : `${m} min ${s % 60} s`;
  }
  const h = Math.floor(m / 60);
  return m % 60 === 0 ? `${h} h` : `${h} h ${m % 60} min`;
}

export function jobDuration(job: Job, now = Date.now()): number | null {
  const start = job.startedAt ?? job.createdAt;
  if (start === null) {
    return null;
  }
  return (job.finishedAt ?? now) - start;
}

/** Nodo dell'albero da cui ripartire con una richiesta "riprova"/"riprendi" ecc. */
export function followupRequest(
  kind: 'retryFailed' | 'resume' | 'rollback' | 'restoreStashes',
  job: Job,
): JobRequest {
  return { kind, jobId: job.id };
}

/** Esito sintetico del piano per servizio. */
export function planCounts(plan: JobPlan): {
  run: number;
  noop: number;
  skip: number;
  fail: number;
} {
  const out = { run: 0, noop: 0, skip: 0, fail: 0 };
  for (const s of plan.services) {
    out[s.outcome.kind]++;
  }
  return out;
}

// --- Log ----------------------------------------------------------------------------------

/**
 * Buffer delle righe di log di un job: dedupe (storico e diretta possono sovrapporsi),
 * capacità limitata (le righe più vecchie cadono, contate in `dropped`) e indice filtrato
 * per step. Nessuna reattività qui: il componente incrementa una versione a ogni lotto.
 */
export class LogBuffer {
  readonly capacity: number;
  #lines: LogLine[] = [];
  #lastSeq = new Map<string, number>();
  /** Righe scartate per capacità o perse dal canale. */
  dropped = 0;

  constructor(capacity = 100_000) {
    this.capacity = capacity;
  }

  get length(): number {
    return this.#lines.length;
  }

  /** Aggiunge righe; restituisce quante erano nuove. */
  push(lines: readonly LogLine[], lost = 0): number {
    this.dropped += lost;
    let added = 0;
    for (const line of lines) {
      const key = `${line.stepId}\u0000${line.attempt}`;
      const last = this.#lastSeq.get(key);
      if (last !== undefined && line.seq <= last) {
        continue;
      }
      this.#lastSeq.set(key, line.seq);
      this.#lines.push(line);
      added++;
    }
    // Taglio ammortizzato: si compatta solo quando si supera del 25%.
    if (this.#lines.length > this.capacity * 1.25) {
      const extra = this.#lines.length - this.capacity;
      this.#lines = this.#lines.slice(extra);
      this.dropped += extra;
    }
    return added;
  }

  at(index: number): LogLine | undefined {
    return this.#lines[index];
  }

  slice(start: number, end: number): LogLine[] {
    return this.#lines.slice(start, end);
  }

  /** Indici delle righe che soddisfano il filtro (step e testo). */
  filter(stepId: string | null, query: string): number[] {
    const q = query.trim().toLowerCase();
    const out: number[] = [];
    this.#lines.forEach((line, i) => {
      if (stepId !== null && line.stepId !== stepId) return;
      if (q !== '' && !line.text.toLowerCase().includes(q)) return;
      out.push(i);
    });
    return out;
  }

  clear(): void {
    this.#lines = [];
    this.#lastSeq.clear();
    this.dropped = 0;
  }
}

/** Righe visibili di una lista virtualizzata a righe di altezza fissa. */
export function visibleRange(
  scrollTop: number,
  viewport: number,
  rowHeight: number,
  count: number,
  overscan = 8,
): { start: number; end: number } {
  if (count === 0 || rowHeight <= 0) {
    return { start: 0, end: 0 };
  }
  const first = Math.floor(Math.max(0, scrollTop) / rowHeight);
  const visible = Math.ceil(Math.max(0, viewport) / rowHeight);
  const start = Math.max(0, first - overscan);
  const end = Math.min(count, first + visible + overscan);
  return { start, end: Math.max(start, end) };
}

/** Ora di una riga di log (`14:32:05.123`). */
export function formatLogTime(ms: number | null): string {
  if (ms === null || !Number.isFinite(ms)) {
    return '';
  }
  const d = new Date(ms);
  const p = (n: number, w = 2): string => String(n).padStart(w, '0');
  return `${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}.${p(d.getMilliseconds(), 3)}`;
}
