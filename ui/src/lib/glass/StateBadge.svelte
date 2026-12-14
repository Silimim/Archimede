<script lang="ts">
  import type { Health } from '../bindings';
  import { HEALTH_META, healthText } from './health';
  import Icon from './Icon.svelte';

  let {
    state,
    count,
    label,
    compact = false,
  }: {
    state: Health;
    /** Numero da mostrare accanto all'icona (es. errori). */
    count?: number;
    /** Testo alternativo (default: nome dello stato). */
    label?: string;
    /** Solo icona (+ numero): il testo resta per gli screen reader. */
    compact?: boolean;
  } = $props();

  const meta = $derived(HEALTH_META[state]);
  const text = $derived(label ?? healthText(state));
</script>

<span class="badge {state}" class:compact style:--c={meta.color}>
  <Icon name={meta.icon} size={compact ? 13 : 14} />
  {#if count !== undefined}<span class="count">{count}</span>{/if}
  <span class:sr-only={compact}>{text}</span>
</span>

<style>
  .badge {
    display: inline-flex;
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
    padding: 0 6px 0 4px;
    gap: 3px;
  }

  .count {
    font-variant-numeric: tabular-nums;
  }

  .running :global(.icon) {
    animation: spin 1.4s linear infinite;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
