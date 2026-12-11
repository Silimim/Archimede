<script lang="ts" module>
  import type { IconName } from './icons';

  export interface MenuItem {
    id: string;
    label: string;
    icon?: IconName;
    enabled: boolean;
    /** Motivo della disabilitazione: tooltip + `aria-describedby`. */
    reason?: string;
    destructive?: boolean;
    shortcut?: string;
    /** Le voci di sezioni diverse sono separate da una linea. */
    section?: string;
  }
</script>

<script lang="ts">
  import { onMount, tick } from 'svelte';
  import Icon from './Icon.svelte';
  import { surface } from './surface';
  import { tooltip } from './tooltip.svelte';

  let {
    items,
    x,
    y,
    label,
    onselect,
    onclose,
  }: {
    items: MenuItem[];
    x: number;
    y: number;
    label: string;
    onselect: (id: string) => void;
    onclose: () => void;
  } = $props();

  let menu: HTMLDivElement | undefined = $state();
  let pos = $state({ x: 0, y: 0 });
  let active = $state(0);
  const uid = Math.random().toString(36).slice(2, 8);
  let typed = '';
  let typedTimer: ReturnType<typeof setTimeout> | null = null;

  function itemsEls(): HTMLElement[] {
    return menu ? [...menu.querySelectorAll<HTMLElement>('[role="menuitem"]')] : [];
  }

  function focusAt(index: number): void {
    const els = itemsEls();
    if (els.length === 0) {
      return;
    }
    active = (index + els.length) % els.length;
    els[active]?.focus();
  }

  onMount(() => {
    // Posizione: vicino al punto richiesto, sempre dentro la finestra.
    const rect = menu?.getBoundingClientRect();
    const w = rect?.width ?? 260;
    const h = rect?.height ?? 300;
    pos = {
      x: Math.max(8, Math.min(x, window.innerWidth - w - 8)),
      y: Math.max(8, Math.min(y, window.innerHeight - h - 8)),
    };
    const firstEnabled = items.findIndex((i) => i.enabled);
    void tick().then(() => focusAt(firstEnabled >= 0 ? firstEnabled : 0));

    const outside = (e: PointerEvent): void => {
      if (menu && !menu.contains(e.target as Node)) {
        onclose();
      }
    };
    window.addEventListener('pointerdown', outside, true);
    window.addEventListener('blur', onclose);
    window.addEventListener('resize', onclose);
    return () => {
      window.removeEventListener('pointerdown', outside, true);
      window.removeEventListener('blur', onclose);
      window.removeEventListener('resize', onclose);
    };
  });

  function activate(item: MenuItem): void {
    if (item.enabled) {
      onselect(item.id);
    }
  }

  function keydown(event: KeyboardEvent): void {
    switch (event.key) {
      case 'ArrowDown':
        focusAt(active + 1);
        break;
      case 'ArrowUp':
        focusAt(active - 1);
        break;
      case 'Home':
        focusAt(0);
        break;
      case 'End':
        focusAt(items.length - 1);
        break;
      case 'Escape':
      case 'Tab':
        onclose();
        break;
      case 'Enter':
      case ' ': {
        const item = items[active];
        if (item) {
          activate(item);
        }
        break;
      }
      default:
        if (event.key.length === 1 && !event.ctrlKey && !event.metaKey && !event.altKey) {
          typed += event.key.toLowerCase();
          if (typedTimer) clearTimeout(typedTimer);
          typedTimer = setTimeout(() => (typed = ''), 600);
          const start = typed.length === 1 ? active + 1 : active;
          for (let i = 0; i < items.length; i++) {
            const idx = (start + i) % items.length;
            if (items[idx]?.label.toLowerCase().startsWith(typed)) {
              focusAt(idx);
              break;
            }
          }
          break;
        }
        return;
    }
    event.preventDefault();
    event.stopPropagation();
  }
</script>

<div
  bind:this={menu}
  class="glass dense menu"
  use:surface={{ live: true }}
  role="menu"
  aria-label={label}
  tabindex="-1"
  style:transform="translate({pos.x}px, {pos.y}px)"
  onkeydown={keydown}
>
  {#each items as item, i (item.id)}
    {#if i > 0 && item.section !== items[i - 1]?.section}
      <div class="sep" role="separator"></div>
    {/if}
    <div
      role="menuitem"
      class="item"
      class:disabled={!item.enabled}
      class:destructive={item.destructive}
      tabindex="-1"
      aria-disabled={!item.enabled || undefined}
      aria-describedby={item.reason ? `${uid}-r-${i}` : undefined}
      use:tooltip={item.reason}
      onclick={() => activate(item)}
      onpointerenter={() => focusAt(i)}
      onkeydown={() => {}}
    >
      {#if item.icon}<Icon name={item.icon} size={16} />{:else}<span class="pad"></span>{/if}
      <span class="label">{item.label}</span>
      {#if item.shortcut}<kbd>{item.shortcut}</kbd>{/if}
      {#if item.reason}<span id="{uid}-r-{i}" class="sr-only">{item.reason}</span>{/if}
    </div>
  {/each}
</div>

<style>
  .menu {
    position: fixed;
    left: 0;
    top: 0;
    z-index: var(--z-menu);
    min-width: 240px;
    max-width: 340px;
    padding: 6px;
    border-radius: var(--radius-card);
    animation: pop var(--dur-fast) var(--ease-out);
    outline: none;
  }

  @keyframes pop {
    from {
      opacity: 0;
    }
  }

  .item {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 32px;
    padding: 0 10px;
    border-radius: 8px;
    font-size: var(--text-md);
    cursor: pointer;
    outline: none;
  }

  .item:focus {
    background: var(--active);
  }

  .item:focus-visible {
    box-shadow: inset 0 0 0 1.5px var(--accent);
  }

  .item.disabled {
    color: var(--text-faint);
    cursor: default;
  }

  .item.destructive:not(.disabled) {
    color: var(--state-err);
  }

  .label {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .pad {
    width: 16px;
  }

  .sep {
    height: 1px;
    margin: 5px 6px;
    background: var(--line);
  }
</style>
