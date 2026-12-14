<script lang="ts">
  /**
   * Pannello AI (Fase 5, §9): output di agy in diretta, scheda della diagnosi, diff del fix
   * proposto e decisioni (accetta, scarta, itera, riprova l'operazione fallita).
   */
  import { untrack } from 'svelte';
  import {
    CONFIDENCE_LABEL,
    FIX_STATE_LABEL,
    fixPending,
    parseDiff,
    type AiSession,
    type DiffFile,
  } from '../ai';
  import type { Health } from '../bindings';
  import Button from '../glass/Button.svelte';
  import Dialog from '../glass/Dialog.svelte';
  import Icon from '../glass/Icon.svelte';
  import StateBadge from '../glass/StateBadge.svelte';
  import { t, type MessageKey } from '../i18n';
  import { followupRequest, formatDuration } from '../jobs';
  import { ai } from '../stores/ai.svelte';
  import { jobs } from '../stores/jobs.svelte';
  import { ui } from '../stores/ui.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import DiffView from './DiffView.svelte';
  import LogViewer from './LogViewer.svelte';

  const id = $derived(ui.aiSessionId);
  const session = $derived(id ? (ai.session(id) ?? null) : null);
  const job = $derived(id ? (jobs.job(id) ?? null) : null);

  let diff = $state<{ id: string; files: DiffFile[] } | { id: string; error: string } | null>(null);
  let confirm = $state<'stash' | 'discard' | null>(null);
  let feedback = $state('');
  let busy = $state(false);

  // Scrivibile: la chiusura del dialog (Esc, sfondo) la azzera prima di `onclose`.
  let open = $derived(id !== null);

  // Sessione non ancora arrivata dall'evento (pannello aperto da un job): la rilegge.
  $effect(() => {
    if (id && !untrack(() => ai.session(id))) void ai.reload(id);
  });

  // Cambio di sessione: si azzerano le decisioni in sospeso.
  $effect(() => {
    void id;
    untrack(() => {
      confirm = null;
      feedback = '';
      diff = null;
    });
  });

  // Diff del fix, appena la sessione ha finito.
  $effect(() => {
    const s = session;
    if (!s?.fix || s.status === 'running' || s.fix.files.length === 0) return;
    const sid = s.id;
    void untrack(() => ai.diff(sid)).then((r) => {
      if (ui.aiSessionId !== sid) return;
      diff = r.ok ? { id: sid, files: parseDiff(r.data) } : { id: sid, error: r.error.message };
    });
  });

  function close(): void {
    ui.aiSessionId = null;
  }

  const STATUS: Record<AiSession['status'], { state: Health; label: MessageKey }> = {
    running: { state: 'analyzing', label: 'ai.status.running' },
    succeeded: { state: 'idle', label: 'ai.status.succeeded' },
    failed: { state: 'error', label: 'ai.status.failed' },
    cancelled: { state: 'unknown', label: 'ai.status.cancelled' },
    interrupted: { state: 'warning', label: 'ai.status.interrupted' },
  };

  const service = $derived(session?.services.length === 1 ? session.services[0] : undefined);
  const serviceDirty = $derived.by(() => {
    if (!service || !workspace.tree) return false;
    for (const p of workspace.tree.projects) {
      const s = p.services.find((x) => x.id === service.id);
      if (s) return s.git?.dirty ?? false;
    }
    return false;
  });
  const blockingFix = $derived(service ? ai.pendingFor(new Set([service.id])) : null);
  const canFix = $derived(
    session !== null &&
      session.mode === 'analyze' &&
      session.status === 'succeeded' &&
      service !== undefined &&
      blockingFix === null,
  );
  /** Job fallito da cui è partita la sessione, se si può ancora riprovare. */
  const retryJob = $derived.by(() => {
    const source = session?.sources[0];
    const j = source ? jobs.job(source.jobId) : undefined;
    return j?.canRetryFailed ? j : null;
  });

  async function run(action: () => Promise<unknown>): Promise<void> {
    busy = true;
    try {
      await action();
    } finally {
      busy = false;
      confirm = null;
    }
  }

  function proposeFix(): void {
    if (!session) return;
    if (serviceDirty && confirm !== 'stash') {
      confirm = 'stash';
      return;
    }
    const sid = session.id;
    void run(() => ai.fix(sid, serviceDirty ? 'stash' : 'block'));
  }

  function sendIteration(): void {
    const text = feedback.trim();
    if (!session || text === '') return;
    const sid = session.id;
    void run(() => ai.iterate(sid, text)).then(() => (feedback = ''));
  }

  function discard(): void {
    if (!session) return;
    if (confirm !== 'discard') {
      confirm = 'discard';
      return;
    }
    const sid = session.id;
    void run(() => ai.discard(sid));
  }

  function retry(): void {
    if (!retryJob) return;
    const target = retryJob;
    void jobs.followup(followupRequest('retryFailed', target)).then(close);
  }

  function showLog(): void {
    if (!session) return;
    jobs.showLog(session.id);
    close();
  }

  function seconds(s: AiSession): string {
    if (s.createdAt === null || s.finishedAt === null) return '';
    return formatDuration((s.finishedAt - s.createdAt) * 1000);
  }
