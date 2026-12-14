<script lang="ts">
  /**
   * Dialog delle azioni di organizzazione (§5.3): rinomina, sposta, unisci, dividi,
   * escludi. Ogni conferma diventa uno o più override persistiti dal core.
   */
  import { findNode, serviceKey, type NodeRef } from '../canvas/scene';
  import type { CommandError, OverrideAction } from '../bindings';
  import Button from '../glass/Button.svelte';
  import Dialog from '../glass/Dialog.svelte';
  import { t } from '../i18n';
  import { nav } from '../stores/navigation.svelte';
  import { ui } from '../stores/ui.svelte';
  import { workspace } from '../stores/workspace.svelte';
  import { DOCKER_DIALOG, GIT_DIALOG } from '../actions/catalog';
  import { entriesFor } from '../actions/run';

  // Le operazioni git e Docker hanno i loro dialog.
  const request = $derived(
    ui.dialog &&
      !GIT_DIALOG.has(ui.dialog.action) &&
      !DOCKER_DIALOG.has(ui.dialog.action) &&
      ui.dialog.action !== 'dockerConfig'
      ? ui.dialog
      : null,
  );
  const ref = $derived<NodeRef | null>(
    request && workspace.tree ? findNode(workspace.tree, request.nodeId) : null,
  );
  const entry = $derived(
    request ? entriesFor(request.nodeId).find((e) => e.id === request.action) : undefined,
  );

  let open = $state(false);
  let name = $state('');
  let target = $state('');
  let newGroup = $state('');
  let selected = $state<string[]>([]);
  let error = $state<CommandError | null>(null);
  let busy = $state(false);

  const NEW_GROUP = '__new__';
  const NO_GROUP = '__none__';
  const AUTO = '__auto__';

  function nameOf(r: NodeRef): string {
    return r.kind === 'group'
      ? r.group.name
      : r.kind === 'project'
        ? r.project.name
        : r.service.name;
  }

  // Inizializza i campi a ogni nuova richiesta.
  $effect(() => {
    const r = ref;
    const req = request;
    if (!req || !r) {
      open = false;
      return;
    }
    error = null;
    busy = false;
    newGroup = '';
    selected = [];
    target = '';
    name = req.action === 'split' && r.kind === 'project' ? `${r.project.name}-2` : nameOf(r);
    if (req.action === 'move' && r.kind === 'project') {
      target = r.project.groupId ?? NO_GROUP;
    }
    if (req.action === 'move' && r.kind === 'group') {
      target = String(workspace.tree?.groups.findIndex((g) => g.id === r.group.id) ?? 0);
    }
    open = true;
  });

  function close(): void {
    const focus = ui.dialog?.returnFocus;
    open = false;
    ui.dialog = null;
    focus?.focus({ preventScroll: true });
  }

  const title = $derived(entry?.label ?? '');
  const otherProjects = $derived(
    workspace.tree?.projects.filter((p) =>
      ref?.kind === 'project'
        ? p.id !== ref.project.id
        : ref?.kind === 'service'
          ? p.id !== ref.project.id
          : true,
    ) ?? [],
  );
  const otherGroups = $derived(
    workspace.tree?.groups.filter((g) => (ref?.kind === 'group' ? g.id !== ref.group.id : true)) ??
      [],
  );

  async function apply(actions: OverrideAction[]): Promise<string | null | false> {
    let created: string | null = null;
    for (const action of actions) {
      const r = await workspace.override(action);
      if (!r.ok) {
        error = r.error;
        return false;
      }
      created = r.data ?? created;
    }
    return created;
  }

  async function submit(event: SubmitEvent): Promise<void> {
    event.preventDefault();
    const r = ref;
    const req = request;
    if (!r || !req || busy) return;
    busy = true;
    error = null;
    let ok: string | null | false = false;
    let after: (() => void) | null = null;
    switch (req.action) {
      case 'rename':
        if (r.kind === 'group') {
          ok = await apply([
            {
              kind: 'updateGroup',
              groupId: r.group.id,
              name,
              color: r.group.color,
              order: r.group.order,
            },
          ]);
        } else if (r.kind === 'project') {
          ok = await apply([
            { kind: 'renameProject', projectId: r.project.id, name: name.trim() || null },
          ]);
        } else {
          ok = await apply([
            { kind: 'renameService', serviceId: r.service.id, name: name.trim() || null },
          ]);
        }
        break;
      case 'move':
        if (r.kind === 'service') {
          ok = await apply([
            {
              kind: 'moveService',
              serviceId: r.service.id,
              targetProjectId: target === AUTO ? null : target,
            },
          ]);
          after = () => workspace.tree && nav.reveal(workspace.tree, serviceKey(r.service.id));
        } else if (r.kind === 'project') {
          let groupId: string | null = target === NO_GROUP ? null : target;
          if (target === NEW_GROUP) {
            const created = await apply([{ kind: 'createGroup', name: newGroup, color: null }]);
            if (created === false) break;
            groupId = created;
          }
          ok = await apply([{ kind: 'setProjectGroup', projectId: r.project.id, groupId }]);
        } else {
          // Riordino: si riassegna l'ordine a tutti i gruppi nella nuova sequenza.
          const groups = [...(workspace.tree?.groups ?? [])];
          const from = groups.findIndex((g) => g.id === r.group.id);
          const [moved] = groups.splice(from, 1);
          if (moved) groups.splice(Number(target), 0, moved);
          ok = await apply(
            groups.map((g, order) => ({
              kind: 'updateGroup',
              groupId: g.id,
              name: g.name,
              color: g.color,
              order,
            })),
          );
        }
        break;
      case 'merge':
        if (r.kind === 'project') {
          ok = await apply([{ kind: 'mergeProjects', sourceId: r.project.id, targetId: target }]);
          const dest = target;
          after = () => workspace.tree && nav.reveal(workspace.tree, dest);
        } else if (r.kind === 'group') {
          ok = await apply([
            ...r.group.projectIds.map((projectId): OverrideAction => ({
              kind: 'setProjectGroup',
              projectId,
              groupId: target,
            })),
            { kind: 'deleteGroup', groupId: r.group.id },
          ]);
        }
        break;
      case 'split':
        if (r.kind === 'group') {
          ok = await apply([{ kind: 'deleteGroup', groupId: r.group.id }]);
        } else if (r.kind === 'project') {
          ok = await apply([
            { kind: 'splitProject', projectId: r.project.id, serviceIds: selected, name },
          ]);
        } else {
          ok = await apply([
            { kind: 'splitProject', projectId: r.project.id, serviceIds: [r.service.id], name },
          ]);
        }
        if (ok) {
          const created = ok;
          after = () => workspace.tree && nav.reveal(workspace.tree, created);
        }
        break;
      case 'exclude': {
        const path =
          r.kind === 'project'
            ? r.project.anchorPath
            : r.kind === 'service'
              ? r.service.path
              : null;
        if (path) ok = await apply([{ kind: 'excludePath', path }]);
        break;
      }
      case 'deleteProject':
        if (r.kind === 'project')
          ok = await apply([{ kind: 'deleteProject', projectId: r.project.id }]);
        break;
      default:
        break;
    }
    busy = false;
    if (ok !== false) {
      const label = title;
      close();
      ui.notify(t('toast.done', { action: label }), 'success');
      if (workspace.tree) nav.reconcile(workspace.tree);
      after?.();
    }
  }

  const canSubmit = $derived.by(() => {
    const r = ref;
    const req = request;
    if (!r || !req || busy) return false;
    switch (req.action) {
      case 'rename':
        return r.kind === 'group' ? name.trim() !== '' : true;
      case 'move':
        if (r.kind === 'project') return target !== NEW_GROUP || newGroup.trim() !== '';
        return target !== '';
      case 'merge':
        return target !== '';
      case 'split':
        if (r.kind === 'project') {
          return (
            name.trim() !== '' && selected.length > 0 && selected.length < r.project.services.length
          );
        }
        return r.kind === 'group' || name.trim() !== '';
      default:
        return true;
    }
  });

  const destructive = $derived(
    request?.action === 'exclude' || request?.action === 'deleteProject',
  );
