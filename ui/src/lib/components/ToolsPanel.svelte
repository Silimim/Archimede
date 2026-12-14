<script lang="ts">
  import type { ToolId } from '../bindings';
  import Button from '../glass/Button.svelte';
  import StateBadge from '../glass/StateBadge.svelte';
  import { t, type MessageKey } from '../i18n';
  import { ai } from '../stores/ai.svelte';
  import { TOOL_IDS, tools } from '../stores/tools.svelte';
  import { workspace } from '../stores/workspace.svelte';

  const NAMES: Record<ToolId, string> = {
    git: 'Git',
    docker: 'Docker',
    agy: 'Antigravity CLI (agy)',
    gh: 'GitHub CLI (gh)',
  };
  const os = $derived(workspace.appInfo?.os === 'linux' ? 'linux' : 'windows');

  /** agy: lo stato verificato dal core (installato e con accesso) vale più del `PATH`. */
  function healthOf(id: ToolId) {
    if (id === 'agy' && ai.status !== 'unknown') {
      return ai.status === 'ok' ? 'ok' : ai.status === 'missing' ? 'missing' : 'login';
    }
    return tools.health(id);
  }

  function recheck(): void {
    void tools.refresh();
    void ai.refreshHealth(false, true);
  }
</script>

<ul class="tools">
  {#each TOOL_IDS as id (id)}
    {@const health = healthOf(id)}
    {@const status = tools.get(id)}
    <li>
      <div class="head">
        <span class="name">{NAMES[id]}</span>
        {#if health === 'ok' && id === 'agy' && ai.health?.version}
          <StateBadge state="idle" label={t('tool.okVersion', { version: ai.health.version })} />
        {:else if health === 'ok'}
          <StateBadge state="idle" label={t('tool.ok')} />
        {:else if health === 'login'}
          <StateBadge state="warning" label={t('tool.notAuthenticated')} />
        {:else if health === 'stopped'}
          <StateBadge state="warning" label={t('tool.stopped')} />
        {:else if health === 'missing'}
          <StateBadge state="error" label={t('tool.missing')} />
        {:else}
          <StateBadge state="unknown" label={t('tool.unknown')} />
        {/if}
      </div>
      <p class="purpose">{t(`tool.purpose.${id}` as MessageKey)}</p>
      {#if id === 'agy' && ai.health?.path}
        <p class="mono path">{ai.health.path}</p>
      {:else if status?.path}<p class="mono path">{status.path}</p>{/if}
      {#if health === 'missing'}
        <p class="howto">{t(`tool.install.${id}.${os}` as MessageKey)}</p>
      {:else if health === 'stopped'}
        <p class="howto">{t('tool.startDocker')}</p>
      {:else if health === 'login'}
        <p class="howto">{t('tool.agyLogin')}</p>
      {/if}
    </li>
  {/each}
</ul>
<div class="row">
  <Button size="sm" icon="refresh" loading={tools.checking || ai.checking} onclick={recheck}>
    {t('tool.recheck')}
  </Button>
  <span class="note">{t('tool.note')}</span>
</div>

<style>
  .tools {
    display: grid;
    gap: var(--space-2);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li {
    padding: var(--space-3);
    border: 1px solid var(--line);
    border-radius: var(--radius-card);
    background: var(--hover);
  }

  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
  }

  .name {
    font-weight: var(--weight-semibold);
  }

  p {
    margin: 4px 0 0;
    font-size: var(--text-sm);
  }

  .purpose {
    color: var(--text-muted);
  }

  .path {
    color: var(--text-faint);
    overflow-wrap: anywhere;
    font-size: var(--text-xs);
  }

  .howto {
    color: var(--text);
  }

  .row {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    margin-top: var(--space-3);
  }

  .note {
    font-size: var(--text-xs);
    color: var(--text-faint);
  }
</style>