</script>

<Dialog
  bind:open
  title={session?.title ?? t('ai.title')}
  description={t('ai.description')}
  size="lg"
  onclose={close}
>
  {#if !session}
    <p class="muted">{t('ai.loading')}</p>
  {:else}
    {@const status = STATUS[session.status]}
    <div class="meta">
      <StateBadge state={status.state} label={t(status.label)} />
      <span>{session.mode === 'fix' ? t('ai.modeFix') : t('ai.modeAnalyze')}</span>
      {#if session.model}<span class="mono">· {session.model}</span>{/if}
      {#if session.status !== 'running' && seconds(session)}<span>· {seconds(session)}</span>{/if}
      {#if session.usage}<span>
          · {t('ai.tokens', { count: session.usage.totalTokens.toLocaleString() })}
        </span>{/if}
      {#if session.options.skipPermissions}
        <StateBadge state="warning" compact label={t('ai.skipPermissionsOn')} />
      {/if}
    </div>

    <section class="sources" aria-label={t('ai.sources')}>
      {#each session.sources as source (source.jobId + source.stepId)}
        <p class="source">
          <Icon name="error" size={14} />
          <span class="strong">{source.service.project}/{source.service.name}</span>
          <code>{source.code}</code>
          <span class="muted">{source.message}</span>
        </p>
      {/each}
      {#if session.feedback}
        <p class="source"><Icon name="pencil" size={14} />{session.feedback}</p>
      {/if}
    </section>

    {#if session.status === 'running'}
      <section class="live">
        {#if job}
          <div class="log"><LogViewer {job} compact /></div>
        {:else}
          <p class="muted">{t('log.waiting')}</p>
        {/if}
        <p class="muted small">{t('ai.runningHint')}</p>
      </section>
    {/if}

    {#if session.error}
      <section class="callout error" role="alert">
        <Icon name="error" size={16} />
        <div>
          <p><code>{session.error.code}</code> {session.error.message}</p>
          {#if session.error.detail}<p class="muted small">{session.error.detail}</p>{/if}
          {#if session.error.suggestion}<p class="small">{session.error.suggestion}</p>{/if}
        </div>
      </section>
    {/if}

    {#each session.warnings as warning, i (i)}
      <section class="callout warn" role="note">
        <Icon name="warning" size={16} />
        <p class="small">{warning}</p>
      </section>
    {/each}

    {#if session.diagnosis}
      {@const d = session.diagnosis}
      <section class="card" aria-label={t('ai.diagnosis')}>
        <header>
          <h3><Icon name="sparkle" size={15} /> {t('ai.diagnosis')}</h3>
          <span class="confidence {d.confidence}">
            {t('ai.confidence', { level: t(CONFIDENCE_LABEL[d.confidence]) })}
          </span>
        </header>
        <h4>{t('ai.rootCause')}</h4>
        <p class="text">{d.rootCause}</p>
        {#if d.files.length > 0}
          <h4>{t('ai.files')}</h4>
          <ul class="file-list">
            {#each d.files as file (file)}<li class="mono">{file}</li>{/each}
          </ul>
        {/if}
        <h4>{t('ai.proposedFix')}</h4>
        <p class="text">{d.proposedFix}</p>
      </section>
    {:else if session.response && session.status === 'succeeded'}
      <section class="card">
        <h3><Icon name="sparkle" size={15} /> {t('ai.response')}</h3>
        <p class="text">{session.response}</p>
      </section>
    {/if}

    {#if session.fix}
      {@const fix = session.fix}
      <section class="card" aria-label={t('ai.fix')}>
        <header>
          <h3><Icon name="branch" size={15} /> {t('ai.fix')}</h3>
          <StateBadge
            state={fix.state === 'proposed'
              ? 'warning'
              : fix.state === 'accepted'
                ? 'idle'
                : 'unknown'}
            label={t(FIX_STATE_LABEL[fix.state])}
          />
        </header>
        <p class="small">
          {t('ai.fixBranch')} <span class="mono">{fix.branch}</span>
          {#if fix.baseBranch}· {t('ai.fixBase')} <span class="mono">{fix.baseBranch}</span>{/if}
          {#if fix.stash}· {t('ai.fixStash')} <span class="mono">{fix.stash}</span>{/if}
        </p>
        {#if fix.state === 'accepted'}
          <p class="small">{t('ai.acceptedHint', { branch: fix.branch })}</p>
        {:else if fix.state === 'discarded'}
          <p class="small">{t('ai.discardedHint')}</p>
        {:else if fix.state === 'empty'}
          <p class="small">{t('ai.emptyHint')}</p>
        {:else if fix.state === 'superseded'}
          <p class="small">{t('ai.supersededHint')}</p>
        {/if}
        {#if fix.files.length > 0}
          {#if diff && diff.id === session.id}
            {#if 'files' in diff}
              <DiffView files={diff.files} />
            {:else}
              <p class="muted small">{t('ai.diffUnavailable')} — {diff.error}</p>
            {/if}
          {:else}
            <p class="muted small">{t('ai.diffLoading')}</p>
          {/if}
        {/if}
      </section>
    {/if}

    {#if confirm === 'stash'}
      <div class="callout warn" role="group" aria-label={t('ai.stashTitle')}>
        <Icon name="layers" size={16} />
        <div class="grow">
          <p class="small">{t('ai.stashBody')}</p>
          <div class="row">
            <Button size="sm" variant="primary" loading={busy} onclick={proposeFix}>
              {t('ai.stashConfirm')}
            </Button>
            <Button size="sm" variant="ghost" onclick={() => (confirm = null)}>
              {t('common.cancel')}
            </Button>
          </div>
        </div>
      </div>
    {/if}

    {#if confirm === 'discard' && session.fix}
      <div class="callout error" role="group" aria-label={t('ai.discard')}>
        <Icon name="trash" size={16} />
        <div class="grow">
          <p class="small">
            {t('ai.discardBody', {
              branch: session.fix.branch,
              base: session.fix.baseBranch ?? session.fix.baseHead.slice(0, 7),
            })}
            {#if session.fix.stash}{t('ai.discardStash')}{/if}
          </p>
          <div class="row">
            <Button size="sm" variant="danger" loading={busy} onclick={discard}>
              {t('ai.discardConfirm')}
            </Button>
            <Button size="sm" variant="ghost" onclick={() => (confirm = null)}>
              {t('common.cancel')}
            </Button>
          </div>
        </div>
      </div>
    {/if}

    {#if fixPending(session)}
      <section class="iterate">
        <label for="ai-feedback">{t('ai.iterateLabel')}</label>
        <textarea
          id="ai-feedback"
          rows="2"
          bind:value={feedback}
          placeholder={t('ai.iteratePlaceholder')}></textarea>
      </section>
    {/if}
  {/if}

  {#snippet footer()}
    {#if session}
      <Button variant="ghost" icon="log" onclick={showLog}>{t('ai.showLog')}</Button>
      {#if session.status === 'running'}
        <Button icon="close" onclick={() => jobs.cancel(session.id)}>{t('dock.cancel')}</Button>
      {/if}
      {#if retryJob && session.status !== 'running'}
        <Button icon="retry" onclick={retry}>{t('ai.retry')}</Button>
      {/if}
      {#if canFix}
        <Button variant="primary" icon="sparkle" loading={busy} onclick={proposeFix}>
          {t('ai.proposeFix')}
        </Button>
      {:else if session.mode === 'analyze' && session.status === 'succeeded' && blockingFix}
        <Button icon="branch" onclick={() => blockingFix && (ui.aiSessionId = blockingFix.id)}>
          {t('ai.openPendingFix')}
        </Button>
      {/if}
      {#if fixPending(session)}
        <Button
          icon="refresh"
          loading={busy}
          disabled={feedback.trim() === ''}
          onclick={sendIteration}
        >
          {t('ai.iterate')}
        </Button>
        <Button variant="danger" icon="trash" onclick={discard}>{t('ai.discard')}</Button>
        <Button
          variant="primary"
          icon="check"
          onclick={() => session && void ai.accept(session.id)}
        >
          {t('ai.accept')}
        </Button>
      {/if}
    {/if}
    <Button variant="ghost" onclick={close}>{t('common.close')}</Button>
  {/snippet}
</Dialog>

<style>
  .meta {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    margin-bottom: var(--space-3);
    color: var(--text-muted);
    font-size: var(--text-sm);
  }

  section + section,
  section + .callout,
  .callout + section {
    margin-top: var(--space-3);
  }

  .sources {
    display: grid;
    gap: 4px;
  }

  .source {
    display: flex;
    align-items: baseline;
    gap: 6px;
    margin: 0;
    font-size: var(--text-sm);
  }

  .log {
    height: 260px;
    border: 1px solid var(--line);
    border-radius: var(--radius-card);
    overflow: hidden;
  }

  .card {
    padding: var(--space-3);
    border: 1px solid var(--line);
    border-radius: var(--radius-card);
    background: var(--hover);
  }

  .card header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    margin-bottom: var(--space-2);
  }

  h3 {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    margin: 0;
    font-size: var(--text-md);
  }

  h4 {
    margin: var(--space-2) 0 2px;
    color: var(--text-muted);
    font-size: var(--text-sm);
    font-weight: var(--weight-medium);
  }

  .text {
    margin: 0;
    white-space: pre-wrap;
  }

  .file-list {
    margin: 0;
    padding-left: 18px;
    font-size: var(--text-sm);
  }

  .confidence {
    padding: 2px 8px;
    border-radius: var(--radius-pill);
    border: 1px solid var(--line);
    font-size: var(--text-sm);
  }

  .confidence.alta {
    border-color: color-mix(in oklch, var(--state-ok) 50%, transparent);
  }

  .confidence.bassa {
    border-color: color-mix(in oklch, var(--state-warn) 50%, transparent);
  }

  .callout {
    display: flex;
    align-items: flex-start;
    gap: var(--space-2);
    padding: var(--space-2) var(--space-3);
    border-radius: var(--radius-card);
    border: 1px solid var(--line);
  }

  .callout p {
    margin: 0;
  }

  .callout.error {
    border-color: color-mix(in oklch, var(--state-err) 45%, transparent);
    background: color-mix(in oklch, var(--state-err) 10%, transparent);
  }

  .callout.warn {
    border-color: color-mix(in oklch, var(--state-warn) 45%, transparent);
    background: color-mix(in oklch, var(--state-warn) 10%, transparent);
  }

  .iterate {
    display: grid;
    gap: 4px;
    font-size: var(--text-sm);
  }

  textarea {
    width: 100%;
    resize: vertical;
    padding: 6px 8px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--bg-elevated);
    color: var(--text);
    font: inherit;
  }

  .row {
    display: flex;
    gap: var(--space-2);
    margin-top: var(--space-2);
  }

  .grow {
    flex: 1;
  }

  .strong {
    font-weight: var(--weight-medium);
  }

  .muted {
    color: var(--text-muted);
  }

  .small {
    font-size: var(--text-sm);
  }

  code {
    font-size: 0.92em;
  }
</style>
