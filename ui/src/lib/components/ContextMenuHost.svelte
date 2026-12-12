<script lang="ts">
  import { entriesFor, runAction } from '../actions/run';
  import { nodeName } from '../canvas/scene';
  import Menu from '../glass/Menu.svelte';
  import { t } from '../i18n';
  import { ui } from '../stores/ui.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import type { ActionId } from '../actions/catalog';

  const request = $derived(ui.menu);
  const items = $derived(request ? entriesFor(request.nodeId) : []);
  const name = $derived(
    request && workspace.tree ? (nodeName(workspace.tree, request.nodeId) ?? '') : '',
  );

  function close(): void {
    const focus = ui.menu?.returnFocus;
    ui.menu = null;
    focus?.focus({ preventScroll: true });
  }

  function select(id: string): void {
    const req = ui.menu;
    if (!req) return;
    ui.menu = null;
    // Il focus torna alla bolla se non si apre un dialog (che lo gestisce da sé).
    void runAction(id as ActionId, req.nodeId, req.returnFocus).then(() => {
      if (!ui.dialog) req.returnFocus?.focus({ preventScroll: true });
    });
  }
</script>

{#if request && items.length > 0}
  {#key request}
    <Menu
      {items}
      x={request.x}
      y={request.y}
      label={t('menu.label', { name })}
      onselect={select}
      onclose={close}
    />
  {/key}
{/if}
