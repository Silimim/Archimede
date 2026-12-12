<script lang="ts">
  import { tick } from 'svelte';
  import { filterCommands, type Command } from '../actions/palette';
  import { entriesFor, runAction } from '../actions/run';
  import { nodeName, serviceKey } from '../canvas/scene';
  import Icon from '../glass/Icon.svelte';
  import { surface } from '../glass/surface';
  import { t } from '../i18n';
  import { nav } from '../stores/navigation.svelte';
  import { ui } from '../stores/ui.svelte';
  import { workspace } from '../stores/workspace.svelte';

  let { general }: { general: () => Command[] } = $props();

  let dialog: HTMLDialogElement | undefined = $state();
  let input: HTMLInputElement | undefined = $state();
  let query = $state('');
  let active = $state(0);
  let returnFocus: HTMLElement | null = null;

  const commands = $derived.by<Command[]>(() => {
    if (!ui.paletteOpen) return [];
    const tree = workspace.tree;
    const out: Command[] = [];
    const selected = nav.selectedId;
    if (tree && selected) {
      const name = nodeName(tree, selected) ?? '';
      for (const e of entriesFor(selected)) {
        out.push({
          id: `action:${e.id}`,
          title: e.label,
          subtitle: e.enabled ? name : e.reason,
          section: t('palette.sectionActions', { name }),
          icon: e.icon,
          enabled: e.enabled,
          ...(e.reason ? { reason: e.reason } : {}),
          ...(e.shortcut ? { shortcut: e.shortcut } : {}),
          run: () => void runAction(e.id, selected, returnFocus),
        });
      }
    }
    out.push(...general());
    if (tree) {
      const go = t('palette.sectionGo');
      for (const g of tree.groups) {
        out.push({
          id: `go:group:${g.id}`,
          title: g.name,
          subtitle: t('kind.group'),
          section: go,
          icon: 'layers',
          enabled: true,
          run: () => nav.reveal(tree, g.id),
        });
      }
      for (const p of tree.projects) {
        out.push({
          id: `go:project:${p.id}`,
          title: p.name,
          subtitle: t('kind.project'),
          section: go,
          icon: 'folder',
          keywords: p.anchorPath ?? '',
          enabled: true,
          run: () => nav.reveal(tree, p.id),
        });
        for (const s of p.services) {
          out.push({
            id: `go:service:${s.id}`,
            title: s.name,
            subtitle: `${p.name} · ${s.git?.branch ?? ''}`,
            section: go,
            icon: 'branch',
            keywords: s.path,
            enabled: true,
            run: () => nav.reveal(tree, serviceKey(s.id)),
          });
        }
      }
    }
    return out;
  });

  const results = $derived(filterCommands(commands, query));

  $effect(() => {
    if (!dialog) return;
    if (ui.paletteOpen && !dialog.open) {
      returnFocus = document.activeElement as HTMLElement | null;
      query = '';
      active = 0;
      dialog.showModal();
      void tick().then(() => input?.focus());
    } else if (!ui.paletteOpen && dialog.open) {
      dialog.close();
    }
  });

  $effect(() => {
    void query;
    active = 0;
  });

  function close(): void {
    ui.paletteOpen = false;
    returnFocus?.focus({ preventScroll: true });
  }

  function execute(cmd: Command | undefined): void {
    if (!cmd) return;
    if (!cmd.enabled) {
      ui.announce(cmd.reason ?? '');
      return;
    }
    ui.paletteOpen = false;
    cmd.run();
  }

  function keydown(event: KeyboardEvent): void {
    if (event.key === 'ArrowDown') {
      active = Math.min(results.length - 1, active + 1);
    } else if (event.key === 'ArrowUp') {
      active = Math.max(0, active - 1);
    } else if (event.key === 'Home' && event.ctrlKey) {
      active = 0;
    } else if (event.key === 'End' && event.ctrlKey) {
      active = results.length - 1;
    } else if (event.key === 'Enter') {
      execute(results[active]);
    } else {
      return;
    }
    event.preventDefault();
    document.getElementById(`cmd-${active}`)?.scrollIntoView({ block: 'nearest' });
  }
