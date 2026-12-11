<script lang="ts">
  import { onMount } from 'svelte';
  import { commands, events, type CommandError } from './lib/bindings';
  import { loadAppInfo, osLabel, type AppInfoState } from './lib/app-info';
  import {
    applyHealthChange,
    call,
    formatScanTime,
    gitSummary,
    healthLabel,
    healthSegments,
    originLabel,
    reasonLabel,
    sections,
    type Tree,
  } from './lib/workspace';

  // Interfaccia minimale di verifica della Fase 1 (radici + albero a lista):
  // il canvas "Costellazione" arriva con la Fase 2.
  let tree = $state<Tree | null>(null);
  let loadError = $state<CommandError | null>(null);
  let actionError = $state<CommandError | null>(null);
  let busy = $state<'scan' | 'roots' | null>(null);
  let appInfo = $state<AppInfoState>({ status: 'loading' });
  const visibleSections = $derived(tree ? sections(tree) : []);

  async function refresh(): Promise<void> {
    const result = await call(() => commands.getTree());
    if (result.ok) {
      tree = result.data;
      loadError = null;
    } else {
      loadError = result.error;
    }
  }

  async function runTreeAction(
    kind: 'scan' | 'roots',
    action: () => ReturnType<typeof commands.getTree>,
  ): Promise<void> {
    busy = kind;
    actionError = null;
    const result = await call(action);
    busy = null;
    if (result.ok) {
      tree = result.data;
    } else {
      actionError = result.error;
    }
  }

  async function addRoot(): Promise<void> {
    actionError = null;
    const picked = await call(() => commands.pickRootFolder());
    if (!picked.ok) {
      actionError = picked.error;
      return;
    }
    const path = picked.data;
    if (path !== null) {
      await runTreeAction('roots', () => commands.addRoot(path, null));
    }
  }

  async function openOnGithub(serviceId: string): Promise<void> {
    const result = await call(() => commands.openOnGithub(serviceId, true));
    if (!result.ok) {
      actionError = result.error;
    }
  }

  onMount(() => {
    const unlisten: (() => void)[] = [];
    let disposed = false;
    const keep = (off: () => void): void => {
      if (disposed) {
        off();
      } else {
        unlisten.push(off);
      }
    };
    void events.treeChanged.listen(() => void refresh()).then(keep, () => undefined);
    void events.nodeHealthChanged
      .listen((event) => {
        if (tree) {
          tree = applyHealthChange(tree, event.payload);
        }
      })
      .then(keep, () => undefined);
    void refresh();
    void loadAppInfo().then((info) => (appInfo = info));
    return () => {
      disposed = true;
      unlisten.forEach((off) => off());
    };
  });
</script>

