<script lang="ts">
  import Icon from '../glass/Icon.svelte';
  import { t } from '../i18n';
  import { ui } from '../stores/ui.svelte';
</script>

<div class="toasts" role="status" aria-live="polite">
  {#each ui.toasts as toast (toast.id)}
    <div class="toast {toast.kind}" role={toast.kind === 'error' ? 'alert' : undefined}>
      <Icon
        name={toast.kind === 'error' ? 'error' : toast.kind === 'success' ? 'ok' : 'info'}
        size={17}
      />
      <div class="text">
        <p class="msg">{toast.message}</p>
        {#if toast.detail}<p class="detail">{toast.detail}</p>{/if}
      </div>
      <button
        type="button"
        class="close"
        onclick={() => ui.dismiss(toast.id)}
        aria-label={t('common.close')}
      >
        <Icon name="close" size={14} />
      </button>
    </div>
  {/each}
</div>
<div class="sr-only" aria-live="polite">{ui.announcement}</div>

<style>
  .toasts {
    position: absolute;
    right: 18px;
    bottom: 70px;
    z-index: var(--z-overlay);
    display: grid;
    gap: 8px;
    width: min(380px, calc(100vw - 36px));
    pointer-events: none;
  }

  .toast {
    --c: var(--accent);
    display: flex;
    align-items: flex-start;
    gap: 10px;
    padding: 10px 10px 10px 12px;
    border: 1px solid var(--line-strong);
    border-left: 3px solid var(--c);
    border-radius: 12px;
    background: var(--bg-elevated);
    box-shadow: 0 16px 40px -18px rgb(0 0 0 / 0.6);
    pointer-events: auto;
    animation: enter var(--dur-med) var(--ease-spring);
    color: var(--c);
  }

  .toast.error {
    --c: var(--state-err);
  }

  .toast.success {
    --c: var(--state-ok);
  }

  @keyframes enter {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
  }

  .text {
    flex: 1;
    min-width: 0;
    color: var(--text);
  }

  p {
    margin: 0;
  }

  .msg {
    font-size: var(--text-md);
    font-weight: var(--weight-medium);
  }

  .detail {
    margin-top: 2px;
    font-size: var(--text-sm);
    color: var(--text-muted);
    overflow-wrap: anywhere;
  }

  .close {
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    border: none;
    border-radius: 6px;
    background: none;
    color: var(--text-faint);
    cursor: pointer;
  }

  .close:hover {
    background: var(--hover);
  }
</style>
