<script lang="ts">
  import type { ToolId } from '../bindings';
  import { tooltip } from '../glass/tooltip.svelte';
  import { t, type MessageKey } from '../i18n';
  import { ai } from '../stores/ai.svelte';
  import { TOOL_IDS, tools, type ToolHealth } from '../stores/tools.svelte';

  let { onopen }: { onopen: () => void } = $props();

  const NAMES: Record<ToolId, string> = { git: 'git', docker: 'Docker', agy: 'agy', gh: 'gh' };

  /**
   * Per agy vale lo stato verificato dal core (installato, versione, accesso), più
   * preciso del solo rilevamento nel `PATH`: senza accesso il chip è giallo.
   */
  function healthOf(id: ToolId): ToolHealth {
    if (id !== 'agy') return tools.health(id);
    switch (ai.status) {
      case 'ok':
        return 'ok';
      case 'missing':
        return 'missing';
      case 'unauthenticated':
        return 'stopped';
      default:
        return tools.health(id);
    }
  }

  function statusText(id: ToolId, health: ToolHealth): string {
    if (id === 'agy' && ai.status === 'ok') {
      return t('tool.agyReady', { version: ai.health?.version ?? '?' });
    }
    if (id === 'agy' && ai.status === 'unauthenticated') {
      return t('tool.agyNotAuthenticated');
    }
    const docker = tools.docker;
    if (id === 'docker' && docker?.daemon.reachable) {
      return t('tool.dockerRunning', {
        version: docker.daemon.version ?? '?',
        buildx: docker.buildx ?? t('tool.buildxMissing'),
      });
    }
    if (id === 'docker' && health === 'stopped' && docker?.daemon.error) {
      return `${t('tool.status.stopped', { tool: NAMES[id] })} — ${docker.daemon.error}`;
    }
    return t(`tool.status.${health}` as MessageKey, { tool: NAMES[id] });
  }
</script>

<ul class="tools" aria-label={t('tool.indicators')}>
  {#each TOOL_IDS as id (id)}
    {@const health = healthOf(id)}
    <li>
      <button
        type="button"
        class="chip {health}"
        use:tooltip={statusText(id, health)}
        aria-label={statusText(id, health)}
        onclick={onopen}
      >
        <span class="dot" aria-hidden="true"></span>
        <span aria-hidden="true">{NAMES[id]}</span>
        {#if health === 'missing' || health === 'stopped'}
          <span class="flag" aria-hidden="true">
            {health === 'missing' || id === 'agy' ? '!' : '‖'}
          </span>
        {/if}
      </button>
    </li>
  {/each}
</ul>

<style>
  .tools {
    display: flex;
    gap: 4px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .chip {
    --c: var(--state-ok);
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 26px;
    padding: 0 9px;
    border: 1px solid var(--line);
    border-radius: var(--radius-pill);
    background: transparent;
    color: var(--text-muted);
    font-size: var(--text-sm);
    font-weight: var(--weight-medium);
    cursor: pointer;
  }

  .chip:hover {
    background: var(--hover);
    color: var(--text);
  }

  .chip.missing {
    --c: var(--state-err);
    color: color-mix(in oklch, var(--state-err) 70%, var(--text));
    border-color: color-mix(in oklch, var(--state-err) 40%, transparent);
  }

  .chip.stopped {
    --c: var(--state-warn);
    border-color: color-mix(in oklch, var(--state-warn) 40%, transparent);
  }

  .chip.unknown {
    --c: var(--state-unknown);
  }

  .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--c);
    box-shadow: 0 0 0 3px color-mix(in oklch, var(--c) 22%, transparent);
  }

  .flag {
    font-weight: var(--weight-bold);
    color: var(--c);
  }
</style>
