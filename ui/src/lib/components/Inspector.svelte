<script lang="ts" module>
  export const INSPECTOR_WIDTH = 344;
</script>

<script lang="ts">
  import { Spring } from 'svelte/motion';
  import { settle } from '../glass/motion';
  import { coreId, findNode, nodeKey, serviceKey } from '../canvas/scene';
  import Button from '../glass/Button.svelte';
  import GlassPanel from '../glass/GlassPanel.svelte';
  import Icon from '../glass/Icon.svelte';
  import StateBadge from '../glass/StateBadge.svelte';
  import { t, tn, type MessageKey } from '../i18n';
  import { nav } from '../stores/navigation.svelte';
  import { settings } from '../stores/settings.svelte';
  import { ui } from '../stores/ui.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import { formatScanTime, gitSummary, originLabel, reasonLabel } from '../workspace';
  import { entriesFor, runAction } from '../actions/run';
  import { CONFIDENCE_LABEL, FIX_STATE_LABEL } from '../ai';
  import { ai } from '../stores/ai.svelte';
  import { JOB_LABEL, jobHealth, jobsTouching } from '../jobs';
  import { jobs } from '../stores/jobs.svelte';
  import { ciBadge, issueText, relativeTime } from '../github';
  import { github } from '../stores/github.svelte';
  import { tools } from '../stores/tools.svelte';
  import CiBadge from './CiBadge.svelte';

  const ref = $derived(
    workspace.tree && nav.selectedId ? findNode(workspace.tree, nav.selectedId) : null,
  );
  const open = $derived(ui.inspectorOpen);
  const slide = new Spring(0, { stiffness: 0.14, damping: 0.86 });

  $effect(() => {
    void settle(slide.set(open ? 0 : INSPECTOR_WIDTH + 24, { instant: settings.reducedMotion }));
  });

  /** Voce "Analizza" del menu del nodo selezionato: stessa disponibilità e motivo. */
  const analyze = $derived(
    ref && ref.kind !== 'group'
      ? (entriesFor(nodeKey(ref)).find((e) => e.id === 'analyze') ?? null)
      : null,
  );

  function openActions(button: HTMLElement): void {
    if (!ref) return;
    const id = nodeKey(ref);
    const rect = button.getBoundingClientRect();
    ui.menu = { nodeId: id, x: rect.left, y: rect.top - 8, returnFocus: button };
  }

  async function archive(nodeId: string): Promise<void> {
    const r = await jobs.archiveErrors(nodeId);
    if (r.ok) {
      ui.notify(tn('toast.errorsArchived', r.data), 'success');
    } else {
      ui.notify(
        t('toast.actionFailed', { action: t('inspector.archive') }),
        'error',
        r.error.message,
      );
    }
  }

  async function openLink(url: string): Promise<void> {
    const r = await github.openLink(url);
    if (!r.ok) ui.notify(t('github.openFailed'), 'error', r.error.message);
  }

  async function refreshGithub(serviceId: string): Promise<void> {
    const r = await github.refresh(serviceId);
    if (!r.ok) ui.notify(t('github.refreshFailed'), 'error', r.error.message);
  }

  /** Fetch del servizio: aggiorna ahead/behind rispetto al remote (§10, su richiesta). */
  async function fetchService(serviceId: string): Promise<void> {
    const r = await jobs.start(
      { kind: 'fetch', nodeId: serviceId, policy: 'continue_on_error' },
      { focus: false },
    );
    if (r.ok) ui.notify(t('github.fetchStarted'));
    else ui.notify(t('jobToast.startFailed'), 'error', `${r.error.code}: ${r.error.message}`);
  }

  function short(hash: string | null): string {
    return hash ? hash.slice(0, 7) : '—';
  }
</script>

