/**
 * Analisi AI nella UI (Fase 5, §9): stato del provider, opzioni delle sessioni, diff del
 * fix e regole dell'analisi automatica. Logica pura, senza IPC (testata con Vitest).
 */
import type {
  AiModel,
  AiOptions_Serialize,
  AiSession_Serialize,
  CommitMessageOptions_Deserialize,
  Confidence_Serialize,
  FixState,
  JobRequest,
  OperationKind,
  ProviderHealth_Serialize,
} from './bindings';
import type { MessageKey } from './i18n';
import type { Job } from './jobs';

export type AiSession = AiSession_Serialize;
export type ProviderHealth = ProviderHealth_Serialize;

/** Stato sintetico del provider per indicatori, onboarding e motivi delle azioni. */
export type AiStatus = 'unknown' | 'missing' | 'unauthenticated' | 'ok';

export function aiStatus(health: ProviderHealth | null): AiStatus {
  if (!health) return 'unknown';
  if (!health.installed) return 'missing';
  if (health.authenticated === false) return 'unauthenticated';
  return health.authenticated === true ? 'ok' : 'unknown';
}

/** Preferenze AI salvate nelle impostazioni della UI. */
export interface AiPreferences {
  /** Id del modello della CLI; stringa vuota: quello predefinito di agy. */
  aiModel: string;
  aiTimeoutSecs: number;
  aiSkipPermissions: boolean;
}

export const AI_TIMEOUT_MIN = 30;
export const AI_TIMEOUT_MAX = 3600;
export const AI_TIMEOUT_DEFAULT = 600;

/** Timeout valido (secondi interi tra minimo e massimo). */
export function clampTimeout(value: unknown): number {
  const n = typeof value === 'number' && Number.isFinite(value) ? Math.round(value) : NaN;
  if (Number.isNaN(n)) return AI_TIMEOUT_DEFAULT;
  return Math.min(AI_TIMEOUT_MAX, Math.max(AI_TIMEOUT_MIN, n));
}

/** Opzioni di una sessione dalle preferenze. */
export function aiOptions(prefs: AiPreferences): AiOptions_Serialize {
  const model = prefs.aiModel.trim();
  return {
    model: model === '' ? null : model,
    timeoutSecs: clampTimeout(prefs.aiTimeoutSecs),
    skipPermissions: prefs.aiSkipPermissions,
  };
}

/**
 * Il modello a minor consumo tra quelli di agy, come lo sceglie il core per i messaggi di
 * commit: Claude Haiku, poi lite/nano/mini, poi flash, poi la variante `low` (parole
 * intere: «gemini» non è «mini»). A parità vince il primo elencato.
 */
export function lightModel(models: readonly AiModel[]): AiModel | null {
  const rank = (m: AiModel): number | null => {
    const words = `${m.id} ${m.name}`.toLowerCase().split(/[^a-z0-9]+/);
    const has = (k: string) => words.includes(k);
    if (has('haiku')) return 0;
    if (has('lite') || has('nano') || has('mini')) return 1;
    if (has('flash')) return 2;
    if (has('low')) return 3;
    return null;
  };
  let best: AiModel | null = null;
  let bestRank = Infinity;
  for (const m of models) {
    const r = rank(m);
    if (r !== null && r < bestRank) {
      best = m;
      bestRank = r;
    }
  }
  return best;
}

/** Opzioni della generazione del messaggio di commit dalle preferenze. */
export function commitMessageOptions(
  prefs: { aiCommitModel: string },
  includeUntracked: boolean,
): CommitMessageOptions_Deserialize {
  const model = prefs.aiCommitModel.trim();
  return { model: model === '' ? null : model, includeUntracked, timeoutSecs: null };
}

/** Oggetto del commit (prima riga) e sua lunghezza consigliata. */
export const COMMIT_SUBJECT_MAX = 72;

export function commitSubject(message: string): string {
  return message.trimStart().split(/\r?\n/, 1)[0]?.trim() ?? '';
}

export const AI_KINDS: ReadonlySet<OperationKind> = new Set(['ai_analyze', 'ai_fix', 'ai_discard']);

export function isAiJob(kind: OperationKind): boolean {
  return AI_KINDS.has(kind);
}

export const CONFIDENCE_LABEL: Readonly<Record<Confidence_Serialize, MessageKey>> = {
  bassa: 'ai.confidence.bassa',
  media: 'ai.confidence.media',
  alta: 'ai.confidence.alta',
};

export const FIX_STATE_LABEL: Readonly<Record<FixState, MessageKey>> = {
  proposed: 'ai.fixState.proposed',
  empty: 'ai.fixState.empty',
  accepted: 'ai.fixState.accepted',
  discarded: 'ai.fixState.discarded',
  superseded: 'ai.fixState.superseded',
};

