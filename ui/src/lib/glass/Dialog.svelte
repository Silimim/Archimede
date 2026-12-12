<script lang="ts">
  import type { Snippet } from 'svelte';
  import { t } from '../i18n';
  import Button from './Button.svelte';
  import { surface } from './surface';

  let {
    open = $bindable(false),
    title,
    description,
    size = 'md',
    onclose,
    children,
    footer,
  }: {
    open?: boolean;
    title: string;
    description?: string;
    size?: 'sm' | 'md' | 'lg';
    onclose?: () => void;
    children?: Snippet;
    footer?: Snippet;
  } = $props();

  let dialog: HTMLDialogElement | undefined = $state();
  const id = `dialog-${Math.random().toString(36).slice(2, 8)}`;

  // <dialog> nativo: focus intrappolato, Esc, sfondo inerte e livello superiore gratis.
  $effect(() => {
    if (!dialog) {
      return;
    }
    if (open && !dialog.open) {
      dialog.showModal();
    } else if (!open && dialog.open) {
      dialog.close();
    }
  });

  function handleClose(): void {
    if (open) {
      open = false;
      onclose?.();
    }
  }

  function backdropClick(event: MouseEvent): void {
    if (event.target === dialog) {
      handleClose();
    }
  }
</script>

<dialog
  bind:this={dialog}
  class="dialog {size}"
  aria-labelledby="{id}-title"
  aria-describedby={description ? `${id}-desc` : undefined}
  onclose={handleClose}
  onclick={backdropClick}
>
  {#if open}
    <div class="glass dense panel" use:surface={{ live: true }}>
      <header>
        <div>
          <h2 id="{id}-title">{title}</h2>
          {#if description}<p id="{id}-desc" class="desc">{description}</p>{/if}
        </div>
        <Button variant="ghost" size="sm" icon="close" iconOnly onclick={handleClose}>
          {t('common.close')}
        </Button>
      </header>
      <div class="body">
        {@render children?.()}
      </div>
      {#if footer}
        <footer>{@render footer()}</footer>
      {/if}
    </div>
  {/if}
</dialog>

<style>
  .dialog {
    padding: 0;
    border: none;
    background: transparent;
    color: var(--text);
    max-width: calc(100vw - 48px);
    max-height: calc(100vh - 48px);
    overflow: visible;
  }

  .dialog.sm {
    width: 420px;
  }

  .dialog.md {
    width: 540px;
  }

  .dialog.lg {
    width: 760px;
  }

  .dialog::backdrop {
    background: rgb(6 4 20 / 0.45);
  }

  :global(:root[data-theme='light']) .dialog::backdrop {
    background: rgb(40 40 80 / 0.2);
  }

  .dialog[open] .panel {
    animation: rise var(--dur-med) var(--ease-spring);
  }

  @keyframes rise {
    from {
      opacity: 0;
      transform: translateY(8px) scale(0.98);
    }
  }

  .panel {
    display: flex;
    flex-direction: column;
    max-height: calc(100vh - 48px);
  }

  header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: var(--space-4);
    padding: var(--space-5) var(--space-5) var(--space-3);
  }

  h2 {
    margin: 0;
    font-size: var(--text-xl);
    font-weight: var(--weight-semibold);
    letter-spacing: var(--tracking-tight);
  }

  .desc {
    margin: var(--space-1) 0 0;
    color: var(--text-muted);
    font-size: var(--text-md);
  }

  .body {
    padding: var(--space-2) var(--space-5) var(--space-5);
    overflow: auto;
  }

  footer {
    display: flex;
    justify-content: flex-end;
    gap: var(--space-2);
    padding: var(--space-4) var(--space-5);
    border-top: 1px solid var(--line);
  }
</style>
