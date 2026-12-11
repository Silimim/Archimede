<script lang="ts">
  import Button from '../glass/Button.svelte';
  import GlassPanel from '../glass/GlassPanel.svelte';
  import Icon from '../glass/Icon.svelte';
  import { t } from '../i18n';
  import { ui } from '../stores/ui.svelte';
  import { workspace } from '../stores/workspace.svelte';

  let { kind }: { kind: 'noRoots' | 'noProjects' | 'scanning' | 'error' } = $props();

  const root = $derived(workspace.tree?.roots[0]);

  async function deeper(): Promise<void> {
    for (const r of workspace.tree?.roots ?? []) {
      const options = { ...r.root.options, maxDepth: Math.min(r.root.options.maxDepth + 2, 12) };
      const res = await workspace.updateRoot(r.root.id, options);
      if (!res.ok) {
        ui.notify(t('empty.deeperFailed'), 'error', res.error.message);
        return;
      }
    }
  }

  async function add(): Promise<void> {
    const r = await workspace.addRoot();
    if (!r.ok) ui.notify(t('workspace.addFailed'), 'error', r.error.message);
  }
</script>

<div class="center">
  <GlassPanel class="empty" role="region" aria-labelledby="empty-title">
    {#if kind === 'scanning'}
      <span class="spinner" aria-hidden="true"></span>
      <h2 id="empty-title">{t('empty.scanningTitle')}</h2>
      <p>{t('empty.scanningBody')}</p>
    {:else if kind === 'error'}
      <Icon name="error" size={30} />
      <h2 id="empty-title">{t('empty.errorTitle')}</h2>
      <p><code>{workspace.loadError?.code}</code> {workspace.loadError?.message}</p>
      <Button icon="refresh" onclick={() => workspace.refresh()}>{t('common.retry')}</Button>
    {:else if kind === 'noRoots'}
      <Icon name="layers" size={30} />
      <h2 id="empty-title">{t('empty.noRootsTitle')}</h2>
      <p>{t('empty.noRootsBody')}</p>
      <div class="row">
        <Button variant="primary" icon="plus" onclick={add}>{t('workspace.add')}</Button>
        <Button onclick={() => (ui.onboardingOpen = true)}>{t('empty.showIntro')}</Button>
      </div>
    {:else}
      <Icon name="search" size={30} />
      <h2 id="empty-title">{t('empty.noProjectsTitle')}</h2>
      <p>{t('empty.noProjectsBody')}</p>
      <ul>
        <li>{t('empty.tipDepth', { depth: root?.root.options.maxDepth ?? 4 })}</li>
        <li>{t('empty.tipExclusions')}</li>
        <li>{t('empty.tipGit')}</li>
      </ul>
      <div class="row">
        <Button
          variant="primary"
          icon="layers"
          onclick={deeper}
          loading={workspace.busy === 'roots'}
        >
          {t('empty.deeper')}
        </Button>
        <Button icon="settings" onclick={() => (ui.settingsOpen = true)}>
          {t('empty.openSettings')}
        </Button>
        <Button
          icon="refresh"
          onclick={() => workspace.rescan()}
          loading={workspace.busy === 'scan'}
        >
          {t('workspace.rescan')}
        </Button>
      </div>
    {/if}
  </GlassPanel>
</div>

<style>
  .center {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    padding: 90px 24px;
  }

  .center :global(.empty) {
    display: grid;
    justify-items: center;
    gap: var(--space-3);
    max-width: 520px;
    padding: var(--space-6);
    text-align: center;
    color: var(--text-muted);
  }

  h2 {
    margin: 0;
    font-size: var(--text-xl);
    color: var(--text);
  }

  p {
    margin: 0;
  }

  ul {
    margin: 0;
    padding-left: 1.2em;
    text-align: left;
    font-size: var(--text-sm);
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: var(--space-2);
    margin-top: var(--space-2);
  }

  .spinner {
    width: 26px;
    height: 26px;
    border: 3px solid var(--accent);
    border-right-color: transparent;
    border-radius: 50%;
    animation: spin 0.9s linear infinite;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