</script>

<dialog
  bind:this={dialog}
  class="palette-dialog"
  aria-label={t('palette.label')}
  onclose={() => ui.paletteOpen && close()}
  onclick={(e) => e.target === dialog && close()}
>
  {#if ui.paletteOpen}
    <div class="glass dense palette" use:surface={{ live: true }}>
      <div class="search">
        <Icon name="search" size={18} />
        <input
          bind:this={input}
          bind:value={query}
          type="text"
          role="combobox"
          aria-expanded="true"
          aria-controls="palette-list"
          aria-activedescendant={results[active] ? `cmd-${active}` : undefined}
          aria-autocomplete="list"
          placeholder={t('palette.placeholder')}
          spellcheck="false"
          autocomplete="off"
          onkeydown={keydown}
        />
        <kbd>Esc</kbd>
      </div>
      <ul id="palette-list" role="listbox" aria-label={t('palette.results')}>
        {#each results as cmd, i (cmd.id)}
          {#if i === 0 || results[i - 1]?.section !== cmd.section}
            <li class="section" role="presentation">{cmd.section}</li>
          {/if}
          <li
            id="cmd-{i}"
            role="option"
            aria-selected={i === active}
            aria-disabled={!cmd.enabled || undefined}
            class:active={i === active}
            class:disabled={!cmd.enabled}
            onclick={() => execute(cmd)}
            onkeydown={() => {}}
            onpointermove={() => (active = i)}
          >
            <Icon name={cmd.icon} size={16} />
            <span class="title">{cmd.title}</span>
            {#if cmd.subtitle}<span class="sub">{cmd.subtitle}</span>{/if}
            {#if cmd.shortcut}<kbd>{cmd.shortcut}</kbd>{/if}
          </li>
        {:else}
          <li class="empty" role="presentation">{t('palette.empty')}</li>
        {/each}
      </ul>
    </div>
  {/if}
</dialog>

<style>
  .palette-dialog {
    margin: 12vh auto auto;
    padding: 0;
    border: none;
    background: transparent;
    color: var(--text);
    width: min(640px, calc(100vw - 32px));
    overflow: visible;
  }

  .palette-dialog::backdrop {
    background: rgb(6 4 20 / 0.35);
  }

  .palette {
    border-radius: 18px;
    overflow: hidden;
    animation: rise var(--dur-med) var(--ease-spring);
  }

  @keyframes rise {
    from {
      opacity: 0;
      transform: translateY(-6px) scale(0.985);
    }
  }

  .search {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 16px;
    height: 54px;
    border-bottom: 1px solid var(--line);
    color: var(--text-faint);
  }

  input {
    flex: 1;
    height: 100%;
    border: none;
    background: none;
    outline: none;
    font-size: var(--text-lg);
    color: var(--text);
  }

  input:focus-visible {
    box-shadow: none;
  }

  ul {
    max-height: min(60vh, 460px);
    margin: 0;
    padding: 6px;
    overflow-y: auto;
    list-style: none;
    contain: content;
  }

  .section {
    padding: 10px 10px 4px;
    font-size: var(--text-xs);
    font-weight: var(--weight-semibold);
    letter-spacing: var(--tracking-caps);
    text-transform: uppercase;
    color: var(--text-faint);
  }

  [role='option'] {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 36px;
    padding: 0 10px;
    border-radius: 9px;
    cursor: pointer;
    font-size: var(--text-md);
  }

  [role='option'].active {
    background: var(--active);
    box-shadow: inset 0 0 0 1px var(--line-strong);
  }

  [role='option'].disabled {
    color: var(--text-faint);
  }

  .title {
    white-space: nowrap;
  }

  .sub {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--text-sm);
    color: var(--text-faint);
  }

  .empty {
    padding: 24px;
    text-align: center;
    color: var(--text-faint);
  }
</style>