<main>
  <header class="panel top">
    <div>
      <h1>Archimede</h1>
      <p class="muted">La costellazione dei tuoi servizi.</p>
    </div>
    <div class="actions">
      <button type="button" onclick={addRoot} disabled={busy !== null}>Aggiungi cartella…</button>
      <button
        type="button"
        onclick={() => runTreeAction('scan', () => commands.rescan())}
        disabled={busy !== null || !tree || tree.roots.length === 0}
      >
        {busy === 'scan' ? 'Scansione…' : 'Riscansiona'}
      </button>
    </div>
  </header>

  {#if actionError}
    <div class="error" role="alert">
      <code>{actionError.code}</code> — {actionError.message}
    </div>
  {/if}

  <section class="panel" aria-labelledby="roots-title">
    <h2 id="roots-title">Radici del workspace</h2>
    {#if loadError}
      <p class="error" role="alert"><code>{loadError.code}</code> — {loadError.message}</p>
    {:else if !tree}
      <p class="muted">Lettura dell'albero…</p>
    {:else if tree.roots.length === 0}
      <p class="muted">
        Nessuna radice: aggiungi una cartella che contiene i tuoi progetti (es. <code>
          C:\Projects
        </code>).
      </p>
    {:else}
      <ul class="roots">
        {#each tree.roots as node (node.root.id)}
          <li>
            <code>{node.root.path}</code>
            <span class="muted">
              {node.repoCount} repository · profondità {node.root.options.maxDepth}
            </span>
            <button
              type="button"
              class="quiet"
              onclick={() => runTreeAction('roots', () => commands.removeRoot(node.root.id))}
              disabled={busy !== null}
            >
              Rimuovi
            </button>
            {#each node.warnings as warning (warning)}
              <p class="warn">{warning}</p>
            {/each}
          </li>
        {/each}
      </ul>
      <p class="muted status" aria-live="polite">
        {#if busy === 'scan' || busy === 'roots'}
          Scansione in corso…
        {:else}
          Ultima scansione: {formatScanTime(tree.scannedAtMs)}
          {#if tree.scanDurationMs !== null}
            ({Math.round(tree.scanDurationMs)} ms){/if}{#if tree.fromCache}
            · dalla cache, aggiornamento in corso{/if}
        {/if}
        {#if tree.orphanOverrides > 0}
          · <span class="warn">{tree.orphanOverrides} override orfani</span>
        {/if}
      </p>
    {/if}
  </section>

  {#if tree && tree.roots.length > 0}
    <section class="tree" aria-labelledby="tree-title">
      <h2 id="tree-title">Progetti</h2>
      {#if tree.projects.length === 0}
        <p class="muted">
          Nessun progetto trovato: controlla la profondità di scansione e le esclusioni.
        </p>
      {/if}
      {#each visibleSections as section (section.id)}
        <h3>{section.title}</h3>
        <ul class="projects">
          {#each section.projects as project (project.id)}
            <li class="project">
              <div class="row">
                <span class="dot" data-state={project.health.state} aria-hidden="true"></span>
                <strong>{project.name}</strong>
                <span class="muted">
                  {originLabel(project.origin)} · {project.services.length}
                  {project.services.length === 1 ? 'servizio' : 'servizi'}
                </span>
                <span class="badge" data-state={project.health.state}>
                  {healthLabel(project.health.state)}
                </span>
              </div>
              {#if project.services.length > 1}
                <div class="ring" aria-hidden="true">
                  {#each healthSegments(project.health.counts) as segment (segment.state)}
                    <span data-state={segment.state} style:flex-grow={segment.share}></span>
                  {/each}
                </div>
              {/if}
              {#each project.health.reasons as reason, i (i)}
                <p class="warn">{reasonLabel(reason)}</p>
              {/each}
              <ul class="services">
                {#each project.services as service (service.id)}
                  <li>
                    <div class="row">
                      <span class="dot" data-state={service.health.state} aria-hidden="true"></span>
                      <span class="name" title={service.path}>{service.name}</span>
                      <span class="git">{gitSummary(service)}</span>
                      {#if service.dockerTargets.length > 0}
                        <span
                          class="muted"
                          title={service.dockerTargets.map((t) => t.dockerfile).join('\n')}
                        >
                          {service.dockerTargets.length}
                          {service.dockerTargets.length === 1 ? 'immagine' : 'immagini'}
                        </span>
                      {/if}
                      <span class="sr-only">{healthLabel(service.health.state)}</span>
                      {#if service.git?.github}
                        <button
                          type="button"
                          class="quiet"
                          onclick={() => openOnGithub(service.id)}
                          title={service.git.github.branchUrl ?? service.git.github.url}
                        >
                          Apri su GitHub
                        </button>
                      {/if}
                    </div>
                    {#each service.health.reasons as reason, i (i)}
                      <p class="warn">{reasonLabel(reason)}</p>
                    {/each}
                  </li>
                {/each}
              </ul>
            </li>
          {/each}
        </ul>
      {/each}
    </section>
  {/if}

  <footer class="muted">
    {#if appInfo.status === 'ready'}
      Archimede {appInfo.info.version} · {osLabel(appInfo.info.os)} · dati in
      <code>{appInfo.info.dataDir}</code>
    {:else if appInfo.status === 'error'}
      <span class="error">{appInfo.error.code} — {appInfo.error.message}</span>
    {/if}
  </footer>
</main>

<style>
  main {
    display: grid;
    gap: 1.25rem;
    width: min(64rem, 100%);
    margin: 0 auto;
    padding: 1.5rem;
  }

  /* Blur live solo sui due pannelli grandi (§12.3). */
  .panel {
    padding: 1.25rem 1.5rem;
    border: 1px solid var(--glass-edge);
    border-radius: var(--radius-panel);
    background: var(--glass-bg);
    backdrop-filter: blur(var(--glass-blur)) saturate(var(--glass-saturate));
  }

  .top {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 1rem;
  }

  h1 {
    margin: 0;
    font-size: 1.75rem;
    font-weight: 650;
    letter-spacing: -0.02em;
  }

  h1 + p {
    margin: 0;
  }

  h2,
  h3 {
    margin: 0 0 0.75rem;
    font-size: 0.8rem;
    font-weight: 600;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--text-muted);
  }

  h3 {
    margin-top: 1rem;
  }

  .actions {
    display: flex;
    gap: 0.5rem;
  }

  button {
    padding: 0.45rem 0.9rem;
    border: 1px solid var(--glass-edge);
    border-radius: 0.6rem;
    background: rgb(255 255 255 / 0.08);
    color: inherit;
    font: inherit;
    cursor: pointer;
  }

  button:hover:not(:disabled) {
    background: rgb(255 255 255 / 0.14);
  }

  button:focus-visible {
    outline: 2px solid var(--state-run);
    outline-offset: 2px;
  }

  button:disabled {
    opacity: 0.5;
    cursor: default;
  }

  button.quiet {
    padding: 0.15rem 0.55rem;
    font-size: 0.85em;
  }

  ul {
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .roots li {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.25rem 0.75rem;
    padding: 0.35rem 0;
  }

  .status {
    margin: 0.75rem 0 0;
  }

  .projects {
    display: grid;
    gap: 0.75rem;
  }

  .project {
    padding: 0.85rem 1rem;
    border: 1px solid var(--glass-edge);
    border-radius: 0.9rem;
    background: rgb(255 255 255 / 0.04);
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.25rem 0.65rem;
  }

  .services {
    margin-top: 0.5rem;
    padding-left: 1.25rem;
  }

  .services li {
    padding: 0.2rem 0;
  }

  .name {
    font-weight: 550;
  }

  .git {
    font-family: var(--font-mono);
    font-size: 0.85em;
  }

  .dot {
    width: 0.6rem;
    height: 0.6rem;
    border-radius: 50%;
    background: var(--text-muted);
  }

  .badge {
    padding: 0 0.5rem;
    border: 1px solid currentcolor;
    border-radius: 1rem;
    font-size: 0.8em;
  }

  .ring {
    display: flex;
    gap: 2px;
    height: 4px;
    margin: 0.5rem 0 0.25rem;
  }

  .ring span {
    flex-basis: 0;
    border-radius: 2px;
    background: var(--text-muted);
  }

  [data-state='idle'] {
    --state: var(--state-ok);
  }
  [data-state='running'] {
    --state: var(--state-run);
  }
  [data-state='warning'] {
    --state: var(--state-warn);
  }
  [data-state='error'] {
    --state: var(--state-err);
  }
  [data-state='analyzing'] {
    --state: var(--state-ai);
  }
  .dot[data-state],
  .ring span[data-state] {
    background: var(--state, var(--text-muted));
  }
  .badge[data-state] {
    color: var(--state, var(--text-muted));
  }

  .warn {
    margin: 0.15rem 0 0;
    color: var(--state-warn);
    font-size: 0.9em;
  }

  .error {
    color: var(--state-err);
  }

  .muted {
    color: var(--text-muted);
  }

  code {
    font-family: var(--font-mono);
    font-size: 0.9em;
  }

  footer {
    font-size: 0.85em;
  }

  .sr-only {
    position: absolute;
    width: 1px;
    height: 1px;
    overflow: hidden;
    clip-path: inset(50%);
    white-space: nowrap;
  }
</style>
