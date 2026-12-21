/**
 * Sessioni AI e stato di Antigravity CLI (Fase 5). Le sessioni arrivano dall'evento
 * `ai_session_changed` (nessun polling); lo stato di agy si rilegge all'avvio, al ritorno
 * del focus (al massimo ogni 2 minuti) e dalle impostazioni.
 *
 * Analisi, fix, iterazioni e scarti sono job dell'Operation Engine: si avviano dallo
 * store dei job, qui si costruiscono solo le richieste.
 */
import { isTauri } from '@tauri-apps/api/core';
import {
  commands,
  events,
  type CommitMessageDraft_Serialize,
  type DirtyPolicy,
  type JobRequest,
} from '../bindings';
import {
  aiOptions,
  commitMessageOptions,
  aiStatus,
  autoAnalysisRequest,
  fixPending,
  latestSession,
  pendingFix,
  upsertSession,
  type AiSession,
  type AiStatus,
  type ProviderHealth,
} from '../ai';
import { DEMO_AI_DIFF, DEMO_COMMIT_MESSAGE, demoAiSessions } from '../demo';
import { t } from '../i18n';
import type { Job } from '../jobs';
import { call } from '../workspace';
import { jobs, type Outcome } from './jobs.svelte';
import { settings } from './settings.svelte';
import { ui } from './ui.svelte';

/** Il ritorno del focus rilegge lo stato di agy al massimo ogni 2 minuti. */
const FOCUS_REFRESH_MS = 120_000;

const DEMO_HEALTH: ProviderHealth = {
  provider: 'antigravity',
  installed: false,
  path: null,
  version: null,
  authenticated: null,
  models: null,
  error: null,
};

export class AiStore {
  health = $state<ProviderHealth | null>(null);
  checking = $state(false);
  sessions = $state<AiSession[]>([]);
  /** Diff dei fix già letti, per sessione. */
  diffs = $state<Record<string, string>>({});

  #unlisten: (() => void)[] = [];
  #checkedAt = 0;
  #pending: Promise<void> | null = null;

  get status(): AiStatus {
    return aiStatus(this.health);
  }

  /** agy è installato e ha fatto l'accesso. */
  get ready(): boolean {
    return this.status === 'ok';
  }

  session(id: string): AiSession | undefined {
    return this.sessions.find((s) => s.id === id);
  }

  latestFor(serviceIds: ReadonlySet<string>): AiSession | null {
    return latestSession(this.sessions, serviceIds);
  }

  pendingFor(serviceIds: ReadonlySet<string>): AiSession | null {
    return pendingFix(this.sessions, serviceIds);
  }

  fixPending(id: string): boolean {
    const session = this.session(id);
    return session ? fixPending(session) : false;
  }

  apply(session: AiSession): void {
    this.sessions = upsertSession(this.sessions, session);
    // Il fix è cambiato: il diff letto prima non vale più.
    if (session.status !== 'running' && this.diffs[session.id] !== undefined) {
      const rest = { ...this.diffs };
      delete rest[session.id];
      this.diffs = rest;
    }
  }