/** Il fix della sessione attende una decisione (accetta, scarta, itera). */
export function fixPending(session: AiSession): boolean {
  return session.status === 'succeeded' && session.fix?.state === 'proposed';
}

/** Inserisce o aggiorna una sessione, dalla più recente. */
export function upsertSession(list: readonly AiSession[], session: AiSession): AiSession[] {
  const rest = list.filter((s) => s.id !== session.id);
  return [session, ...rest].sort((a, b) => (b.createdAt ?? 0) - (a.createdAt ?? 0)).slice(0, 200);
}

/** La sessione più recente che riguarda almeno uno dei servizi indicati. */
export function latestSession(
  sessions: readonly AiSession[],
  serviceIds: ReadonlySet<string>,
): AiSession | null {
  return sessions.find((s) => s.services.some((svc) => serviceIds.has(svc.id))) ?? null;
}

/** Un fix in attesa di decisione su uno dei servizi indicati. */
export function pendingFix(
  sessions: readonly AiSession[],
  serviceIds: ReadonlySet<string>,
): AiSession | null {
  return (
    sessions.find((s) => fixPending(s) && s.fix !== null && serviceIds.has(s.fix.service.id)) ??
    null
  );
}

// --- Diff -----------------------------------------------------------------------------

export type DiffLineKind = 'add' | 'del' | 'ctx' | 'hunk' | 'meta';

export interface DiffLine {
  kind: DiffLineKind;
  text: string;
}

export interface DiffFile {
  path: string;
  additions: number;
  deletions: number;
  binary: boolean;
  lines: DiffLine[];
}

/** Divide un diff unificato di git per file, con le righe classificate. */
export function parseDiff(text: string): DiffFile[] {
  const files: DiffFile[] = [];
  let current: DiffFile | null = null;
  let inHunk = false;
  for (const raw of text.split(/\r?\n/)) {
    if (raw.startsWith('diff --git ')) {
      const match = /^diff --git a\/(.+) b\/(.+)$/.exec(raw);
      current = {
        path: match?.[2] ?? raw.slice('diff --git '.length),
        additions: 0,
        deletions: 0,
        binary: false,
        lines: [],
      };
      files.push(current);
      inHunk = false;
      continue;
    }
    if (!current) continue;
    if (raw.startsWith('@@')) {
      inHunk = true;
      current.lines.push({ kind: 'hunk', text: raw });
    } else if (!inHunk) {
      if (raw.startsWith('Binary files')) current.binary = true;
      if (raw.startsWith('+++ ') && !raw.startsWith('+++ /dev/null')) {
        current.path = raw.slice(4).replace(/^b\//, '');
      }
    } else if (raw.startsWith('+')) {
      current.additions++;
      current.lines.push({ kind: 'add', text: raw });
    } else if (raw.startsWith('-')) {
      current.deletions++;
      current.lines.push({ kind: 'del', text: raw });
    } else if (raw.startsWith('\\')) {
      current.lines.push({ kind: 'meta', text: raw });
    } else if (raw !== '' || current.lines.length > 0) {
      current.lines.push({ kind: 'ctx', text: raw });
    }
  }
  for (const file of files) {
    while (file.lines.at(-1)?.kind === 'ctx' && file.lines.at(-1)?.text === '') file.lines.pop();
  }
  return files;
}

// --- Analisi automatica (D6) --------------------------------------------------------------

/** Errori che non hanno senso da analizzare (annullamenti, preflight dell'utente). */
const NOT_ANALYZABLE = new Set(['CANCELLED', 'PROCESS_KILLED']);

/**
 * La richiesta di analisi automatica per un job appena fallito, o `null`. Un solo step
 * fallito: analisi di quello step; più step: analisi del nodo del job (tutti gli errori
 * aperti, una sola sessione). Mai per i job AI stessi.
 */
export function autoAnalysisRequest(job: Job, options: AiOptions_Serialize): JobRequest | null {
  if (isAiJob(job.kind)) return null;
  if (job.status !== 'failed' && job.status !== 'partially_failed') return null;
  const failed = job.steps.filter(
    (s) => s.status === 'failed' && s.error !== null && !NOT_ANALYZABLE.has(s.error.code),
  );
  const [first] = failed;
  if (!first) return null;
  if (failed.length === 1) {
    return { kind: 'aiAnalyze', jobId: job.id, stepId: first.id, options };
  }
  if (job.nodeId) {
    return { kind: 'aiAnalyzeNode', nodeId: job.nodeId, options };
  }
  return { kind: 'aiAnalyze', jobId: job.id, stepId: first.id, options };
}
