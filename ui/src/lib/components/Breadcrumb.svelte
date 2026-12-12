<script lang="ts">
  import { nodeName } from '../canvas/scene';
  import Icon from '../glass/Icon.svelte';
  import { t } from '../i18n';
  import { nav } from '../stores/navigation.svelte';
  import { workspace } from '../stores/workspace.svelte';

  const crumbs = $derived.by(() => {
    const tree = workspace.tree;
    const out = nav.path.map((level, depth) => ({
      depth,
      label:
        level.kind === 'root'
          ? t('breadcrumb.workspace')
          : ((tree && nodeName(tree, level.id)) ?? '…'),
    }));
    return out;
  });

  // Un servizio selezionato dentro il progetto compare come ultimo elemento.
  const leaf = $derived.by(() => {
    const tree = workspace.tree;
    const id = nav.selectedId;
    const cur = nav.current;
    if (!tree || !id || (cur.kind !== 'root' && cur.id === id)) {
      return null;
    }
    return nodeName(tree, id);
  });
</script>

<nav class="crumbs" aria-label={t('breadcrumb.label')}>
  <ol>
    {#each crumbs as crumb (crumb.depth)}
      {@const last = crumb.depth === crumbs.length - 1}
      <li>
        {#if crumb.depth > 0}<Icon name="chevronRight" size={14} class="sep" />{/if}
        {#if last && !leaf}
          <span class="current" aria-current="location">{crumb.label}</span>
        {:else}
          <button type="button" class="crumb" onclick={() => nav.goTo(crumb.depth)}>
            {#if crumb.depth === 0}<Icon name="home" size={14} />{/if}
            {crumb.label}
          </button>
        {/if}
      </li>
    {/each}
    {#if leaf}
      <li>
        <Icon name="chevronRight" size={14} class="sep" />
        <span class="current" aria-current="location">{leaf}</span>
      </li>
    {/if}
  </ol>
</nav>

<style>
  .crumbs {
    min-width: 0;
  }

  ol {
    display: flex;
    align-items: center;
    gap: 2px;
    margin: 0;
    padding: 0;
    list-style: none;
    min-width: 0;
  }

  li {
    display: flex;
    align-items: center;
    gap: 2px;
    min-width: 0;
    color: var(--text-faint);
  }

  .crumb,
  .current {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    max-width: 220px;
    height: 28px;
    padding: 0 8px;
    border-radius: 8px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--text-md);
  }

  .crumb {
    border: none;
    background: none;
    color: var(--text-muted);
    cursor: pointer;
  }

  .crumb:hover {
    background: var(--hover);
    color: var(--text);
  }

  .current {
    color: var(--text);
    font-weight: var(--weight-semibold);
  }
</style>