  async init(): Promise<void> {
    if (!isTauri()) {
      this.health = DEMO_HEALTH;
      this.sessions = demoAiSessions();
      this.diffs = { 'demo-ai-fix': DEMO_AI_DIFF };
      return;
    }
    try {
      this.#unlisten.push(
        await events.aiSessionChanged.listen((e) => this.apply(e.payload)),
        await events.jobFinished.listen((e) => void this.onJobFinished(e.payload)),
      );
    } catch {
      // Eventi non disponibili: le sessioni si rileggono all'apertura del pannello.
    }
    const r = await call(() => commands.listAiSessions(100));
    if (r.ok) for (const s of r.data) this.apply(s);
    await this.refreshHealth(false, false);
  }

  dispose(): void {
    this.#unlisten.forEach((off) => off());
    this.#unlisten = [];
  }

  /**
   * Rilegge lo stato di agy. `models` chiede anche i modelli del piano (qualche secondo);
   * `refresh` ignora la verifica recente del core.
   */
  async refreshHealth(models: boolean, refresh: boolean): Promise<void> {
    if (!isTauri()) return;
    if (this.#pending) return this.#pending;
    this.checking = true;
    this.#pending = (async () => {
      const r = await call(() => commands.aiHealth(models, refresh));
      if (r.ok) this.health = r.data;
      this.#checkedAt = Date.now();
      this.checking = false;
      this.#pending = null;
    })();
    return this.#pending;
  }

  /** Al ritorno del focus: l'utente può aver appena fatto `agy login`. */
  onFocus(): void {
    if (this.status === 'ok' && Date.now() - this.#checkedAt < FOCUS_REFRESH_MS) return;
    if (Date.now() - this.#checkedAt < 5_000) return;
    void this.refreshHealth(false, this.status !== 'ok');
  }

  get options() {
    return aiOptions(settings);
  }

  /** Avvia una richiesta AI e apre il pannello sulla sessione. */
  async #start(request: JobRequest): Promise<Outcome<Job>> {
    const r = await jobs.start(request);
    if (r.ok) {
      ui.aiSessionId = r.data.id;
    } else {
      ui.notify(t('ai.startFailed'), 'error', `${r.error.code}: ${r.error.message}`);
    }
    return r;
  }

  analyzeStep(jobId: string, stepId: string): Promise<Outcome<Job>> {
    return this.#start({ kind: 'aiAnalyze', jobId, stepId, options: this.options });
  }

  /** Analisi degli errori aperti di un nodo (un servizio: analisi singola). */
  analyzeNode(nodeId: string): Promise<Outcome<Job>> {
    return this.#start({ kind: 'aiAnalyzeNode', nodeId, options: this.options });
  }

  fix(sessionId: string, dirty: DirtyPolicy): Promise<Outcome<Job>> {
    return this.#start({ kind: 'aiFix', sessionId, dirty, options: this.options });
  }

  iterate(sessionId: string, feedback: string): Promise<Outcome<Job>> {
    return this.#start({ kind: 'aiIterate', sessionId, feedback, options: this.options });
  }

  async discard(sessionId: string): Promise<boolean> {
    const r = await jobs.start({ kind: 'aiDiscard', sessionId });
    if (!r.ok) ui.notify(t('ai.discardFailed'), 'error', `${r.error.code}: ${r.error.message}`);
    return r.ok;
  }

  async accept(sessionId: string): Promise<boolean> {
    if (!isTauri()) return false;
    const r = await call(() => commands.acceptAiFix(sessionId));
    if (r.ok) {
      this.apply(r.data);
      ui.notify(t('ai.accepted', { branch: r.data.fix?.branch ?? '' }), 'success');
    } else {
      ui.notify(t('ai.acceptFailed'), 'error', r.error.message);
    }
    return r.ok;
  }

  async diff(sessionId: string): Promise<Outcome<string>> {
    const cached = this.diffs[sessionId];
    if (cached !== undefined) return { ok: true, data: cached };
    if (!isTauri()) {
      return { ok: false, error: { code: 'DEMO_MODE', message: t('demo.unavailable') } };
    }
    const r = await call(() => commands.getAiDiff(sessionId));
    if (r.ok) this.diffs = { ...this.diffs, [sessionId]: r.data };
    return r;
  }

  /**
   * Messaggio di commit proposto per le modifiche di un servizio (dialog del push). Il core
   * usa il modello scelto per i commit o il più leggero disponibile; non è un job.
   */
  async commitMessage(
    serviceId: string,
    includeUntracked: boolean,
  ): Promise<Outcome<CommitMessageDraft_Serialize>> {
    if (!isTauri()) {
      await new Promise((r) => setTimeout(r, 600));
      return {
        ok: true,
        data: {
          message: DEMO_COMMIT_MESSAGE,
          model: 'gemini-helium-low',
          usage: null,
          truncated: false,
        },
      };
    }
    return call(() =>
      commands.aiCommitMessage(serviceId, commitMessageOptions(settings, includeUntracked)),
    );
  }

  /** Sessione aggiornata dal core (il pannello la rilegge all'apertura). */
  async reload(sessionId: string): Promise<void> {
    if (!isTauri()) return;
    const r = await call(() => commands.getAiSession(sessionId));
    if (r.ok) this.apply(r.data);
  }

  /** Analisi automatica (D6) di un job appena fallito, se attiva e agy è pronto. */
  async onJobFinished(job: Job): Promise<void> {
    if (!settings.aiAutoAnalyze || !this.ready) return;
    const request = autoAnalysisRequest(job, this.options);
    if (!request) return;
    // Senza togliere al dock il job fallito che l'utente sta guardando.
    const r = await jobs.start(request, { focus: false });
    if (r.ok) {
      ui.notify(t('ai.autoStarted', { title: job.title }));
    }
  }
}

export const ai = new AiStore();
