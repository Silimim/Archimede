<script lang="ts">
  /**
   * Dialog delle operazioni git (§7.1, §7.2, §8.2): cambio branch, fetch/pull e push;
   * opzioni, anteprima con il preflight su tutti i servizi e conferma. Nessuna modifica prima della conferma; il core ripete il
   * preflight all'avvio.
   */
  import type {
    DirtyPolicy,
    ExecutionPolicy,
    MissingBranchPolicy,
    ServicePlan_Serialize,
  } from '../bindings';
  import { GIT_DIALOG } from '../actions/catalog';
  import { coreId, findNode, type NodeRef } from '../canvas/scene';
  import Button from '../glass/Button.svelte';
  import Dialog from '../glass/Dialog.svelte';
  import Icon from '../glass/Icon.svelte';
  import StateBadge from '../glass/StateBadge.svelte';
  import { t, type MessageKey } from '../i18n';
  import {
    POLICY_LABEL,
    planCounts,
    type BranchUnion,
    type JobPlan,
    type JobRequest,
  } from '../jobs';
  import { jobs } from '../stores/jobs.svelte';
  import { ui } from '../stores/ui.svelte';
  import { workspace } from '../stores/workspace.svelte';

  const request = $derived(ui.dialog && GIT_DIALOG.has(ui.dialog.action) ? ui.dialog : null);
  const ref = $derived<NodeRef | null>(
    request && workspace.tree ? findNode(workspace.tree, request.nodeId) : null,
  );
  const nodeId = $derived(ref ? coreId(ref) : null);
  const isSwitch = $derived(request?.action === 'switchBranch');
  const isPush = $derived(request?.action === 'gitPush');

  let open = $state(false);
  let operation = $state<'fetch' | 'pull'>('pull');
  let branch = $state('');
  let missing = $state<MissingBranchPolicy>('skip');
  let dirty = $state<DirtyPolicy>('block');
  let policy = $state<ExecutionPolicy>('continue_on_error');
  let autoRollback = $state(false);
  let setUpstream = $state(false);
  let union = $state<BranchUnion | null>(null);
  let unionError = $state<string | null>(null);
  let plan = $state<JobPlan | null>(null);
  let planError = $state<string | null>(null);
  let planning = $state(false);
  let starting = $state(false);
  let startError = $state<string | null>(null);

  // Nuova richiesta: valori predefiniti e unione dei branch.
  $effect(() => {
    const req = request;
    const id = nodeId;
    if (!req || !id) {
      open = false;
      return;
    }
    open = true;
    operation = 'pull';
    branch = '';
    missing = 'skip';
    dirty = 'block';
    policy = req.action === 'switchBranch' ? 'all_or_nothing' : 'continue_on_error';
    autoRollback = false;
    setUpstream = false;
    union = null;
    unionError = null;
    plan = null;
    planError = null;
    startError = null;
    if (req.action === 'switchBranch') {
      void jobs.branches(id).then((r) => {
        if (request !== req) return;
        if (r.ok) union = r.data;
        else unionError = `${r.error.code}: ${r.error.message}`;
      });
    }
  });

  const jobRequest = $derived.by((): JobRequest | null => {
    if (!request || !nodeId) return null;
    if (request.action === 'switchBranch') {
      const name = branch.trim();
      if (name === '') return null;
      return { kind: 'switchBranch', nodeId, branch: name, missing, dirty, autoRollback, policy };
    }
    if (request.action === 'gitPush') {
      return { kind: 'push', nodeId, setUpstream, policy };
    }
    return operation === 'fetch'
      ? { kind: 'fetch', nodeId, policy }
      : { kind: 'pull', nodeId, dirty, policy };
  });

  const DIRTY_HINT = {
    block: 'gitDialog.dirtyHintBlock',
    stash: 'gitDialog.dirtyHintStash',
    proceed: 'gitDialog.dirtyHintProceed',
    skip: 'gitDialog.dirtyHintSkip',
  } as const satisfies Record<DirtyPolicy, MessageKey>;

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
      });
    }, 200);
    return () => clearTimeout(timer);
  });

  const availability = $derived(union?.branches.find((b) => b.name === branch.trim()) ?? null);
  const total = $derived(union?.services.length ?? 0);
  const counts = $derived(plan ? planCounts(plan) : null);

  function close(): void {
    const focus = ui.dialog?.returnFocus;
    open = false;
    ui.dialog = null;
    focus?.focus({ preventScroll: true });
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
        return `${s.outcome.error.code}: ${s.outcome.error.message}`;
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

  const title = $derived(
    isSwitch
      ? t('gitDialog.switchTitle')
      : isPush
        ? t('gitDialog.pushTitle')
        : t('gitDialog.syncTitle'),
  );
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
  <Dialog bind:open {title} description={nodeName} size="lg" onclose={close}>
    <div class="form">
      {#if isSwitch}
        <label class="field">
          <span>{t('gitDialog.branch')}</span>
          <!-- svelte-ignore a11y_autofocus -->
          <input
            bind:value={branch}
            list="branch-union"
            autofocus
            spellcheck="false"
            placeholder={t('gitDialog.branchPlaceholder')}
            maxlength="250"
          />
          <datalist id="branch-union">
            {#each union?.branches ?? [] as b (b.name)}
              <option value={b.name}>
                {t('gitDialog.availability', {
                  count: b.local.length + b.remoteOnly.length,
                  total,
                })}
              </option>
            {/each}
          </datalist>
        </label>
        {#if unionError}<p class="error">{unionError}</p>{/if}
        {#if union && branch.trim() === ''}
          <ul class="chips" aria-label={t('gitDialog.common')}>
            {#each union.branches.slice(0, 8) as b (b.name)}
              <li>
                <button type="button" class="chip" onclick={() => (branch = b.name)}>
                  <Icon name="branch" size={13} />
                  {b.name}
                  <span class="avail">{b.local.length + b.remoteOnly.length}/{total}</span>
                </button>
              </li>
            {/each}
          </ul>
        {/if}
        {#if availability}
          <p class="hint">
            {t('gitDialog.availabilityDetail', {
              local: availability.local.length,
              remote: availability.remoteOnly.length,
              missing: total - availability.local.length - availability.remoteOnly.length,
            })}
          </p>
        {/if}
        <div class="row">
          <label class="field">
            <span>{t('gitDialog.missing')}</span>
            <select bind:value={missing}>
              <option value="skip">{t('gitDialog.missingSkip')}</option>
              <option value="create_from_default">{t('gitDialog.missingCreate')}</option>
              <option value="abort">{t('gitDialog.missingAbort')}</option>
            </select>
          </label>
          <label class="field">
            <span>{t('gitDialog.dirty')}</span>
            <select bind:value={dirty}>
              <option value="block">{t('gitDialog.dirtyBlock')}</option>
              <option value="stash">{t('gitDialog.dirtyStash')}</option>
              <option value="skip">{t('gitDialog.dirtySkip')}</option>
            </select>
          </label>
        </div>
      {:else if isPush}
        <p class="hint">{t('gitDialog.pushHint')}</p>
        <label class="check">
          <input type="checkbox" bind:checked={setUpstream} />
          {t('gitDialog.setUpstream')}
        </label>
      {:else}
        <fieldset class="field">
          <legend>{t('gitDialog.operation')}</legend>
          <label class="radio">
            <input type="radio" bind:group={operation} value="fetch" />
            {t('gitDialog.fetch')}
          </label>
          <label class="radio">
            <input type="radio" bind:group={operation} value="pull" />
            {t('gitDialog.pull')}
          </label>
        </fieldset>
        {#if operation === 'pull'}
          <label class="field">
            <span>{t('gitDialog.dirty')}</span>
            <select bind:value={dirty}>
              <option value="block">{t('gitDialog.dirtyBlock')}</option>
              <option value="stash">{t('gitDialog.dirtyStashPull')}</option>
              <option value="proceed">{t('gitDialog.dirtyProceed')}</option>
              <option value="skip">{t('gitDialog.dirtySkip')}</option>
            </select>
          </label>
          <p class="hint">{t(DIRTY_HINT[dirty])}</p>
        {/if}
      {/if}
      <div class="row">
        <label class="field">
          <span>{t('gitDialog.policy')}</span>
          <select bind:value={policy}>
            {#each ['continue_on_error', 'fail_fast', 'all_or_nothing'] as const as p (p)}
              <option value={p}>{t(POLICY_LABEL[p])}</option>
            {/each}
          </select>
        </label>
        {#if isSwitch}
          <label class="check">
            <input
              type="checkbox"
              bind:checked={autoRollback}
              disabled={policy === 'all_or_nothing'}
            />
            {policy === 'all_or_nothing'
              ? t('gitDialog.autoRollbackImplied')
              : t('gitDialog.autoRollback')}
          </label>
        {/if}
      </div>

      <section class="preview" aria-live="polite" aria-busy={planning}>
        <h4>{t('gitDialog.preview')}</h4>
        {#if !jobRequest}
          <p class="hint">{t('gitDialog.chooseBranch')}</p>
        {:else if planning}
          <p class="hint">{t('gitDialog.checking')}</p>
        {:else if planError}
          <p class="error" role="alert">{planError}</p>
        {:else if plan && counts}
          <p class="summary">
            {t('gitDialog.counts', counts)}
          </p>
          {#if plan.blocked}
            <p class="blocked" role="alert"><Icon name="error" size={14} /> {plan.blocked}</p>
          {/if}
          <ul class="services">
            {#each plan.services as s (s.service.id)}
              <li>
                <StateBadge state={outcomeState(s)} compact />
                <span class="name">{s.service.name}</span>
                <span class="branch">{s.currentBranch ?? '—'}{s.dirty ? ' *' : ''}</span>
                <span class="what">{outcomeText(s)}</span>
              </li>
              {#each s.checks.filter((c) => c.status !== 'pass' && !outcomeText(s).includes(c.message)) as c (c.id)}
                <li class="check-row {c.status}">{c.message}</li>
              {/each}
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
    align-items: end;
    gap: var(--space-3);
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

  input:not([type='checkbox']):not([type='radio']),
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

  .radio,
  .check {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--text);
    font-size: var(--text-md);
  }

  .chips {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 3px 10px;
    border: 1px solid var(--line);
    border-radius: var(--radius-pill);
    background: transparent;
    color: var(--text);
    font-size: var(--text-sm);
    cursor: pointer;
  }

  .chip:hover {
    background: var(--hover);
  }

  .avail {
    color: var(--text-faint);
    font-variant-numeric: tabular-nums;
  }

  .hint,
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

  .summary {
    color: var(--text);
  }

  .blocked,
  .error {
    color: var(--state-err);
  }

  .blocked {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .services {
    display: grid;
    gap: 2px;
    max-height: 240px;
    margin: 0;
    padding: 0;
    overflow-y: auto;
    list-style: none;
    font-size: var(--text-sm);
  }

  .services li {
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

  .check-row {
    padding-left: 30px;
    color: var(--text-muted);
  }

  .check-row.fail {
    color: var(--state-err);
  }
</style>
