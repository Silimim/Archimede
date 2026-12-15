/**
 * Azioni del menu contestuale per livello (§6.2) e loro disponibilità.
 *
 * Ogni azione si applica a tutti i servizi discendenti del nodo. Quelle delle fasi
 * successive (editor/terminale) sono presenti ma disabilitate, sempre con il motivo;
 * organizzazione, apertura, operazioni git e Docker, analisi AI e log dei job sono attive.
 */
import type { AiStatus } from '../ai';
import type { ToolId } from '../bindings';
import type { NodeRef } from '../canvas/scene';
import { t, type MessageKey } from '../i18n';
import type { ToolHealth } from '../stores/tools.svelte';
import type { Project, Service, Tree } from '../workspace';
import type { IconName } from '../glass/icons';

export type ActionId =
  | 'switchBranch'
  | 'pull'
  | 'gitPush'
  | 'dockerBuild'
  | 'dockerPush'
  | 'dockerBuildPush'
  | 'dockerConfig'
  | 'retryFailed'
  | 'analyze'
  | 'openEditor'
  | 'openTerminal'
  | 'openFileManager'
  | 'openGithub'
  | 'showLog'
  | 'rename'
  | 'move'
  | 'merge'
  | 'split'
  | 'exclude'
  | 'deleteProject';

export type Section = 'git' | 'docker' | 'ai' | 'open' | 'log' | 'organize';

export interface MenuEntry {
  id: ActionId;
  section: Section;
  label: string;
  icon: IconName;
  enabled: boolean;
  /** Perché l'azione è disabilitata (mostrato nel tooltip e letto dagli screen reader). */
  reason?: string;
  destructive?: boolean;
  shortcut?: string;
}

export interface ActionContext {
  tree: Tree;
  tool: (id: ToolId) => ToolHealth;
  /** buildx manca (le build non sono possibili, il push sì). */
  buildxMissing?: boolean;
  /** Stato di Antigravity CLI verificato dal core (più preciso del solo `PATH`). */
  ai?: AiStatus;
  /** Job noti per i servizi indicati (assente: nessun job). */
  jobs?: {
    /** C'è un job concluso con step falliti da riprovare. */
    retryable: (serviceIds: ReadonlySet<string>) => boolean;
    /** C'è almeno un job. */
    any: (serviceIds: ReadonlySet<string>) => boolean;
  };
}

type Kind = NodeRef['kind'];

interface Definition {
  id: ActionId;
  section: Section;
  icon: IconName;
  levels: readonly Kind[];
  label: (kind: Kind) => MessageKey;
  shortcut?: string;
  destructive?: boolean;
  /** Motivo per cui non è disponibile, o `null` se lo è. */
  check: (ref: NodeRef, ctx: ActionContext) => string | null;
}

const ALL: readonly Kind[] = ['group', 'project', 'service'];

/** Servizi a cui si applica un'azione sul nodo. */
export function descendantServices(ref: NodeRef, tree: Tree): Service[] {
  switch (ref.kind) {
    case 'service':
      return [ref.service];
    case 'project':
      return ref.project.services;
    case 'group': {
      const ids = new Set(ref.group.projectIds);
      return tree.projects.filter((p) => ids.has(p.id)).flatMap((p) => p.services);
    }
  }
}

function gitReason(ctx: ActionContext): string | null {
  return ctx.tool('git') === 'missing' ? t('reason.gitMissing') : null;
}

function serviceIds(ref: NodeRef, ctx: ActionContext): Set<string> {
  return new Set(descendantServices(ref, ctx.tree).map((s) => s.id));
}

function dockerReason(ref: NodeRef, ctx: ActionContext): string | null {
  if (descendantServices(ref, ctx.tree).every((s) => s.dockerTargets.length === 0)) {
    return t('reason.noDockerfile');
  }
  switch (ctx.tool('docker')) {
    case 'missing':
      return t('reason.dockerMissing');
    case 'stopped':
      return t('reason.dockerStopped');
    default:
      return null;
  }
}

