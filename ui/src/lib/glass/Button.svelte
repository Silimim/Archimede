<script lang="ts">
  import type { Snippet } from 'svelte';
  import type { HTMLButtonAttributes } from 'svelte/elements';
  import Icon from './Icon.svelte';
  import type { IconName } from './icons';

  let {
    variant = 'secondary',
    size = 'md',
    icon,
    iconOnly = false,
    loading = false,
    pressed,
    class: className = '',
    children,
    ...rest
  }: {
    variant?: 'primary' | 'secondary' | 'ghost' | 'danger';
    size?: 'sm' | 'md';
    icon?: IconName;
    /** Solo icona: il testo diventa l'etichetta accessibile (`aria-label`). */
    iconOnly?: boolean;
    loading?: boolean;
    pressed?: boolean;
    class?: string;
    children?: Snippet;
  } & HTMLButtonAttributes = $props();
</script>

<button
  type="button"
  class="btn {variant} {size} {className}"
  class:icon-only={iconOnly}
  aria-busy={loading || undefined}
  aria-pressed={pressed}
  {...rest}
>
  {#if loading}
    <span class="spinner" aria-hidden="true"></span>
  {:else if icon}
    <Icon name={icon} size={size === 'sm' ? 15 : 17} />
  {/if}
  {#if children}
    <span class:sr-only={iconOnly}>{@render children()}</span>
  {/if}
</button>

<style>
  .btn {
    --btn-bg: var(--hover);
    --btn-fg: var(--text);
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: var(--space-2);
    height: 34px;
    padding: 0 var(--space-4);
    border: 1px solid var(--line);
    border-radius: var(--radius-control);
    background: var(--btn-bg);
    color: var(--btn-fg);
    font-size: var(--text-md);
    font-weight: var(--weight-medium);
    letter-spacing: var(--tracking-tight);
    white-space: nowrap;
    cursor: pointer;
    transition:
      transform var(--dur-fast) var(--ease-out),
      opacity var(--dur-fast);
  }

  .btn.sm {
    height: 28px;
    padding: 0 var(--space-3);
    font-size: var(--text-sm);
    border-radius: 8px;
  }

  .btn.icon-only {
    width: 34px;
    padding: 0;
  }

  .btn.sm.icon-only {
    width: 28px;
  }

  .btn:hover:not(:disabled) {
    --btn-bg: var(--active);
  }

  .btn:active:not(:disabled) {
    transform: scale(0.97);
  }

  .btn:disabled,
  .btn[aria-disabled='true'] {
    opacity: 0.45;
    cursor: not-allowed;
  }

  .primary {
    --btn-bg: var(--accent);
    --btn-fg: var(--text-on-accent);
    border-color: transparent;
    box-shadow: inset 0 1px 0 rgb(255 255 255 / 0.25);
  }

  .primary:hover:not(:disabled) {
    --btn-bg: var(--accent-strong);
  }

  .ghost {
    --btn-bg: transparent;
    border-color: transparent;
  }

  .danger {
    --btn-fg: var(--state-err);
    border-color: color-mix(in oklch, var(--state-err) 40%, transparent);
  }

  .spinner {
    width: 14px;
    height: 14px;
    border: 2px solid currentColor;
    border-right-color: transparent;
    border-radius: 50%;
    animation: spin 0.8s linear infinite;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
