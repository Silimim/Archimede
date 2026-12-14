/** Esecuzione delle azioni del menu contestuale e della palette. */
import { coreId, findNode } from '../canvas/scene';
import { t } from '../i18n';
import { jobs } from '../stores/jobs.svelte';
import { tools } from '../stores/tools.svelte';
import { ui } from '../stores/ui.svelte';
import { workspace } from '../stores/workspace.svelte';
import {
  actionsFor,
  descendantServices,
  IMMEDIATE,
  type ActionId,
  type MenuEntry,
} from './catalog';

/** Voci del menu per un nodo, con lo stato attuale degli strumenti e dei job. */
export function entriesFor(nodeId: string): MenuEntry[] {
  const tree = workspace.tree;
  const ref = tree ? findNode(tree, nodeId) : null;
  if (!tree || !ref) {
    return [];
  }
  return actionsFor(ref, {
    tree,
    tool: (id) => tools.health(id),
    buildxMissing: tools.buildxMissing,
    jobs: {
      retryable: (ids) => jobs.retryableFor(ids) !== null,
      any: (ids) => jobs.latestFor(ids) !== null,
    },
  });
}

export async function runAction(
  action: ActionId,
  nodeId: string,
  returnFocus: HTMLElement | null = null,
): Promise<void> {
  const entry = entriesFor(nodeId).find((e) => e.id === action);
  if (!entry) {
    return;
  }
  if (!entry.enabled) {
    ui.notify(entry.label, 'info', entry.reason);
    return;
  }
  if (!IMMEDIATE.has(action)) {
    ui.dialog = { action, nodeId, returnFocus };
    return;
  }
  const ref = workspace.tree ? findNode(workspace.tree, nodeId) : null;
  if (!ref || !workspace.tree) {
    return;
  }
  const ids = new Set(descendantServices(ref, workspace.tree).map((s) => s.id));
  if (action === 'showLog') {
    const job = jobs.latestFor(ids);
    if (job) jobs.showLog(job.id);
    return;
  }
  if (action === 'retryFailed') {
    const job = jobs.retryableFor(ids);
    if (job) await jobs.followup({ kind: 'retryFailed', jobId: job.id });
    return;
  }
  // I comandi IPC vogliono l'id del core, non la chiave UI.
  const result =
    action === 'openGithub'
      ? await workspace.openOnGithub(coreId(ref))
      : await workspace.openInFileManager(coreId(ref));
  if (!result.ok) {
    ui.notify(t('toast.actionFailed', { action: entry.label }), 'error', result.error.message);
  }
}
