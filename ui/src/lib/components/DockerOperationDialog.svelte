<script lang="ts">
  /**
   * Dialog di build e push (§7.3, §7.4, §8.2): modalità, politica e anteprima con le
   * immagini e i tag che verranno prodotti, l'ordine delle build e l'esito dei controlli
   * preliminari (daemon, buildx, spazio, Dockerfile, registry, credenziali). Nessuna
   * modifica prima della conferma; il core ripete il preflight all'avvio.
   */
  import type { DockerMode, ExecutionPolicy, ServicePlan_Serialize } from '../bindings';
  import { DOCKER_DIALOG } from '../actions/catalog';
  import { coreId, findNode, type NodeRef } from '../canvas/scene';
  import { MODE_LABEL, MODE_OF, dockerRequest, planImages } from '../docker';
  import Button from '../glass/Button.svelte';
  import Dialog from '../glass/Dialog.svelte';
  import Icon from '../glass/Icon.svelte';
  import StateBadge from '../glass/StateBadge.svelte';
  import { t } from '../i18n';
  import { POLICY_LABEL, planCounts, type JobPlan, type JobRequest } from '../jobs';
  import { jobs } from '../stores/jobs.svelte';
  import { tools } from '../stores/tools.svelte';
  import { ui } from '../stores/ui.svelte';
  import { workspace } from '../stores/workspace.svelte';

  const request = $derived(ui.dialog && DOCKER_DIALOG.has(ui.dialog.action) ? ui.dialog : null);
  const ref = $derived<NodeRef | null>(
    request && workspace.tree ? findNode(workspace.tree, request.nodeId) : null,
  );
  const nodeId = $derived(ref ? coreId(ref) : null);

  let open = $state(false);
  let mode = $state<DockerMode>('build_push');
  let policy = $state<ExecutionPolicy>('continue_on_error');
  let plan = $state<JobPlan | null>(null);
  let planError = $state<string | null>(null);
  let planning = $state(false);
  let starting = $state(false);
  let startError = $state<string | null>(null);

  $effect(() => {
    const req = request;
    if (!req || !nodeId) {
      open = false;
      return;
    }
    open = true;
    mode = MODE_OF[req.action] ?? 'build_push';
    policy = 'continue_on_error';
    plan = null;
    planError = null;
    startError = null;
  });

  const jobRequest = $derived<JobRequest | null>(
    request && nodeId ? dockerRequest(nodeId, mode, policy) : null,
  );

  // Anteprima: preflight rifatto (con un piccolo ritardo) a ogni cambio di opzioni.
  $effect(() => {
    const req = jobRequest;
    plan = null;
    planError = null;
    if (!req) {
      planning = false;
      return;
    }
    planning = true;
    const timer = setTimeout(() => {
      void jobs.plan(req).then((r) => {
        if (jobRequest !== req) return;
        planning = false;
        if (r.ok) plan = r.data;
        else planError = `${r.error.code}: ${r.error.message}`;
        // Il preflight ha appena letto il daemon: la barra si allinea.
        void tools.refreshDocker(5000);
      });
    }, 200);
    return () => clearTimeout(timer);
  });

  const counts = $derived(plan ? planCounts(plan) : null);
  const totals = $derived(plan ? planImages(plan) : null);
  const projectId = $derived(
    ref?.kind === 'project' ? ref.project.id : ref?.kind === 'service' ? ref.project.id : null,
  );

  function close(): void {
    const focus = ui.dialog?.returnFocus;
    open = false;
    ui.dialog = null;
    focus?.focus({ preventScroll: true });
  }

  function configure(): void {
    if (!projectId || !request) return;
    const returnFocus = request.returnFocus;
    open = false;
    ui.dialog = { action: 'dockerConfig', nodeId: projectId, returnFocus };
  }

  async function confirm(): Promise<void> {
    const req = jobRequest;
    if (!req || starting) return;
    starting = true;
    startError = null;
    const r = await jobs.start(req);
    starting = false;
    if (r.ok) {
      close();
      ui.notify(t('gitDialog.started', { title: r.data.title }), 'info');
    } else {
      startError = `${r.error.code}: ${r.error.message}`;
    }
  }

  function outcomeText(s: ServicePlan_Serialize): string {
    switch (s.outcome.kind) {
      case 'run':
        return s.outcome.description;
      case 'noop':
      case 'skip':
        return s.outcome.reason;
      case 'fail':
        return `${s.outcome.error.code}: ${s.outcome.error.message}${
          s.outcome.error.detail ? ` — ${s.outcome.error.detail}` : ''
        }`;
    }
  }

  function outcomeState(s: ServicePlan_Serialize): 'idle' | 'running' | 'warning' | 'error' {
    switch (s.outcome.kind) {
      case 'run':
        return 'running';
      case 'noop':
        return 'idle';
      case 'skip':
        return 'warning';
      case 'fail':
        return 'error';
    }
  }

  const nodeName = $derived(
    ref?.kind === 'group'
      ? ref.group.name
      : ref?.kind === 'project'
        ? ref.project.name
        : ref?.kind === 'service'
          ? ref.service.name
          : '',
  );
