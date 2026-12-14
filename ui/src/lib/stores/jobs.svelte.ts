/**
 * Job nella UI (§6.5): elenco aggiornato dagli eventi `job_updated` / `job_finished`
 * (nessun polling), job selezionato nel dock, avvio/annullamento e azioni collegate.
 *
 * Senza Tauri (anteprima nel browser) le azioni rispondono con `DEMO_MODE`.
 */
import { isTauri } from '@tauri-apps/api/core';
import { commands, events, type CommandError, type ErrorReportView } from '../bindings';
import { t } from '../i18n';
import {
  MAX_JOBS,
  isActive,
  jobsTouching,
  upsertJob,
  type BranchUnion,
  type Job,
  type JobPlan,
  type JobRequest,
} from '../jobs';
import { call } from '../workspace';
import { tools } from './tools.svelte';
import { ui } from './ui.svelte';

export type Outcome<T = void> = { ok: true; data: T } | { ok: false; error: CommandError };

export type DockView = 'summary' | 'log';

export class JobsStore {
  jobs = $state<Job[]>([]);
  /** Job mostrato nel dock. */
  selectedId = $state<string | null>(null);
  view = $state<DockView>('summary');
  /** Filtro del log per step (`null` = tutti). */
  logStep = $state<string | null>(null);
  /** Report Markdown aperto. */
  report = $state<{ jobId: string; stepId: string } | null>(null);
  /** IPC disponibile (false nell'anteprima nel browser e se l'engine non è partito). */
  live = $state(false);

  #unlisten: (() => void)[] = [];

  get active(): Job[] {
    return this.jobs.filter(isActive);
  }

  get selected(): Job | null {
    return this.jobs.find((j) => j.id === this.selectedId) ?? this.jobs[0] ?? null;
  }

  job(id: string): Job | undefined {
    return this.jobs.find((j) => j.id === id);
  }

  /** Il job più recente che tocca i servizi indicati. */
  latestFor(serviceIds: ReadonlySet<string>): Job | null {
    return jobsTouching(this.jobs, serviceIds)[0] ?? null;
  }

  /** Il job concluso più recente con step falliti da riprovare. */
  retryableFor(serviceIds: ReadonlySet<string>): Job | null {
    return jobsTouching(this.jobs, serviceIds).find((j) => j.canRetryFailed) ?? null;
  }

  apply(job: Job): void {
    this.jobs = upsertJob(this.jobs, job);
  }

  async init(): Promise<void> {
    if (!isTauri()) {
      return;
    }
    try {
      this.#unlisten.push(
        await events.jobUpdated.listen((e) => this.apply(e.payload)),
        await events.jobFinished.listen((e) => this.#finished(e.payload)),
      );
    } catch {
      // Eventi non disponibili: l'elenco si aggiorna alle azioni.
    }
    const r = await call(() => commands.listJobs(MAX_JOBS));
    if (r.ok) {
      this.live = true;
      for (const job of r.data) this.apply(job);
    }
  }

  dispose(): void {
    this.#unlisten.forEach((off) => off());
    this.#unlisten = [];
  }

  #finished(job: Job): void {
    this.apply(job);
    // Un job Docker può aver trovato il daemon fermo (o di nuovo attivo).
    if (job.kind.startsWith('docker')) void tools.refreshDocker();
    const failed = job.counts.failed;
    if (job.status === 'succeeded') {
      ui.notify(t('jobToast.succeeded', { title: job.title }), 'success');
    } else if (job.status === 'cancelled') {
      ui.notify(t('jobToast.cancelled', { title: job.title }));
    } else if (failed > 0) {
      ui.notify(t('jobToast.failed', { title: job.title, count: failed }), 'error');
    }
    ui.announce(t('jobToast.finished', { title: job.title }));
  }

  #demo<T>(): Outcome<T> {
    return { ok: false, error: { code: 'DEMO_MODE', message: t('demo.unavailable') } };
  }

  async plan(request: JobRequest): Promise<Outcome<JobPlan>> {
    if (!isTauri()) return this.#demo();
    return call(() => commands.planJob(request));
  }

  /** Avvia un job; con `focus` (default) lo seleziona nel dock e apre il dock. */
  async start(request: JobRequest, { focus = true } = {}): Promise<Outcome<Job>> {
    if (!isTauri()) return this.#demo();
    const r = await call(() => commands.startJob(request));
    if (r.ok) {
      this.apply(r.data);
      if (focus) {
        this.select(r.data.id);
        ui.dockExpanded = true;
      }
    }
    return r;
  }

  /** Avvia un'azione su un job concluso (riprova, riprendi, rollback, stash) con avviso. */
  async followup(request: JobRequest): Promise<void> {
    const r = await this.start(request);
    if (!r.ok) {
      ui.notify(t('jobToast.startFailed'), 'error', `${r.error.code}: ${r.error.message}`);
    }
  }

  async cancel(id: string): Promise<boolean> {
    if (!isTauri()) return false;
    const r = await call(() => commands.cancelJob(id));
    return r.ok && r.data;
  }

  /** Annulla il job attivo più recente (Ctrl+.). */
  cancelActive(): boolean {
    const job = this.active[0];
    if (!job) return false;
    void this.cancel(job.id).then((ok) => {
      if (ok) ui.notify(t('jobToast.cancelling', { title: job.title }));
    });
    return true;
  }

  select(id: string | null, view: DockView = 'summary'): void {
    this.selectedId = id;
    this.view = view;
    this.logStep = null;
  }

  /** Apre il dock sul log di un job (eventualmente filtrato su uno step). */
  showLog(id: string, stepId: string | null = null): void {
    this.selectedId = id;
    this.view = 'log';
    this.logStep = stepId;
    ui.dockExpanded = true;
  }

  async branches(nodeId: string): Promise<Outcome<BranchUnion>> {
    if (!isTauri()) return this.#demo();
    return call(() => commands.listBranches(nodeId));
  }

  async archiveErrors(nodeId: string): Promise<Outcome<number>> {
    if (!isTauri()) return this.#demo();
    return call(() => commands.archiveErrors(nodeId));
  }

  async errorReport(jobId: string, stepId: string): Promise<Outcome<ErrorReportView>> {
    if (!isTauri()) return this.#demo();
    return call(() => commands.getErrorReport(jobId, stepId));
  }

  async openFolder(jobId: string): Promise<void> {
    if (!isTauri()) return;
    const r = await call(() => commands.openJobFolder(jobId));
    if (!r.ok) ui.notify(t('jobToast.folderFailed'), 'error', r.error.message);
  }
}

export const jobs = new JobsStore();