</script>

{#if request && ref}
  <Dialog bind:open {title} size="sm" onclose={close}>
    <form id="action-form" onsubmit={submit}>
      {#if request.action === 'rename'}
        <label class="field">
          <span>{t('dialog.newName')}</span>
          <!-- svelte-ignore a11y_autofocus -->
          <input bind:value={name} autofocus required={ref.kind === 'group'} maxlength="120" />
        </label>
        {#if ref.kind !== 'group'}<p class="hint">{t('dialog.renameHint')}</p>{/if}
      {:else if request.action === 'move' && ref.kind === 'service'}
        <label class="field">
          <span>{t('dialog.targetProject')}</span>
          <select bind:value={target} required>
            <option value="" disabled>{t('dialog.choose')}</option>
            {#if ref.service.relocated}<option value={AUTO}>{t('dialog.backToAuto')}</option>{/if}
            {#each otherProjects as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
          </select>
        </label>
      {:else if request.action === 'move' && ref.kind === 'project'}
        <label class="field">
          <span>{t('dialog.targetGroup')}</span>
          <select bind:value={target}>
            <option value={NO_GROUP}>{t('dialog.noGroup')}</option>
            {#each workspace.tree?.groups ?? [] as g (g.id)}<option value={g.id}>
                {g.name}
              </option>{/each}
            <option value={NEW_GROUP}>{t('dialog.newGroup')}</option>
          </select>
        </label>
        {#if target === NEW_GROUP}
          <label class="field">
            <span>{t('dialog.groupName')}</span>
            <input bind:value={newGroup} required maxlength="80" />
          </label>
        {/if}
      {:else if request.action === 'move' && ref.kind === 'group'}
        <label class="field">
          <span>{t('dialog.position')}</span>
          <select bind:value={target}>
            {#each workspace.tree?.groups ?? [] as g, i (g.id)}
              <option value={String(i)}>
                {i + 1}. {g.id === ref.group.id ? t('dialog.current') : g.name}
              </option>
            {/each}
          </select>
        </label>
      {:else if request.action === 'merge'}
        <p class="hint">
          {ref.kind === 'group' ? t('dialog.mergeGroupHint') : t('dialog.mergeHint')}
        </p>
        <label class="field">
          <span>{t('dialog.mergeInto')}</span>
          <select bind:value={target} required>
            <option value="" disabled>{t('dialog.choose')}</option>
            {#if ref.kind === 'group'}
              {#each otherGroups as g (g.id)}<option value={g.id}>{g.name}</option>{/each}
            {:else}
              {#each otherProjects as p (p.id)}<option value={p.id}>{p.name}</option>{/each}
            {/if}
          </select>
        </label>
      {:else if request.action === 'split' && ref.kind === 'group'}
        <p>{t('dialog.dissolveBody', { name: ref.group.name })}</p>
      {:else if request.action === 'split' && ref.kind === 'project'}
        <fieldset class="field">
          <legend>{t('dialog.splitPick')}</legend>
          {#each ref.project.services as s (s.id)}
            <label class="check">
              <input type="checkbox" value={s.id} bind:group={selected} />
              {s.name}
            </label>
          {/each}
        </fieldset>
        <label class="field">
          <span>{t('dialog.newProjectName')}</span>
          <input bind:value={name} required maxlength="120" />
        </label>
      {:else if request.action === 'split' && ref.kind === 'service'}
        <p class="hint">{t('dialog.detachHint')}</p>
        <label class="field">
          <span>{t('dialog.newProjectName')}</span>
          <input bind:value={name} required maxlength="120" />
        </label>
      {:else if request.action === 'exclude'}
        <p>{t('dialog.excludeBody', { name: nameOf(ref) })}</p>
        <p class="mono path">
          {ref.kind === 'project'
            ? ref.project.anchorPath
            : ref.kind === 'service'
              ? ref.service.path
              : ''}
        </p>
        <p class="hint">{t('dialog.excludeHint')}</p>
      {:else if request.action === 'deleteProject'}
        <p>{t('dialog.deleteProjectBody', { name: nameOf(ref) })}</p>
      {/if}
      {#if error}
        <p class="error" role="alert"><code>{error.code}</code> {error.message}</p>
      {/if}
    </form>
    {#snippet footer()}
      <Button onclick={close}>{t('common.cancel')}</Button>
      <Button
        type="submit"
        form="action-form"
        variant={destructive ? 'danger' : 'primary'}
        disabled={!canSubmit}
        loading={busy}
      >
        {t('common.confirm')}
      </Button>
    {/snippet}
  </Dialog>
{/if}

<style>
  form {
    display: grid;
    gap: var(--space-3);
  }

  .field {
    display: grid;
    gap: 6px;
    margin: 0;
    padding: 0;
    border: none;
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  legend {
    padding: 0;
    margin-bottom: 6px;
  }

  input:not([type='checkbox']),
  select {
    height: 36px;
    padding: 0 10px;
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-control);
    background: var(--field);
    color: var(--text);
    font-size: var(--text-md);
  }

  select option {
    background: var(--bg-elevated);
  }

  .check {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--text);
    font-size: var(--text-md);
  }

  p {
    margin: 0;
  }

  .hint {
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  .path {
    overflow-wrap: anywhere;
    font-size: var(--text-sm);
  }

  .error {
    color: var(--state-err);
    font-size: var(--text-sm);
  }
</style>