</script>

{#if request && ref}
  <Dialog
    bind:open
    title={t('dockerDialog.title')}
    description={nodeName}
    size="lg"
    onclose={close}
  >
    <div class="form">
      <div class="row">
        <fieldset class="field">
          <legend>{t('gitDialog.operation')}</legend>
          {#each ['build', 'push', 'build_push'] as const as m (m)}
            <label class="radio">
              <input type="radio" bind:group={mode} value={m} />
              {t(MODE_LABEL[m])}
            </label>
          {/each}
        </fieldset>
        <div class="side">
          <label class="field">
            <span>{t('gitDialog.policy')}</span>
            <select bind:value={policy}>
              {#each ['continue_on_error', 'fail_fast', 'all_or_nothing'] as const as p (p)}
                <option value={p}>{t(POLICY_LABEL[p])}</option>
              {/each}
            </select>
          </label>
          {#if projectId}
            <Button size="sm" icon="settings" onclick={configure}>
              {t('dockerDialog.configure')}
            </Button>
          {/if}
        </div>
      </div>

      <section class="preview" aria-live="polite" aria-busy={planning}>
        <h4>{t('dockerDialog.preview')}</h4>
        {#if planning}
          <p class="hint">{t('gitDialog.checking')}</p>
        {:else if planError}
          <p class="error" role="alert">{planError}</p>
        {:else if plan && counts && totals}
          <ul class="checks" aria-label={t('dockerDialog.environment')}>
            {#each plan.checks as c (c.id)}
              <li class={c.status}>
                <Icon
                  name={c.status === 'pass' ? 'ok' : c.status === 'warn' ? 'warning' : 'error'}
                  size={13}
                />
                {c.message}
              </li>
            {/each}
          </ul>
          <p class="summary">
            {t('dockerDialog.counts', {
              ...counts,
              images: totals.images,
              tags: totals.references,
            })}
          </p>
          {#if plan.blocked}
            <p class="blocked" role="alert"><Icon name="error" size={14} /> {plan.blocked}</p>
          {/if}
          {#each plan.warnings as w (w)}
            <p class="warn"><Icon name="warning" size={13} /> {w}</p>
          {/each}
          <ul class="services">
            {#each plan.services as s (s.service.id)}
              <li class="svc">
                <div class="svc-row">
                  <StateBadge state={outcomeState(s)} compact />
                  <span class="name">{s.service.name}</span>
                  <span class="branch">{s.currentBranch ?? '—'}{s.dirty ? ' *' : ''}</span>
                  <span class="what">{outcomeText(s)}</span>
                </div>
                {#if s.outcome.kind === 'run'}
                  {#each s.images as image (image.target)}
                    <div class="image">
                      {#each image.references as reference (reference)}
                        <code>{reference}</code>
                      {/each}
                      <span class="meta">
                        {image.dockerfile}{image.platforms.length > 0
                          ? ` · ${image.platforms.join(', ')}`
                          : ''}{image.after.length > 0
                          ? ` · ${t('dockerDialog.after', { names: image.after.join(', ') })}`
                          : ''}
                      </span>
                    </div>
                  {/each}
                {/if}
                {#each s.checks.filter((c) => c.status !== 'pass' && !outcomeText(s).includes(c.message)) as c, i (c.id + i)}
                  <p class="check-row {c.status}">{c.message}</p>
                {/each}
              </li>
            {/each}
          </ul>
        {/if}
      </section>
      {#if startError}<p class="error" role="alert">{startError}</p>{/if}
    </div>
    {#snippet footer()}
      <Button onclick={close}>{t('common.cancel')}</Button>
      <Button
        variant="primary"
        onclick={confirm}
        loading={starting}
        disabled={!plan || plan.blocked !== null || planning || starting}
      >
        {plan ? t('gitDialog.confirm', { count: plan.runnable }) : t('common.confirm')}
      </Button>
    {/snippet}
  </Dialog>
{/if}

<style>
  .form {
    display: grid;
    gap: var(--space-3);
  }

  .row {
    display: grid;
    grid-template-columns: 1fr 1fr;
    align-items: start;
    gap: var(--space-3);
  }

  .side {
    display: grid;
    gap: var(--space-2);
    justify-items: start;
  }

  .field {
    display: grid;
    gap: 6px;
    margin: 0;
    padding: 0;
    border: none;
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  legend {
    padding: 0;
    margin-bottom: 6px;
  }

  select {
    height: 36px;
    padding: 0 10px;
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-control);
    background: var(--field);
    color: var(--text);
    font-size: var(--text-md);
  }

  select option {
    background: var(--bg-elevated);
  }

  .radio {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--text);
    font-size: var(--text-md);
  }

  p {
    margin: 0;
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  .preview {
    display: grid;
    gap: 6px;
    padding: var(--space-3);
    border: 1px solid var(--line);
    border-radius: 12px;
  }

  h4 {
    margin: 0;
    font-size: var(--text-sm);
    font-weight: var(--weight-semibold);
  }

  .checks {
    display: flex;
    flex-wrap: wrap;
    gap: 4px 14px;
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  .checks li {
    display: inline-flex;
    align-items: center;
    gap: 5px;
  }

  .checks .pass {
    color: var(--text-muted);
  }

  .checks .warn,
  .warn {
    color: var(--state-warn);
  }

  .checks .fail {
    color: var(--state-err);
  }

  .warn,
  .blocked {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .summary {
    color: var(--text);
  }

  .blocked,
  .error {
    color: var(--state-err);
  }

  .services {
    display: grid;
    gap: 6px;
    max-height: 280px;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    list-style: none;
    font-size: var(--text-sm);
  }

  .svc {
    display: grid;
    gap: 2px;
  }

  .svc-row {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  .name {
    flex: none;
    font-weight: var(--weight-semibold);
  }

  .branch {
    flex: none;
    color: var(--text-faint);
    font-family: var(--font-mono);
    font-size: var(--text-xs);
  }

  .what {
    min-width: 0;
    overflow: hidden;
    color: var(--text-muted);
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .image {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 4px 10px;
    padding-left: 30px;
  }

  code {
    font-family: var(--font-mono);
    font-size: var(--text-xs);
    color: var(--text);
    overflow-wrap: anywhere;
  }

  .meta {
    color: var(--text-faint);
    font-size: var(--text-xs);
  }

  .check-row {
    padding-left: 30px;
  }

  .check-row.fail {
    color: var(--state-err);
  }

  .check-row.warn {
    color: var(--state-warn);
  }
</style>
