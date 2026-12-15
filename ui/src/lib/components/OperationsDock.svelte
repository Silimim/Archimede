<script lang="ts">
  /**
   * Dock delle operazioni (§6.1, §6.5): job attivi e recenti, avanzamento per servizio,
   * report di fine job (con rollback e ripristino degli stash) e log in diretta.
   */
  import { Spring } from 'svelte/motion';
  import Button from '../glass/Button.svelte';
  import GlassPanel from '../glass/GlassPanel.svelte';
  import Icon from '../glass/Icon.svelte';
  import StateBadge from '../glass/StateBadge.svelte';
  import { settle } from '../glass/motion';
  import { getLocale, t } from '../i18n';
  import {
    JOB_LABEL,
    POLICY_LABEL,
    STEP_LABEL,
    followupRequest,
    formatDuration,
    jobDuration,
    jobHealth,
    jobProgress,
    stepHealth,
    stepsByService,
    type Job,
  } from '../jobs';
  import { isAiJob } from '../ai';
  import { ai } from '../stores/ai.svelte';
  import { jobs } from '../stores/jobs.svelte';
  import { settings } from '../stores/settings.svelte';
  import { ui } from '../stores/ui.svelte';
  import ErrorReportDialog from './ErrorReportDialog.svelte';
  import LogViewer from './LogViewer.svelte';

  /** Altezza del pannello aperto; chiuso ne resta visibile solo la barra (transform). */
  const PANEL = 380;
  const BAR = 48;
  const offset = new Spring(PANEL - BAR, { stiffness: 0.14, damping: 0.86 });

  $effect(() => {
    void settle(offset.set(ui.dockExpanded ? 0 : PANEL - BAR, { instant: settings.reducedMotion }));
  });

  const active = $derived(jobs.active);
  const current = $derived(active[0] ?? null);
  const progress = $derived(current ? jobProgress(current) : null);
  const selected = $derived(jobs.selected);
  const latest = $derived(jobs.jobs[0] ?? null);

  // Durata dei job in corso: un tic al secondo solo mentre c'è qualcosa in esecuzione.
  let now = $state(Date.now());
  $effect(() => {
    if (active.length === 0) return;
    const timer = setInterval(() => (now = Date.now()), 1000);
    return () => clearInterval(timer);
  });

  function barStatus(): string {
    if (current && progress) {
      const more = active.length > 1 ? ` ${t('dock.more', { count: active.length - 1 })}` : '';
      return `${current.title} · ${progress.done}/${progress.total}${more}`;
    }
    if (latest) {
      return `${t('dock.last')}: ${latest.title} — ${t(JOB_LABEL[latest.status])}`;
    }
    return t('dock.idle');
  }

  function time(job: Job): string {
    const at = job.createdAt;
    return at === null
      ? ''
      : new Date(at).toLocaleTimeString(getLocale(), { hour: '2-digit', minute: '2-digit' });
  }

  function counts(job: Job): string {
    const c = job.counts;
    const parts: string[] = [];
    if (c.succeeded) parts.push(t('dock.countOk', { count: c.succeeded }));
    if (c.failed) parts.push(t('dock.countFailed', { count: c.failed }));
    if (c.skipped) parts.push(t('dock.countSkipped', { count: c.skipped }));
    if (c.cancelled + c.interrupted)
      parts.push(t('dock.countStopped', { count: c.cancelled + c.interrupted }));
    const running = c.running + c.queued + c.retrying + c.pending;
    if (running) parts.push(t('dock.countRunning', { count: running }));
    return parts.join(' · ');
  }

  const stashes = $derived(
    selected ? selected.steps.filter((s) => s.data.stash !== null && !s.data.stashRestored) : [],
  );
</script>