function dockerBuildReason(ref: NodeRef, ctx: ActionContext): string | null {
  return dockerReason(ref, ctx) ?? (ctx.buildxMissing ? t('reason.buildxMissing') : null);
}

function project(ref: NodeRef): Project | null {
  return ref.kind === 'project' ? ref.project : ref.kind === 'service' ? ref.project : null;
}

const DEFINITIONS: readonly Definition[] = [
  {
    id: 'switchBranch',
    section: 'git',
    icon: 'branch',
    levels: ALL,
    label: () => 'action.switchBranch',
    check: (_r, ctx) => gitReason(ctx),
  },
  {
    id: 'pull',
    section: 'git',
    icon: 'pull',
    levels: ALL,
    label: () => 'action.pull',
    check: (_r, ctx) => gitReason(ctx),
  },
  {
    id: 'gitPush',
    section: 'git',
    icon: 'push',
    levels: ALL,
    label: () => 'action.gitPush',
    check: (_r, ctx) => gitReason(ctx),
  },
  {
    id: 'dockerBuild',
    section: 'docker',
    icon: 'build',
    levels: ALL,
    label: () => 'action.dockerBuild',
    check: dockerBuildReason,
  },
  {
    id: 'dockerPush',
    section: 'docker',
    icon: 'push',
    levels: ALL,
    label: () => 'action.dockerPush',
    check: dockerReason,
  },
  {
    id: 'dockerBuildPush',
    section: 'docker',
    icon: 'rocket',
    levels: ALL,
    label: () => 'action.dockerBuildPush',
    check: dockerBuildReason,
  },
  {
    id: 'dockerConfig',
    section: 'docker',
    icon: 'docker',
    levels: ['project', 'service'],
    label: (k) => (k === 'service' ? 'action.dockerConfigProject' : 'action.dockerConfig'),
    check: () => null,
  },
  {
    id: 'retryFailed',
    section: 'docker',
    icon: 'retry',
    levels: ['group', 'project'],
    label: () => 'action.retryFailed',
    check: (ref, ctx) =>
      ctx.jobs?.retryable(serviceIds(ref, ctx)) ? null : t('reason.noFailedJobs'),
  },
  {
    id: 'analyze',
    section: 'ai',
    icon: 'sparkle',
    levels: ['project', 'service'],
    label: (k) => (k === 'project' ? 'action.analyzeAll' : 'action.analyze'),
    check: (ref, ctx) => {
      const status = ctx.ai ?? 'unknown';
      if (status === 'missing' || (status === 'unknown' && ctx.tool('agy') === 'missing')) {
        return t('reason.agyMissing');
      }
      if (status === 'unauthenticated') {
        return t('reason.agyNotAuthenticated');
      }
      const services = descendantServices(ref, ctx.tree);
      if (services.some((s) => s.health.state === 'analyzing')) {
        return t('reason.aiRunning');
      }
      return services.some((s) => s.health.openErrors > 0) ? null : t('reason.noErrors');
    },
  },
  {
    id: 'openEditor',
    section: 'open',
    icon: 'code',
    levels: ['project', 'service'],
    label: () => 'action.openEditor',
    check: () => t('reason.editorSoon'),
  },
  {
    id: 'openTerminal',
    section: 'open',
    icon: 'terminal',
    levels: ['project', 'service'],
    label: () => 'action.openTerminal',
    check: () => t('reason.terminalSoon'),
  },
  {
    id: 'openFileManager',
    section: 'open',
    icon: 'folder',
    levels: ['project', 'service'],
    label: () => 'action.openFileManager',
    check: (ref) =>
      ref.kind === 'project' && ref.project.anchorPath === null ? t('reason.manualNoFolder') : null,
  },
  {
    id: 'openGithub',
    section: 'open',
    icon: 'github',
    levels: ['service'],
    label: () => 'action.openGithub',
    check: (ref) =>
      ref.kind === 'service' && !ref.service.git?.github ? t('reason.noGithub') : null,
  },
  {
    id: 'showLog',
    section: 'log',
    icon: 'log',
    levels: ALL,
    label: () => 'action.showLog',
    shortcut: 'Ctrl+L',
    check: (ref, ctx) => (ctx.jobs?.any(serviceIds(ref, ctx)) ? null : t('reason.noJobs')),
  },
  {
    id: 'rename',
    section: 'organize',
    icon: 'pencil',
    levels: ALL,
    label: () => 'action.rename',
    shortcut: 'F2',
    check: () => null,
  },
  {
    id: 'move',
    section: 'organize',
    icon: 'move',
    levels: ALL,
    label: (k) =>
      k === 'group'
        ? 'action.moveGroup'
        : k === 'project'
          ? 'action.moveProject'
          : 'action.moveService',
    check: (ref, ctx) => {
      if (ref.kind === 'group' && ctx.tree.groups.length < 2) {
        return t('reason.singleGroup');
      }
      if (ref.kind === 'service' && ctx.tree.projects.length < 2) {
        return t('reason.singleProject');
      }
      return null;
    },
  },
  {
    id: 'merge',
    section: 'organize',
    icon: 'merge',
    levels: ALL,
    label: (k) => (k === 'group' ? 'action.mergeGroup' : 'action.merge'),
    check: (ref, ctx) => {
      if (ref.kind === 'service') {
        return t('reason.mergeService');
      }
      if (ref.kind === 'group' && ctx.tree.groups.length < 2) {
        return t('reason.singleGroup');
      }
      if (ref.kind === 'project' && ctx.tree.projects.length < 2) {
        return t('reason.singleProject');
      }
      return null;
    },
  },
  {
    id: 'split',
    section: 'organize',
    icon: 'split',
    levels: ALL,
    label: (k) =>
      k === 'group' ? 'action.dissolveGroup' : k === 'project' ? 'action.split' : 'action.detach',
    check: (ref) => {
      const p = project(ref);
      if (ref.kind === 'project' && (p?.services.length ?? 0) < 2) {
        return t('reason.splitNeedsTwo');
      }
      if (ref.kind === 'service' && (p?.services.length ?? 0) < 2) {
        return t('reason.alreadyAlone');
      }
      return null;
    },
  },
  {
    id: 'exclude',
    section: 'organize',
    icon: 'eyeOff',
    levels: ALL,
    destructive: true,
    label: () => 'action.exclude',
    check: (ref) => {
      if (ref.kind === 'group') {
        return t('reason.excludeGroup');
      }
      if (ref.kind === 'project' && ref.project.anchorPath === null) {
        return t('reason.manualExclude');
      }
      return null;
    },
  },
];

