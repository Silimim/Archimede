<script lang="ts">
  import GlassPanel from '../glass/GlassPanel.svelte';
  import Icon from '../glass/Icon.svelte';
  import Button from '../glass/Button.svelte';
  import { t } from '../i18n';
  import { ui } from '../stores/ui.svelte';
  import Breadcrumb from './Breadcrumb.svelte';
  import ToolIndicators from './ToolIndicators.svelte';
  import WorkspaceSwitcher from './WorkspaceSwitcher.svelte';

  let { ontools }: { ontools: () => void } = $props();
</script>

<GlassPanel live tag="header" class="topbar">
  <div class="brand">
    <svg width="22" height="22" viewBox="0 0 24 24" aria-hidden="true">
      <circle cx="12" cy="12" r="5" fill="none" stroke="currentColor" stroke-width="1.6" />
      <circle
        cx="12"
        cy="12"
        r="10"
        fill="none"
        stroke="currentColor"
        stroke-width="1"
        opacity=".4"
      />
      <circle cx="20.5" cy="7" r="1.8" fill="var(--accent)" />
      <circle cx="4" cy="16.5" r="1.4" fill="currentColor" opacity=".7" />
    </svg>
    <span>Archimede</span>
  </div>
  <WorkspaceSwitcher />
  <Breadcrumb />
  <div class="spacer"></div>
  <button type="button" class="search" onclick={() => (ui.paletteOpen = true)}>
    <Icon name="search" size={15} />
    <span>{t('palette.open')}</span>
    <span class="keys" aria-hidden="true"><kbd>Ctrl</kbd><kbd>K</kbd></span>
  </button>
  <ToolIndicators onopen={ontools} />
  <Button variant="ghost" icon="settings" iconOnly onclick={() => (ui.settingsOpen = true)}>
    {t('settings.title')}
  </Button>
</GlassPanel>

<style>
  :global(.topbar) {
    position: absolute;
    top: 10px;
    left: 10px;
    right: 10px;
    z-index: var(--z-chrome);
    display: flex;
    align-items: center;
    gap: var(--space-3);
    height: 52px;
    padding: 0 var(--space-3) 0 var(--space-4);
    border-radius: 16px;
  }

  .brand {
    display: flex;
    align-items: center;
    gap: 8px;
    font-weight: var(--weight-bold);
    letter-spacing: var(--tracking-tight);
    color: var(--text);
  }

  .spacer {
    flex: 1;
  }

  .search {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    height: 32px;
    min-width: 0;
    padding: 0 8px 0 10px;
    border: 1px solid var(--line);
    border-radius: var(--radius-control);
    background: var(--field);
    color: var(--text-faint);
    font-size: var(--text-sm);
    cursor: pointer;
  }

  .search:hover {
    color: var(--text-muted);
    border-color: var(--line-strong);
  }

  .keys {
    display: inline-flex;
    gap: 3px;
    margin-left: 12px;
  }

  @media (max-width: 1180px) {
    .search span:not(.keys) {
      display: none;
    }
  }
</style>