<div class="wrap" style:transform="translateX({slide.current}px)" inert={!open} aria-hidden={!open}>
  <GlassPanel live={open} tag="aside" class="inspector" aria-label={t('inspector.label')}>
    <header>
      {#if ref}
        <div class="title">
          <span class="kind">{t(`kind.${ref.kind}` as MessageKey)}</span>
          <h2>
            {ref.kind === 'group'
              ? ref.group.name
              : ref.kind === 'project'
                ? ref.project.name
                : ref.service.name}
          </h2>
        </div>
      {:else}
        <div class="title">
          <span class="kind">{t('inspector.workspace')}</span>
          <h2>{t('inspector.overview')}</h2>
        </div>
      {/if}
      <Button
        variant="ghost"
        size="sm"
        icon="close"
        iconOnly
        onclick={() => (ui.inspectorOpen = false)}
      >
        {t('inspector.close')}
      </Button>
    </header>

    <div class="content">
      {#if !ref}
        {@const tree = workspace.tree}
        <dl class="facts">
          <dt>{t('inspector.projects')}</dt>
          <dd>{workspace.projectCount}</dd>
          <dt>{t('inspector.services')}</dt>
          <dd>{workspace.serviceCount}</dd>
          <dt>{t('inspector.lastScan')}</dt>
          <dd>
            {formatScanTime(tree?.scannedAtMs ?? null)}
            {#if tree?.scanDurationMs != null}<span class="muted">
                · {Math.round(tree.scanDurationMs)} ms
              </span>{/if}
          </dd>
          {#if (tree?.orphanOverrides ?? 0) > 0}
            <dt>{t('inspector.orphans')}</dt>
            <dd><StateBadge state="warning" label={String(tree?.orphanOverrides)} /></dd>
          {/if}
        </dl>
        <p class="hint">{t('inspector.hint')}</p>
      {:else}
        {@const health =
          ref.kind === 'group'
            ? ref.group.health
            : ref.kind === 'project'
              ? ref.project.health
              : ref.service.health}
        <section aria-label={t('inspector.state')}>
          <div class="state-row">
            <StateBadge state={health.state} />
            {#if ref.kind !== 'service'}
              <span class="muted">
                {tn(
                  'count.services',
                  Object.values(health.counts).reduce((a, b) => a + b, 0),
                )}
              </span>
            {/if}
          </div>
          {#if health.reasons.length > 0}
            <ul class="reasons">
              {#each health.reasons as reason, i (i)}
                <li><Icon name="info" size={14} />{reasonLabel(reason)}</li>
              {/each}
            </ul>
          {/if}
          {#if health.openErrors > 0}
            <div class="error-actions">
              <Button size="sm" variant="ghost" icon="check" onclick={() => archive(coreId(ref))}>
                {tn('inspector.archiveErrors', health.openErrors)}
              </Button>
            </div>
          {/if}
        </section>

        {#if ref.kind === 'group'}
          {@const ids = new Set(ref.group.projectIds)}
          <section>
            <h3>{t('inspector.projects')}</h3>
            <ul class="list">
              {#each workspace.tree?.projects.filter((p) => ids.has(p.id)) ?? [] as p (p.id)}
                <li>
                  <button
                    type="button"
                    onclick={() => workspace.tree && nav.reveal(workspace.tree, p.id)}
                  >
                    <StateBadge state={p.health.state} compact />
                    <span class="grow">{p.name}</span>
                    <span class="muted">{p.services.length}</span>
                  </button>
                </li>
              {/each}
            </ul>
          </section>
        {:else if ref.kind === 'project'}
          {@const p = ref.project}
          <dl class="facts">
            <dt>{t('inspector.origin')}</dt>
            <dd>{originLabel(p.origin)}</dd>
            {#if p.anchorPath}
              <dt>{t('inspector.folder')}</dt>
              <dd class="mono path">{p.anchorPath}</dd>
            {/if}
            {#if p.registry}
              <dt>{t('inspector.registry')}</dt>
              <dd class="mono">{p.registry}</dd>
            {/if}
          </dl>
          <section>
            <h3>{t('inspector.services')}</h3>
            <ul class="list">
              {#each p.services as s (s.id)}
                <li>
                  <button
                    type="button"
                    onclick={() => workspace.tree && nav.reveal(workspace.tree, serviceKey(s.id))}
                  >
                    <StateBadge state={s.health.state} compact />
                    <span class="grow">{s.name}</span>
                    {#if ciBadge(github.status(s.id))}
                      <CiBadge state={github.status(s.id)?.ci ?? 'none'} compact />
                    {/if}
                    <span class="muted mono small">{s.git?.branch ?? ''}</span>
                  </button>
                </li>
              {/each}
            </ul>
          </section>
        {:else}
          {@const s = ref.service}
          {@const git = s.git}
          <dl class="facts">
            <dt>{t('inspector.folder')}</dt>
            <dd class="mono path">{s.path}</dd>
            <dt>{t('inspector.project')}</dt>
            <dd>{ref.project.name}</dd>
          </dl>
          <section>
            <h3><Icon name="branch" size={14} /> Git</h3>
            {#if git}
              <dl class="facts">
                <dt>{t('inspector.branch')}</dt>
                <dd class="mono">{git.branch ?? (git.detached ? t('inspector.detached') : '—')}</dd>
                <dt>HEAD</dt>
                <dd class="mono">{short(git.head)}</dd>
                <dt>{t('inspector.upstream')}</dt>
                <dd class="mono">{git.upstream ?? t('inspector.noUpstream')}</dd>
                {#if git.upstream}
                  <dt>{t('inspector.aheadBehind')}</dt>
                  <dd class="mono">↑{git.ahead ?? 0} ↓{git.behind ?? 0}</dd>
                {/if}
                <dt>{t('inspector.workingTree')}</dt>
                <dd>
                  {#if git.dirty}
                    <StateBadge state="warning" label={t('inspector.dirty')} />
                  {:else}
                    <StateBadge state="idle" label={t('inspector.clean')} />
                  {/if}
                </dd>
                {#if git.remoteUrl}
                  <dt>{t('inspector.remote')}</dt>
                  <dd class="mono path">{git.remoteUrl}</dd>
                {/if}
              </dl>
            {:else}
              <p class="muted">{s.gitError ?? gitSummary(s)}</p>
            {/if}
          </section>
          {#if git?.github}
            {@const gh = github.status(s.id)}
            <section>
              <h3><Icon name="github" size={14} /> GitHub</h3>
              {#if !gh}
                <p class="muted small">
                  {github.authState === 'ok'
                    ? t('github.waiting')
                    : github.authState === 'unknown'
                      ? t('github.checkingAuth')
                      : t('github.notAuthenticated')}
                </p>
                {#if github.authState === 'missing' || github.authState === 'error'}
                  <div class="error-actions">
                    <Button size="sm" variant="ghost" onclick={() => (ui.settingsOpen = true)}>
                      {t('github.openSettings')}
                    </Button>
                  </div>
                {/if}
              {:else}
                <div class="state-row">
                  <CiBadge state={gh.ci} />
                  <span class="muted small mono">{gh.branch}</span>
                  {#if gh.checkedAt != null}
                    <span class="muted small">· {relativeTime(gh.checkedAt)}</span>
                  {/if}
                </div>
                {#if gh.headMatches === false}
                  <p class="muted small">{t('github.headMismatch')}</p>
                {/if}
                {#if gh.issue}
                  <p class="issue small" role="status">
                    <code>{gh.issue.code}</code>
                    {issueText(gh.issue)}
                  </p>
                {/if}
                {#if gh.runs.length > 0}
                  <h4>{t('github.workflows')}</h4>
                  <ul class="jobs">
                    {#each gh.runs as run (run.id)}
                      <li>
                        <button
                          type="button"
                          class="job-link"
                          title={t('github.openRun')}
                          onclick={() => openLink(run.url)}
                        >
                          <CiBadge state={run.state} compact />
                          <span>
                            {run.workflow} #{run.number}{run.attempt > 1
                              ? ` · ${t('github.attempt', { n: run.attempt })}`
                              : ''} · {relativeTime(Date.parse(run.updatedAt))}
                          </span>
                        </button>
                      </li>
                    {/each}
                  </ul>
                {/if}
                <h4>{t('github.pulls')}</h4>
                {#if gh.pulls.length === 0}
                  <p class="muted small">{t('github.noPulls')}</p>
                {:else}
                  <ul class="jobs">
                    {#each gh.pulls as pr (pr.number)}
                      <li>
                        <button
                          type="button"
                          class="job-link"
                          title={t('github.openPull')}
                          onclick={() => openLink(pr.url)}
                        >
                          <span class="pr-number mono">#{pr.number}</span>
                          {#if pr.state === 'draft'}
                            <span class="pr-draft">{t('github.draft')}</span>
                          {/if}
                          <span>{pr.title}</span>
                        </button>
                      </li>
                    {/each}
                  </ul>
                {/if}
              {/if}
              <div class="error-actions">
                <Button
                  size="sm"
                  variant="ghost"
                  icon="refresh"
                  disabled={github.authState !== 'ok'}
                  onclick={() => refreshGithub(s.id)}
                >
                  {t('github.refresh')}
                </Button>
                {#if git.upstream}
                  <Button
                    size="sm"
                    variant="ghost"
                    icon="pull"
                    disabled={tools.health('git') === 'missing'}
                    onclick={() => fetchService(s.id)}
                  >
                    {t('github.fetch')}
                  </Button>
                {/if}
              </div>
            </section>
          {/if}
          <section>
            <h3><Icon name="docker" size={14} /> {t('inspector.dockerTargets')}</h3>
            {#if s.dockerTargets.length === 0}
              <p class="muted">{t('inspector.noDocker')}</p>
            {:else}
              <ul class="targets">
                {#each s.dockerTargets as target (target.name + target.dockerfile)}
                  <li>
                    <span class="strong">{target.name}</span>
                    <span class="mono small muted">{target.dockerfile} · {target.context}</span>
                    {#if target.image}<span class="mono small">{target.image}</span>{/if}
                  </li>
                {/each}
              </ul>
            {/if}
          </section>
          {@const serviceJobs = jobsTouching(jobs.jobs, new Set([s.id])).slice(0, 4)}
          {@const openErrors = s.health.reasons.filter((r) => r.kind === 'operationFailed')}
          <section>
            <h3><Icon name="log" size={14} /> {t('inspector.jobs')}</h3>
            {#if serviceJobs.length === 0}
              <p class="muted">{t('inspector.noJobs')}</p>
            {:else}
              <ul class="jobs">
                {#each serviceJobs as job (job.id)}
                  <li>
                    <button type="button" class="job-link" onclick={() => jobs.showLog(job.id)}>
                      <StateBadge
                        state={jobHealth(job.status)}
                        compact
                        label={t(JOB_LABEL[job.status])}
                      />
                      <span>{job.title}</span>
                    </button>
                  </li>
                {/each}
              </ul>
            {/if}
          </section>
          <section>
            <h3><Icon name="error" size={14} /> {t('inspector.lastError')}</h3>
            {#if openErrors.length === 0}
              <p class="muted">{t('inspector.noError')}</p>
            {:else}
              {#each openErrors as e (e.kind === 'operationFailed' ? e.stepId + e.jobId : '')}
                {#if e.kind === 'operationFailed'}
                  <p class="open-error">
                    <code>{e.code}</code>
                    {e.message}
                  </p>
                  <div class="error-actions">
                    <Button
                      size="sm"
                      icon="log"
                      onclick={() => (jobs.report = { jobId: e.jobId, stepId: e.stepId })}
                    >
                      {t('dock.report')}
                    </Button>
                    <Button
                      size="sm"
                      variant="ghost"
                      onclick={() => jobs.showLog(e.jobId, e.stepId)}
                    >
                      {t('dock.log')}
                    </Button>
                  </div>
                {/if}
              {/each}
            {/if}
            <Button
              size="sm"
              icon="sparkle"
              disabled={!analyze?.enabled}
              aria-describedby={analyze?.reason ? 'inspector-ai-reason' : undefined}
              onclick={() => runAction('analyze', serviceKey(s.id))}
            >
              {t('inspector.analyze')}
            </Button>
            {#if analyze?.reason}
              <p id="inspector-ai-reason" class="muted small reason">{analyze.reason}</p>
            {/if}
          </section>
          {@const session = ai.latestFor(new Set([s.id]))}
          {#if session}
            <section>
              <h3><Icon name="sparkle" size={14} /> {t('inspector.lastAi')}</h3>
              <button type="button" class="job-link" onclick={() => (ui.aiSessionId = session.id)}>
                <StateBadge
                  state={session.status === 'running'
                    ? 'analyzing'
                    : session.status === 'succeeded'
                      ? 'idle'
                      : 'error'}
                  compact
                  label={t(`ai.status.${session.status}` as MessageKey)}
                />
                <span>
                  {session.title}
                  {#if session.fix}· {t(
                      FIX_STATE_LABEL[session.fix.state],
                    )}{:else if session.diagnosis}·
                    {t('ai.confidence', {
                      level: t(CONFIDENCE_LABEL[session.diagnosis.confidence]),
                    })}{/if}
                </span>
              </button>
              {#if session.diagnosis}
                <p class="muted small ai-cause">{session.diagnosis.rootCause}</p>
              {/if}
            </section>
          {/if}
        {/if}
      {/if}
    </div>

    {#if ref}
      <footer>
        <Button
          size="sm"
          icon="command"
          onclick={(e) => openActions(e.currentTarget)}
          aria-haspopup="menu"
        >
          {t('inspector.actions')}
        </Button>
        {#if ref.kind === 'service' && ref.service.git?.github}
          <Button
            size="sm"
            variant="ghost"
            icon="github"
            onclick={() => runAction('openGithub', serviceKey(ref.service.id))}
          >
            GitHub
          </Button>
        {/if}
      </footer>
    {/if}
  </GlassPanel>
</div>

<style>
  .wrap {
    position: absolute;
    top: 74px;
    right: 10px;
    bottom: 70px;
    width: 344px;
    z-index: var(--z-chrome);
    display: flex;
  }

  .wrap[aria-hidden='true'] {
    pointer-events: none;
  }

  .wrap :global(.inspector) {
    display: flex;
    flex-direction: column;
    width: 100%;
    border-radius: 18px;
    overflow: hidden;
  }

  header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: var(--space-2);
    padding: var(--space-4) var(--space-4) var(--space-2);
  }

  .title {
    min-width: 0;
  }

  .kind {
    font-size: var(--text-xs);
    font-weight: var(--weight-semibold);
    letter-spacing: var(--tracking-caps);
    text-transform: uppercase;
    color: var(--text-faint);
  }

  h2 {
    margin: 2px 0 0;
    font-size: var(--text-xl);
    font-weight: var(--weight-semibold);
    letter-spacing: var(--tracking-tight);
    overflow-wrap: anywhere;
  }

  .content {
    flex: 1;
    overflow-y: auto;
    padding: 0 var(--space-4) var(--space-4);
    contain: layout paint;
  }

  section {
    padding: var(--space-3) 0;
    border-top: 1px solid var(--line);
  }

  section:first-child {
    border-top: none;
  }

  h3 {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: 0 0 var(--space-2);
    font-size: var(--text-sm);
    font-weight: var(--weight-semibold);
    color: var(--text-muted);
  }

  .state-row {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }

  .reasons {
    margin: var(--space-2) 0 0;
    padding: 0;
    list-style: none;
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  .reasons li {
    display: flex;
    gap: 6px;
    align-items: flex-start;
    padding: 2px 0;
  }

  .facts {
    display: grid;
    grid-template-columns: auto 1fr;
    gap: 6px var(--space-3);
    margin: 0 0 var(--space-2);
    font-size: var(--text-sm);
  }

  dt {
    color: var(--text-faint);
  }

  dd {
    margin: 0;
    min-width: 0;
  }

  .path {
    overflow-wrap: anywhere;
  }

  .list {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .list button {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    width: 100%;
    height: 32px;
    padding: 0 6px;
    border: none;
    border-radius: 8px;
    background: none;
    font-size: var(--text-sm);
    text-align: left;
    cursor: pointer;
  }

  .list button:hover {
    background: var(--hover);
  }

  .grow {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .targets {
    margin: 0;
    padding: 0;
    list-style: none;
    display: grid;
    gap: var(--space-2);
  }

  .targets li {
    display: grid;
    gap: 2px;
    font-size: var(--text-sm);
  }

  .strong {
    font-weight: var(--weight-semibold);
  }

  .jobs {
    display: grid;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .job-link {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    padding: 4px 6px;
    border: none;
    border-radius: 8px;
    background: transparent;
    color: var(--text);
    font-size: var(--text-sm);
    text-align: left;
    cursor: pointer;
  }

  .job-link:hover {
    background: var(--hover);
  }

  .job-link span:last-child {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  h4 {
    margin: 8px 0 2px;
    font-size: var(--text-xs);
    font-weight: var(--weight-semibold);
    color: var(--text-muted);
  }

  .issue {
    margin: 4px 0;
  }

  .issue code {
    color: var(--state-warn);
  }

  .pr-number {
    flex: none;
    color: var(--text-muted);
  }

  .pr-draft {
    flex: none;
    padding: 0 6px;
    border-radius: var(--radius-pill);
    border: 1px solid var(--line-strong);
    font-size: var(--text-xs);
    color: var(--text-muted);
  }

  .open-error {
    margin: 0 0 4px;
    font-size: var(--text-sm);
  }

  .open-error code {
    color: var(--state-err);
  }

  .error-actions {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    margin: 4px 0 8px;
  }

  .muted {
    color: var(--text-muted);
  }

  .small {
    font-size: var(--text-xs);
  }

  .hint {
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  footer {
    display: flex;
    gap: var(--space-2);
    padding: var(--space-3) var(--space-4);
    border-top: 1px solid var(--line);
  }

  .reason {
    margin: var(--space-2) 0 0;
  }

  .ai-cause {
    display: -webkit-box;
    margin: var(--space-2) 0 0;
    overflow: hidden;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    -webkit-box-orient: vertical;
  }
</style>
