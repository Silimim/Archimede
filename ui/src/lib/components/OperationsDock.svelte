<script lang="ts">
  import { Spring } from 'svelte/motion';
  import { settle } from '../glass/motion';
  import GlassPanel from '../glass/GlassPanel.svelte';
  import Icon from '../glass/Icon.svelte';
  import { t } from '../i18n';
  import { settings } from '../stores/settings.svelte';
  import { ui } from '../stores/ui.svelte';

  /** Altezza del pannello aperto; chiuso ne resta visibile solo la barra (transform). */
  const PANEL = 240;
  const BAR = 48;
  const offset = new Spring(PANEL - BAR, { stiffness: 0.14, damping: 0.86 });

  $effect(() => {
    void settle(offset.set(ui.dockExpanded ? 0 : PANEL - BAR, { instant: settings.reducedMotion }));
  });
</script>

<div class="wrap" style:transform="translateY({offset.current}px)">
  <GlassPanel live tag="footer" class="dock" aria-label={t('dock.label')}>
    <div class="bar">
      <Icon name="dock" size={16} />
      <span class="title">{t('dock.title')}</span>
      <span class="status" role="status">{t('dock.idle')}</span>
      <div class="spacer"></div>
      <button
        type="button"
        class="toggle"
        aria-expanded={ui.dockExpanded}
        aria-controls="dock-panel"
        onclick={() => (ui.dockExpanded = !ui.dockExpanded)}
      >
        <Icon name="log" size={15} />
        {t('dock.log')}
        <kbd>Ctrl</kbd><kbd>L</kbd>
        <Icon name={ui.dockExpanded ? 'chevronDown' : 'arrowUp'} size={14} />
      </button>
    </div>
    <div id="dock-panel" class="panel" inert={!ui.dockExpanded}>
      <div class="empty">
        <Icon name="dock" size={28} />
        <p class="lead">{t('dock.emptyTitle')}</p>
        <p>{t('dock.emptyBody')}</p>
      </div>
    </div>
  </GlassPanel>
</div>

<style>
  .wrap {
    position: absolute;
    left: 10px;
    right: 10px;
    bottom: 10px;
    height: 240px;
    z-index: var(--z-chrome);
    pointer-events: none;
  }

  .wrap :global(.dock) {
    height: 100%;
    border-radius: 16px;
    overflow: hidden;
    pointer-events: auto;
  }

  .bar {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    height: 48px;
    padding: 0 var(--space-3) 0 var(--space-4);
    color: var(--text-muted);
  }

  .title {
    font-weight: var(--weight-semibold);
    color: var(--text);
  }

  .status {
    font-size: var(--text-sm);
  }

  .spacer {
    flex: 1;
  }

  .toggle {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 30px;
    padding: 0 10px;
    border: 1px solid var(--line);
    border-radius: var(--radius-control);
    background: transparent;
    color: var(--text-muted);
    font-size: var(--text-sm);
    cursor: pointer;
  }

  .toggle:hover {
    background: var(--hover);
    color: var(--text);
  }

  .panel {
    height: calc(100% - 48px);
    border-top: 1px solid var(--line);
  }

  .empty {
    display: grid;
    place-items: center;
    align-content: center;
    gap: 4px;
    height: 100%;
    text-align: center;
    color: var(--text-faint);
    font-size: var(--text-sm);
  }

  .empty p {
    margin: 0;
    max-width: 520px;
  }

  .lead {
    color: var(--text-muted);
    font-weight: var(--weight-semibold);
  }
</style>
