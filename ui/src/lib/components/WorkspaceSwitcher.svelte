<script lang="ts">
  import Icon from '../glass/Icon.svelte';
  import Menu, { type MenuItem } from '../glass/Menu.svelte';
  import { t, tn } from '../i18n';
  import { ui } from '../stores/ui.svelte';
  import { workspace } from '../stores/workspace.svelte';

  let open = $state(false);
  let anchor: HTMLButtonElement | undefined = $state();
  let pos = $state({ x: 0, y: 0 });

  const roots = $derived(workspace.tree?.roots ?? []);
  const label = $derived.by(() => {
    if (workspace.mode === 'stress') return t('workspace.stress');
    if (roots.length === 0) return t('workspace.none');
    if (roots.length === 1) return roots[0]?.root.path ?? '';
    return tn('workspace.roots', roots.length);
  });

  const items = $derived<MenuItem[]>([
    ...roots.map((r) => ({
      id: `root:${r.root.id}`,
      label: `${r.root.path} · ${tn('count.repos', r.repoCount)}`,
      icon: 'folder' as const,
      enabled: true,
      section: 'roots',
    })),
    { id: 'add', label: t('workspace.add'), icon: 'plus', enabled: true, section: 'actions' },
    {
      id: 'rescan',
      label: workspace.busy === 'scan' ? t('workspace.scanning') : t('workspace.rescan'),
      icon: 'refresh',
      enabled: roots.length > 0 && workspace.busy === null,
      section: 'actions',
      ...(roots.length === 0 ? { reason: t('workspace.noRootsReason') } : {}),
    },
    {
      id: 'manage',
      label: t('workspace.manage'),
      icon: 'settings',
      enabled: true,
      section: 'manage',
    },
  ]);

  function toggle(): void {
    const rect = anchor?.getBoundingClientRect();
    pos = { x: rect?.left ?? 0, y: (rect?.bottom ?? 0) + 6 };
    open = !open;
  }

  function close(): void {
    open = false;
    anchor?.focus();
  }

  async function select(id: string): Promise<void> {
    open = false;
    anchor?.focus();
    if (id === 'add') {
      const r = await workspace.addRoot();
      if (!r.ok) ui.notify(t('workspace.addFailed'), 'error', r.error.message);
    } else if (id === 'rescan') {
      const r = await workspace.rescan();
      if (r.ok) ui.notify(t('workspace.rescanDone'), 'success');
      else ui.notify(t('workspace.rescanFailed'), 'error', r.error.message);
    } else {
      ui.settingsOpen = true;
    }
  }
</script>

<button
  bind:this={anchor}
  type="button"
  class="switcher"
  aria-haspopup="menu"
  aria-expanded={open}
  onclick={toggle}
>
  <Icon name="layers" size={16} />
  <span class="label">{label}</span>
  {#if workspace.busy === 'scan' || workspace.tree?.fromCache}
    <span class="scan" aria-label={t('workspace.scanning')}></span>
  {/if}
  <Icon name="chevronDown" size={14} />
</button>

{#if open}
  <Menu {items} x={pos.x} y={pos.y} label={t('workspace.menu')} onselect={select} onclose={close} />
{/if}

<style>
  .switcher {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    max-width: 260px;
    height: 32px;
    padding: 0 10px;
    border: 1px solid var(--line);
    border-radius: var(--radius-control);
    background: var(--hover);
    cursor: pointer;
    font-size: var(--text-md);
  }

  .switcher:hover {
    background: var(--active);
  }

  .label {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-family: var(--font-mono);
    font-size: var(--text-sm);
  }

  .scan {
    width: 10px;
    height: 10px;
    border: 2px solid var(--accent);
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
