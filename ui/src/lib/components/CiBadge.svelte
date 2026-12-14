<script lang="ts">
  /** Stato della CI di GitHub: icona + testo (il colore non è mai l'unico segnale). */
  import type { CiState } from '../bindings';
  import { CI_META, ciActive, ciText } from '../github';
  import Icon from '../glass/Icon.svelte';

  let { state, compact = false }: { state: CiState; compact?: boolean } = $props();

  const meta = $derived(CI_META[state]);
</script>

<span class="badge" class:compact class:active={ciActive(state)} style:--c={meta.color}>
  <Icon name={meta.icon} size={compact ? 13 : 14} />
  <span class:sr-only={compact}>{ciText(state)}</span>
</span>

<style>
  .badge {
    display: inline-flex;
    flex: none;
    align-items: center;
    gap: 5px;
    height: 22px;
    padding: 0 8px 0 6px;
    border-radius: var(--radius-pill);
    background: color-mix(in oklch, var(--c) 16%, transparent);
    border: 1px solid color-mix(in oklch, var(--c) 38%, transparent);
    color: color-mix(in oklch, var(--c) var(--state-text-mix), var(--text));
    font-size: var(--text-xs);
    font-weight: var(--weight-semibold);
    line-height: 1;
    white-space: nowrap;
  }

  .compact {
    height: 20px;
    padding: 0 4px;
  }

  .active :global(.icon) {
    animation: spin 1.4s linear infinite;
  }

  :global(:root[data-idle='true']) .active :global(.icon) {
    animation: none;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
