import type {
  CommandError,
  GroupNode_Serialize,
  Health,
  HealthChange_Serialize,
  HealthCounts,
  HealthReason,
  ProjectNode_Serialize,
  ProjectOrigin,
  ServiceNode_Serialize,
  WorkspaceTree_Serialize,
} from './bindings';
import { getLocale, t, type MessageKey } from './i18n';

/** Albero del workspace come arriva da Rust. */
export type Tree = WorkspaceTree_Serialize;
export type Project = ProjectNode_Serialize;
export type Service = ServiceNode_Serialize;
export type Group = GroupNode_Serialize;
export type HealthChange = HealthChange_Serialize;

/** Esito di una chiamata IPC, per la UI. */
export type Loadable<T> =
  { status: 'loading' } | { status: 'ready'; data: T } | { status: 'error'; error: CommandError };

type Result<T> = { status: 'ok'; data: T } | { status: 'error'; error: CommandError };

/**
 * Esegue un comando tipizzato e ne traduce l'esito. Non rilancia mai: anche un guasto
 * dell'IPC diventa un errore visibile con codice `INTERNAL_IPC`.
 */
export async function call<T>(
  command: () => Promise<Result<T>>,
): Promise<{ ok: true; data: T } | { ok: false; error: CommandError }> {
  try {
    const result = await command();
    return result.status === 'ok'
      ? { ok: true, data: result.data }
      : { ok: false, error: result.error };
  } catch (cause) {
    return {
      ok: false,
      error: {
        code: 'INTERNAL_IPC',
        message: cause instanceof Error ? cause.message : String(cause),
      },
    };
  }
}

/**
 * Applica un evento `node_health_changed` all'albero, senza toccare la struttura.
 * Restituisce un nuovo albero (l'originale non viene modificato). Un evento più vecchio
 * dell'albero corrente viene ignorato.
 */
export function applyHealthChange(tree: Tree, change: HealthChange): Tree {
  if (change.revision < tree.revision) {
    return tree;
  }
  const services = new Map(change.services.map((s) => [s.id, s]));
  const projects = new Map(change.projects.map((p) => [p.id, p.health]));
  const groups = new Map(change.groups.map((g) => [g.id, g.health]));
  return {
    ...tree,
    revision: change.revision,
    groups: tree.groups.map((g) => {
      const health = groups.get(g.id);
      return health ? { ...g, health } : g;
    }),
    projects: tree.projects.map((p) => ({
      ...p,
      health: projects.get(p.id) ?? p.health,
      services: p.services.map((s) => {
        const update = services.get(s.id);
        return update
          ? { ...s, git: update.git, gitError: update.gitError, health: update.health }
          : s;
      }),
    })),
  };
}

/** Una sezione della lista: un gruppo con i suoi progetti, o i progetti senza gruppo. */
export interface Section {
  id: string;
  title: string;
  group: Group | null;
  projects: Project[];
}

/** Divide i progetti per gruppo (nell'ordine dei gruppi), poi quelli senza gruppo. */
export function sections(tree: Tree): Section[] {
  const byId = new Map(tree.projects.map((p) => [p.id, p]));
  const out: Section[] = tree.groups.map((group) => ({
    id: group.id,
    title: group.name,
    group,
    projects: group.projectIds.flatMap((id) => byId.get(id) ?? []),
  }));
  const ungrouped = tree.projects.filter((p) => p.groupId === null);
  if (ungrouped.length > 0) {
    out.push({
      id: 'ungrouped',
      title: tree.groups.length > 0 ? 'Senza gruppo' : 'Progetti',
      group: null,
      projects: ungrouped,
    });
  }
  return out;
}

const HEALTH_LABELS: Readonly<Record<Health, MessageKey>> = {
  unknown: 'health.unknown',
  idle: 'health.idle',
  running: 'health.running',
  warning: 'health.warning',
  error: 'health.error',
  analyzing: 'health.analyzing',
};

/** Etichetta leggibile di uno stato di salute (il colore non è mai l'unico segnale). */
export function healthLabel(health: Health): string {
  return t(HEALTH_LABELS[health]);
}

const ORIGIN_LABELS: Readonly<Record<ProjectOrigin, MessageKey>> = {
  auto_folder: 'origin.autoFolder',
  auto_single: 'origin.autoSingle',
  auto_compose: 'origin.autoCompose',
  manual: 'origin.manual',
};

/** Etichetta dell'origine di un progetto. */
export function originLabel(origin: ProjectOrigin): string {
  return t(ORIGIN_LABELS[origin]);
}

/** Descrizione di un motivo di stato. */
export function reasonLabel(reason: HealthReason): string {
  switch (reason.kind) {
    case 'dirty':
      return t('healthReason.dirty');
    case 'behind':
      return t('healthReason.behind', { commits: reason.commits });
    case 'gitUnreadable':
      return t('healthReason.gitUnreadable', { message: reason.message });
    case 'branchMismatch':
      return t('healthReason.branchMismatch', { branches: reason.branches.join(', ') });
    case 'configInvalid':
      return t('healthReason.configInvalid', { message: reason.message });
    case 'operationRunning':
      return t('healthReason.operationRunning');
    case 'operationFailed':
      return t('healthReason.operationFailed', { code: reason.code, message: reason.message });
    case 'aiAnalyzing':
      return t('healthReason.aiAnalyzing');
  }
}

/** Riassunto dello stato git di un servizio (branch, ahead/behind, modifiche). */
export function gitSummary(service: Service): string {
  const git = service.git;
  if (!git) {
    return service.gitError ? t('git.unreadable') : t('git.notRead');
  }
  const parts: string[] = [];
  if (git.branch) {
    parts.push(git.branch);
  } else if (git.detached) {
    parts.push(git.head ? t('git.detachedAt', { head: git.head.slice(0, 7) }) : t('git.detached'));
  }
  if (git.unborn) {
    parts.push(t('git.unborn'));
  }
  if (git.upstream) {
    const ahead = git.ahead ?? 0;
    const behind = git.behind ?? 0;
    parts.push(ahead === 0 && behind === 0 ? t('git.inSync') : `↑${ahead} ↓${behind}`);
  } else if (git.branch) {
    parts.push(t('git.noUpstream'));
  }
  if (git.dirty) {
    parts.push(t('git.dirty'));
  }
  return parts.join(' · ');
}

/** Segmenti dell'anello di stato: proporzione (0–1) di ciascuno stato presente. */
export function healthSegments(counts: HealthCounts): { state: Health; share: number }[] {
  const order: Health[] = ['error', 'analyzing', 'running', 'warning', 'unknown', 'idle'];
  const total = order.reduce((sum, s) => sum + counts[s], 0);
  if (total === 0) {
    return [];
  }
  return order
    .filter((s) => counts[s] > 0)
    .map((state) => ({ state, share: counts[state] / total }));
}

/** Data e ora leggibili di una scansione (ms dall'epoca Unix). */
export function formatScanTime(ms: number | null, locale: string = getLocale()): string {
  if (ms === null) {
    return t('inspector.never');
  }
  return new Date(ms).toLocaleString(locale, { dateStyle: 'short', timeStyle: 'medium' });
}