/** Voci del menu contestuale per un nodo, nell'ordine della tabella §6.2. */
export function actionsFor(ref: NodeRef, ctx: ActionContext): MenuEntry[] {
  const entries: MenuEntry[] = DEFINITIONS.filter((d) => d.levels.includes(ref.kind)).map((d) => {
    const reason = d.check(ref, ctx);
    return {
      id: d.id,
      section: d.section,
      label: t(d.label(ref.kind)),
      icon: d.icon,
      enabled: reason === null,
      ...(reason !== null ? { reason } : {}),
      ...(d.destructive ? { destructive: true } : {}),
      ...(d.shortcut ? { shortcut: d.shortcut } : {}),
    };
  });
  if (ref.kind === 'project' && ref.project.origin === 'manual') {
    entries.push({
      id: 'deleteProject',
      section: 'organize',
      label: t('action.deleteProject'),
      icon: 'trash',
      enabled: true,
      destructive: true,
    });
  }
  return entries;
}

/** Azioni che si eseguono subito, senza dialog. */
export const IMMEDIATE: ReadonlySet<ActionId> = new Set([
  'analyze',
  'openFileManager',
  'openGithub',
  'retryFailed',
  'showLog',
]);

/** Azioni con il dialog delle operazioni git (anteprima e conferma). */
export const GIT_DIALOG: ReadonlySet<ActionId> = new Set(['switchBranch', 'pull', 'gitPush']);

/** Azioni con il dialog delle operazioni Docker (immagini, tag e preflight). */
export const DOCKER_DIALOG: ReadonlySet<ActionId> = new Set([
  'dockerBuild',
  'dockerPush',
  'dockerBuildPush',
]);
