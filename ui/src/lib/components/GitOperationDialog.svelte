<script lang="ts">
  /**
   * Dialog delle operazioni git (§7.1, §7.2, §8.2): cambio branch, fetch/pull e push con
   * commit facoltativo (messaggio scritto o generato dall'AI, §7.2.1); opzioni, anteprima
   * con il preflight su tutti i servizi e conferma. Nessuna modifica prima della conferma;
   * il core ripete il preflight all'avvio.
   */
  import { isTauri } from '@tauri-apps/api/core';
  import { untrack } from 'svelte';
  import type {
    DirtyPolicy,
    ExecutionPolicy,
    MissingBranchPolicy,
    PlannedCommit,
    ServicePlan_Serialize,
  } from '../bindings';
  import { COMMIT_SUBJECT_MAX, commitSubject } from '../ai';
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
  import { ai } from '../stores/ai.svelte';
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
  // Commit prima del push: messaggi per servizio (id del core), generazione con l'AI.
  let commitEnabled = $state(false);
  let includeUntracked = $state(true);
  let messages = $state<Record<string, string>>({});
  let generating = $state<Record<string, boolean>>({});
  let generated = $state<Record<string, { model: string | null; truncated: boolean }>>({});
  let generateErrors = $state<Record<string, string>>({});
  // Modifiche dell'utente per servizio: un messaggio generato non sovrascrive quello che
  // l'utente ha scritto mentre la generazione era in corso.
  let edits: Record<string, number> = {};
  /**
   * Servizi con modifiche da committare, dall'ultimo piano: restano mentre il preflight
   * si rifà (a ogni modifica del messaggio), così i campi non perdono il focus.
   */
  let commitTargets = $state<{ id: string; name: string; commit: PlannedCommit }[]>([]);
  let union = $state<BranchUnion | null>(null);
  let unionError = $state<string | null>(null);
  let plan = $state<JobPlan | null>(null);
  let planError = $state<string | null>(null);
  let planning = $state(false);
  let starting = $state(false);
  let startError = $state<string | null>(null);

  // Nuova richiesta: valori predefiniti e unione dei branch. Dipende solo dalla richiesta:
  // `ref` cambia a ogni aggiornamento dell'albero (salute, watcher) e non deve azzerare il
  // modulo.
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
    // Su un solo servizio il commit è la scelta più comune; su gruppi e progetti va
    // attivato (ogni servizio con modifiche chiede il suo messaggio).
    commitEnabled = req.action === 'gitPush' && untrack(() => singleService(ref));
    includeUntracked = true;
    messages = {};
    edits = {};
    generating = {};
    generated = {};
    generateErrors = {};
    commitTargets = [];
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
      const commit = commitEnabled
        ? {
            messages: Object.entries(messages)
              .filter(([, message]) => message.trim() !== '')
              .map(([serviceId, message]) => ({ serviceId, message })),
            includeUntracked,
          }
        : null;
      return { kind: 'push', nodeId, setUpstream, commit, policy };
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

  // Anteprima: preflight rifatto (con un piccolo ritardo) a ogni cambio di opzioni. Il
  // piano precedente resta visibile, attenuato, finché arriva il nuovo.
  $effect(() => {
    const req = jobRequest;
    planError = null;
    if (!req) {
      plan = null;
      planning = false;
      return;
    }
    planning = true;
    const timer = setTimeout(() => {
      void jobs.plan(req).then((r) => {
        if (jobRequest !== req) return;
        planning = false;
        if (r.ok) {
          plan = r.data;
          commitTargets = r.data.services.flatMap((s) =>
            s.commit ? [{ id: s.service.id, name: s.service.name, commit: s.commit }] : [],
          );
        } else {
          plan = null;
          planError = `${r.error.code}: ${r.error.message}`;
        }
      });
    }, 250);
    return () => clearTimeout(timer);
  });

  function singleService(node: NodeRef | null): boolean {
    return (
      node?.kind === 'service' || (node?.kind === 'project' && node.project.services.length === 1)
    );
  }

  /** agy può rispondere (lo stesso controllo del core); in demo risponde un finto agy. */
  const canGenerate = $derived(
    !isTauri() || (ai.health?.installed === true && ai.health.authenticated !== false),
  );

  function setMessage(id: string, value: string): void {
    messages = { ...messages, [id]: value };
  }

  function editMessage(id: string, value: string): void {
    edits[id] = (edits[id] ?? 0) + 1;
    setMessage(id, value);
  }

  async function generate(id: string): Promise<void> {
    if (generating[id]) return;
    const req = request;
    generating = { ...generating, [id]: true };
    generateErrors = Object.fromEntries(Object.entries(generateErrors).filter(([k]) => k !== id));
    const revision = edits[id] ?? 0;
    const untracked = includeUntracked;
    const r = await ai.commitMessage(id, untracked);
    if (request !== req) return;
    generating = { ...generating, [id]: false };
    if (r.ok && ((edits[id] ?? 0) !== revision || includeUntracked !== untracked)) {
      // L'utente ha scritto nel frattempo (il suo testo vince) o ha cambiato i file del
      // commit (il messaggio descriverebbe altro): la proposta si scarta.
      return;
    }
    if (r.ok) {
      setMessage(id, r.data.message);
      generated = { ...generated, [id]: { model: r.data.model, truncated: r.data.truncated } };
    } else {
      generateErrors = { ...generateErrors, [id]: `${r.error.code}: ${r.error.message}` };
    }
  }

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
          <input type="checkbox" bind:checked={commitEnabled} />
          {t('gitDialog.commit')}
        </label>
        {#if commitEnabled}
          <label class="check sub">
            <input type="checkbox" bind:checked={includeUntracked} />
            {t('gitDialog.includeUntracked')}
          </label>
          {#if plan && !planning && commitTargets.length === 0}
            <p class="hint">{t('gitDialog.commitNothing')}</p>
          {/if}
          {#each commitTargets as target (target.id)}
            {@const message = messages[target.id] ?? ''}
            {@const subject = commitSubject(message)}
            {@const info = generated[target.id]}
            <div class="commit-target">
              <div class="commit-head">
                <label for="commit-{target.id}">
                  {commitTargets.length > 1 || !singleService(ref)
                    ? t('gitDialog.commitMessageFor', { service: target.name })
                    : t('gitDialog.commitMessage')}
                </label>
                <Button
                  size="sm"
                  variant="ghost"
                  icon="sparkle"
                  loading={generating[target.id] ?? false}
                  disabled={!canGenerate}
                  title={canGenerate ? undefined : t('gitDialog.aiUnavailable')}
                  onclick={() => generate(target.id)}
                >
                  {generating[target.id]
                    ? t('gitDialog.generating')
                    : message.trim() === ''
                      ? t('gitDialog.generate')
                      : t('gitDialog.regenerate')}
                </Button>
              </div>
              <textarea
                id="commit-{target.id}"
                value={message}
                oninput={(e) => editMessage(target.id, e.currentTarget.value)}
                rows="3"
                spellcheck="true"
                placeholder={t('gitDialog.commitPlaceholder')}></textarea>
              <p class="hint files">
                {t('gitDialog.commitFiles', { count: target.commit.total })}:
                <span class="mono">{target.commit.files.slice(0, 6).join(', ')}</span>
                {#if target.commit.total > 6}
                  {t('gitDialog.commitMoreFiles', { count: target.commit.total - 6 })}
                {/if}
                {#if target.commit.untrackedExcluded > 0}
                  · {t('gitDialog.commitExcluded', { count: target.commit.untrackedExcluded })}
                {/if}
              </p>
              {#if subject.length > COMMIT_SUBJECT_MAX}
                <p class="hint warn">
                  {t('gitDialog.commitSubjectLong', {
                    count: subject.length,
                    max: COMMIT_SUBJECT_MAX,
                  })}
                </p>
              {/if}
              {#if generateErrors[target.id]}
                <p class="error" role="alert">
                  {t('gitDialog.generateFailed')} — {generateErrors[target.id]}
                </p>
              {:else if info}
                <p class="hint">
                  {t('gitDialog.generatedWith', { model: info.model ?? 'agy' })}
                  {#if info.truncated}{t('gitDialog.generatedTruncated')}{/if}
                </p>
              {/if}
            </div>
          {/each}
        {:else}
          <p class="hint">{t('gitDialog.commitOff')}</p>
        {/if}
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
        {:else if planning && !plan}
          <p class="hint">{t('gitDialog.checking')}</p>
        {:else if planError}
          <p class="error" role="alert">{planError}</p>
        {:else if plan && counts}
          <p class="summary" class:stale={planning}>
            {t('gitDialog.counts', counts)}
          </p>
          {#if plan.blocked}
            <p class="blocked" role="alert"><Icon name="error" size={14} /> {plan.blocked}</p>
          {/if}
          <ul class="services" class:stale={planning}>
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

  .check.sub {
    padding-left: 26px;
  }

  .commit-target {
    display: grid;
    gap: 6px;
  }

  .commit-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  textarea {
    min-height: 76px;
    padding: 8px 10px;
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-control);
    background: var(--field);
    color: var(--text);
    font: inherit;
    font-size: var(--text-md);
    line-height: 1.45;
    resize: vertical;
  }

  .files {
    overflow-wrap: anywhere;
  }

  .mono {
    font-family: var(--font-mono);
    font-size: var(--text-xs);
  }

  .warn {
    color: color-mix(in oklch, var(--state-warn) var(--state-text-mix), var(--text));
  }

  .stale {
    opacity: 0.55;
    transition: opacity 120ms ease;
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