<div class="wrap" style:transform="translateY({offset.current}px)">
  <GlassPanel live tag="footer" class="dock" aria-label={t('dock.label')}>
    <div class="bar">
      <Icon name="dock" size={16} />
      <span class="title">{t('dock.title')}</span>
      {#if current}
        <span class="pulse" aria-hidden="true"></span>
      {/if}
      <span class="status" role="status">{barStatus()}</span>
      {#if current && progress}
        <span class="progress" aria-hidden="true">
          <span class="fill" style:transform="scaleX({progress.ratio})"></span>
        </span>
        <Button size="sm" variant="ghost" icon="close" onclick={() => jobs.cancel(current.id)}>
          {t('dock.cancel')}
        </Button>
      {/if}
      <div class="spacer"></div>
      <button
        type="button"
        class="toggle"
        aria-expanded={ui.dockExpanded}
        aria-controls="dock-panel"
        onclick={() => (ui.dockExpanded = !ui.dockExpanded)}
      >
        <Icon name="log" size={15} />
        {t('dock.log')}
        <kbd>Ctrl</kbd><kbd>L</kbd>
        <Icon name={ui.dockExpanded ? 'chevronDown' : 'arrowUp'} size={14} />
      </button>
    </div>
    <div id="dock-panel" class="panel" inert={!ui.dockExpanded}>
      {#if jobs.jobs.length === 0}
        <div class="empty">
          <Icon name="dock" size={28} />
          <p class="lead">{t('dock.emptyTitle')}</p>
          <p>{t('dock.emptyBody')}</p>
        </div>
      {:else}
        <ul class="list" aria-label={t('dock.jobs')}>
          {#each jobs.jobs as job (job.id)}
            {@const p = jobProgress(job)}
            <li>
              <button
                type="button"
                class="job"
                class:selected={selected?.id === job.id}
                aria-current={selected?.id === job.id}
                onclick={() => jobs.select(job.id, jobs.view)}
              >
                <StateBadge
                  state={jobHealth(job.status)}
                  compact
                  label={t(JOB_LABEL[job.status])}
                />
                <span class="job-title">{job.title}</span>
                <span class="job-meta">
                  {time(job)} · {job.status === 'running'
                    ? `${p.done}/${p.total}`
                    : t(JOB_LABEL[job.status])}
                </span>
              </button>
            </li>
          {/each}
        </ul>
        {#if selected}
          <section class="detail" aria-label={selected.title}>
            <header>
              <div class="head">
                <h3>{selected.title}</h3>
                <p class="sub">
                  <StateBadge
                    state={jobHealth(selected.status)}
                    label={t(JOB_LABEL[selected.status])}
                  />
                  <span>{counts(selected)}</span>
                  <span>· {formatDuration(jobDuration(selected, now))}</span>
                  <span>· {t(POLICY_LABEL[selected.policy])}</span>
                </p>
              </div>
              <div class="actions">
                {#if selected.status === 'running'}
                  <Button size="sm" icon="close" onclick={() => jobs.cancel(selected.id)}>
                    {t('dock.cancel')}
                  </Button>
                {/if}
                {#if selected.kind === 'ai_analyze' || selected.kind === 'ai_fix'}
                  <Button
                    size="sm"
                    variant="primary"
                    icon="sparkle"
                    onclick={() => (ui.aiSessionId = selected.id)}
                  >
                    {t('dock.aiResult')}
                  </Button>
                {/if}
                {#if selected.canRetryFailed}
                  <Button
                    size="sm"
                    icon="retry"
                    onclick={() => jobs.followup(followupRequest('retryFailed', selected))}
                  >
                    {t('dock.retryFailed')}
                  </Button>
                {/if}
                {#if selected.canResume}
                  <Button
                    size="sm"
                    icon="refresh"
                    onclick={() => jobs.followup(followupRequest('resume', selected))}
                  >
                    {t('dock.resume')}
                  </Button>
                {/if}
                <div class="tabs" role="tablist">
                  <button
                    type="button"
                    role="tab"
                    aria-selected={jobs.view === 'summary'}
                    onclick={() => (jobs.view = 'summary')}
                  >
                    {t('dock.summary')}
                  </button>
                  <button
                    type="button"
                    role="tab"
                    aria-selected={jobs.view === 'log'}
                    onclick={() => (jobs.view = 'log')}
                  >
                    {t('dock.log')}
                  </button>
                </div>
              </div>
            </header>
            {#if jobs.view === 'log'}
              <div class="body log">
                <LogViewer job={selected} />
              </div>
            {:else}
              <div class="body">
                {#if selected.canRollback && selected.status !== 'running'}
                  <div class="callout" role="note">
                    <Icon name="warning" size={16} />
                    <p>{t('dock.mixedState')}</p>
                    <Button
                      size="sm"
                      variant="primary"
                      icon="retry"
                      onclick={() => jobs.followup(followupRequest('rollback', selected))}
                    >
                      {t('dock.rollback')}
                    </Button>
                  </div>
                {/if}
                {#if stashes.length > 0 && selected.status !== 'running' && !ai.fixPending(selected.id)}
                  <div class="callout" role="note">
                    <Icon name="layers" size={16} />
                    <p>
                      {t('dock.stashes', { count: stashes.length })}
                      <span class="mono">{stashes[0]?.data.stash}</span>
                    </p>
                    <Button
                      size="sm"
                      icon="refresh"
                      onclick={() => jobs.followup(followupRequest('restoreStashes', selected))}
                    >
                      {t('dock.restoreStashes')}
                    </Button>
                  </div>
                {/if}
                <ul class="services">
                  {#each stepsByService(selected) as group (group.service.id)}
                    <li>
                      <div class="svc">
                        <span class="svc-name">
                          <span class="project">{group.service.project} /</span>
                          {group.service.name}
                        </span>
                      </div>
                      {#each group.steps as step (step.id)}
                        <div class="step">
                          <StateBadge
                            state={stepHealth(step.status)}
                            compact
                            label={t(STEP_LABEL[step.status])}
                          />
                          <span class="label">{step.label}</span>
                          <span class="note">
                            {t(STEP_LABEL[step.status])}{step.note ? ` · ${step.note}` : ''}
                            {#if step.attempts > 1}· {t('dock.attempts', {
                                count: step.attempts,
                              })}{/if}
                          </span>
                          <span class="step-actions">
                            <button
                              type="button"
                              class="link"
                              onclick={() => jobs.showLog(selected.id, step.id)}
                            >
                              {t('dock.log')}
                            </button>
                            {#if step.status === 'failed' && step.error}
                              <button
                                type="button"
                                class="link"
                                onclick={() =>
                                  (jobs.report = { jobId: selected.id, stepId: step.id })}
                              >
                                {t('dock.report')}
                              </button>
                              {#if !isAiJob(selected.kind) && ai.ready}
                                <button
                                  type="button"
                                  class="link"
                                  onclick={() => ai.analyzeStep(selected.id, step.id)}
                                >
                                  {t('dock.analyze')}
                                </button>
                              {/if}
                            {/if}
                          </span>
                        </div>
                        {#if step.status === 'succeeded' && step.data.pushed.length > 0}
                          <p class="pushed mono">
                            {t('dock.pushed', { reference: step.data.pushed[0] ?? '' })}{step.data
                              .pushed.length > 1
                              ? ` (+${step.data.pushed.length - 1})`
                              : ''}
                          </p>
                        {/if}
                        {#if step.error && step.status === 'failed'}
                          <div class="error">
                            <p>
                              <code>{step.error.code}</code>
                              {step.error.message}
                              {#if step.error.detail}<span class="detail-text">
                                  — {step.error.detail}
                                </span>{/if}
                            </p>
                            {#if step.error.location?.step || step.error.location?.line}
                              <p class="location">
                                {t('dock.failedAt', {
                                  step: [
                                    step.error.location.step,
                                    step.error.location.line
                                      ? `${step.error.location.file ?? 'Dockerfile'}:${step.error.location.line}`
                                      : null,
                                  ]
                                    .filter(Boolean)
                                    .join(' · '),
                                })}
                              </p>
                            {/if}
                            <p class="suggestion">{step.error.suggestion}</p>
                            {#if step.error.files.length > 0}
                              <ul class="files">
                                {#each step.error.files.slice(0, 6) as file (file)}<li class="mono">
                                    {file}
                                  </li>{/each}
                                {#if step.error.files.length > 6}<li>
                                    {t('dock.moreFiles', { count: step.error.files.length - 6 })}
                                  </li>{/if}
                              </ul>
                            {/if}
                          </div>
                        {/if}
                      {/each}
                    </li>
                  {/each}
                </ul>
              </div>
            {/if}
          </section>
        {/if}
      {/if}
    </div>
  </GlassPanel>
</div>

<ErrorReportDialog />

<style>
  .wrap {
    position: absolute;
    left: 10px;
    right: 10px;
    bottom: 10px;
    height: 380px;
    z-index: var(--z-chrome);
    pointer-events: none;
  }

  .wrap :global(.dock) {
    height: 100%;
    border-radius: 16px;
    overflow: hidden;
    pointer-events: auto;
  }

  .bar {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    height: 48px;
    padding: 0 var(--space-3) 0 var(--space-4);
    color: var(--text-muted);
  }

  .title {
    font-weight: var(--weight-semibold);
    color: var(--text);
  }

  .status {
    overflow: hidden;
    font-size: var(--text-sm);
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .pulse {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--state-run);
    animation: pulse 1.6s ease-in-out infinite;
  }

  @keyframes pulse {
    50% {
      opacity: 0.35;
      transform: scale(0.8);
    }
  }

  :global(html[data-idle='true']) .pulse,
  :global(html[data-motion='reduced']) .pulse {
    animation: none;
  }

  .progress {
    flex: none;
    width: 120px;
    height: 4px;
    overflow: hidden;
    border-radius: 2px;
    background: var(--line);
  }

  .fill {
    display: block;
    height: 100%;
    background: var(--state-run);
    transform-origin: left center;
    transition: transform 0.3s ease;
  }

  .spacer {
    flex: 1;
  }

  .toggle {
    display: inline-flex;
    flex: none;
    align-items: center;
    gap: 6px;
    height: 30px;
    padding: 0 10px;
    border: 1px solid var(--line);
    border-radius: var(--radius-control);
    background: transparent;
    color: var(--text-muted);
    font-size: var(--text-sm);
    cursor: pointer;
  }

  .toggle:hover {
    background: var(--hover);
    color: var(--text);
  }

  .panel {
    display: grid;
    grid-template-columns: 260px 1fr;
    height: calc(100% - 48px);
    border-top: 1px solid var(--line);
  }

  .empty {
    display: grid;
    grid-column: 1 / -1;
    place-items: center;
    align-content: center;
    gap: 4px;
    height: 100%;
    text-align: center;
    color: var(--text-faint);
    font-size: var(--text-sm);
  }

  .empty p {
    margin: 0;
    max-width: 520px;
  }

  .lead {
    color: var(--text-muted);
    font-weight: var(--weight-semibold);
  }

  .list {
    margin: 0;
    padding: 6px;
    overflow-y: auto;
    list-style: none;
    border-right: 1px solid var(--line);
  }

  .job {
    display: grid;
    grid-template-columns: auto 1fr;
    grid-template-rows: auto auto;
    column-gap: 8px;
    width: 100%;
    padding: 6px 8px;
    border: none;
    border-radius: 8px;
    background: transparent;
    color: var(--text);
    text-align: left;
    cursor: pointer;
  }

  .job:hover {
    background: var(--hover);
  }

  .job.selected {
    background: color-mix(in oklch, var(--accent) 16%, transparent);
  }

  .job :global(.badge) {
    grid-row: 1 / 3;
    align-self: center;
  }

  .job-title {
    overflow: hidden;
    font-size: var(--text-sm);
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .job-meta {
    font-size: var(--text-xs);
    color: var(--text-faint);
  }

  .detail {
    display: grid;
    grid-template-rows: auto 1fr;
    min-width: 0;
    min-height: 0;
  }

  header {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    padding: 8px var(--space-3);
    border-bottom: 1px solid var(--line);
  }

  .head {
    flex: 1;
    min-width: 0;
  }

  h3 {
    margin: 0;
    overflow: hidden;
    font-size: var(--text-md);
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .sub {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    margin: 2px 0 0;
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  .actions {
    display: flex;
    flex: none;
    align-items: center;
    gap: 6px;
  }

  .tabs {
    display: inline-flex;
    padding: 2px;
    border: 1px solid var(--line);
    border-radius: var(--radius-control);
  }

  .tabs button {
    padding: 3px 10px;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: var(--text-muted);
    font-size: var(--text-sm);
    cursor: pointer;
  }

  .tabs button[aria-selected='true'] {
    background: var(--hover);
    color: var(--text);
  }

  .body {
    min-height: 0;
    overflow-y: auto;
    padding: 8px var(--space-3);
  }

  .body.log {
    padding: 0;
    overflow: hidden;
  }

  .callout {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    margin-bottom: 8px;
    padding: 8px 10px;
    border: 1px solid color-mix(in oklch, var(--state-warn) 45%, transparent);
    border-radius: 10px;
    background: color-mix(in oklch, var(--state-warn) 12%, transparent);
    font-size: var(--text-sm);
  }

  .callout p {
    flex: 1;
    margin: 0;
  }

  .services {
    display: grid;
    gap: 6px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .svc-name {
    font-size: var(--text-sm);
    font-weight: var(--weight-semibold);
  }

  .project {
    color: var(--text-faint);
    font-weight: normal;
  }

  .step {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 2px 0 2px 6px;
    font-size: var(--text-sm);
  }

  .label {
    flex: none;
  }

  .note {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    color: var(--text-muted);
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .step-actions {
    display: inline-flex;
    gap: 2px;
  }

  .link {
    padding: 1px 6px;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: var(--accent);
    font-size: var(--text-sm);
    cursor: pointer;
  }

  .link:hover {
    background: var(--hover);
  }

  .error {
    margin: 2px 0 4px 30px;
    padding: 6px 10px;
    border-left: 2px solid var(--state-err);
    font-size: var(--text-sm);
  }

  .error p {
    margin: 0;
  }

  .error code {
    color: var(--state-err);
  }

  .detail-text {
    color: var(--text-muted);
    overflow-wrap: anywhere;
  }

  .suggestion {
    color: var(--text-muted);
  }

  .location {
    color: var(--text);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    overflow-wrap: anywhere;
  }

  .pushed {
    margin: 0 0 2px 30px;
    color: var(--text-faint);
    overflow-wrap: anywhere;
  }

  .files {
    margin: 4px 0 0;
    padding-left: 16px;
    color: var(--text-muted);
  }

  .mono {
    font-family: var(--font-mono);
    font-size: var(--text-xs);
  }
</style>
