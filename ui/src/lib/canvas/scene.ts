/**
 * Dalla struttura del workspace ai nodi del canvas, un livello alla volta:
 * radice (gruppi + progetti senza gruppo) → gruppo (i suoi progetti) → progetto (i servizi
 * come bolle satellite attorno al progetto).
 */
import type { HealthSummary } from '../bindings';
import { tn } from '../i18n';
import type { Group, Project, Service, Tree } from '../workspace';

export type NodeKind = 'group' | 'project' | 'service';

export type Level =
  { kind: 'root' } | { kind: 'group'; id: string } | { kind: 'project'; id: string };

export interface SceneNode {
  id: string;
  kind: NodeKind;
  name: string;
  monogram: string;
  /** Riga secondaria (es. "7 servizi", branch corrente). */
  subtitle: string;
  health: HealthSummary;
  /** Servizi discendenti. */
  serviceCount: number;
  radius: number;
  color: string | null;
  /** Clic/Invio entra nel nodo (gruppi e progetti). */
  enterable: boolean;
}

export interface SceneLevel {
  level: Level;
  /** Il nodo in cui si è entrati, al centro (assente alla radice). */
  core: SceneNode | null;
  nodes: SceneNode[];
}

/** Raggio della bolla: l'area cresce con il numero di servizi. */
export function bubbleRadius(kind: NodeKind, services: number): number {
  const n = Math.max(1, services);
  switch (kind) {
    case 'service':
      return 40;
    case 'project':
      return Math.round(Math.min(110, 38 + 13 * Math.sqrt(n)));
    case 'group':
      return Math.round(Math.min(130, 50 + 12 * Math.sqrt(n)));
  }
}

/** Raggio della bolla al centro di un livello. */
export function coreRadius(kind: NodeKind, services: number): number {
  return Math.round(Math.min(120, 64 + 8 * Math.sqrt(Math.max(1, services))));
}

/** Monogramma di una o due lettere dal nome ("promo-tool-backend" → "PT"). */
export function monogram(name: string): string {
  const words = name
    .replace(/([a-z])([A-Z])/g, '$1 $2')
    .split(/[\s\-_.]+/)
    .filter((w) => /[\p{L}\p{N}]/u.test(w));
  const first = (w: string | undefined): string => (w ? (w.match(/[\p{L}\p{N}]/u)?.[0] ?? '') : '');
  const letters =
    words.length >= 2
      ? first(words[0]) + first(words[1])
      : (words[0] ?? name).replace(/[^\p{L}\p{N}]/gu, '').slice(0, 2);
  return letters.toUpperCase() || '?';
}

/**
 * Chiave UI di un servizio. Un progetto `auto_single` ha lo stesso id (percorso
 * normalizzato) del suo unico servizio (§5): nella UI i servizi hanno quindi un prefisso,
 * così selezione, chiavi dei blocchi `each` e posizioni restano univoche. Gruppi
 * (`group:N`) e progetti usano l'id del core così com'è.
 */
export const SERVICE_KEY_PREFIX = 'svc:';

export function serviceKey(serviceId: string): string {
  return SERVICE_KEY_PREFIX + serviceId;
}

export function serviceNode(service: Service): SceneNode {
  const git = service.git;
  return {
    id: serviceKey(service.id),
    kind: 'service',
    name: service.name,
    monogram: monogram(service.name),
    subtitle: git?.branch ?? (git?.detached ? 'HEAD' : ''),
    health: service.health,
    serviceCount: 1,
    radius: bubbleRadius('service', 1),
    color: null,
    enterable: false,
  };
}

export function projectNode(project: Project): SceneNode {
  const n = project.services.length;
  return {
    id: project.id,
    kind: 'project',
    name: project.name,
    monogram: monogram(project.name),
    subtitle: tn('count.services', n),
    health: project.health,
    serviceCount: n,
    radius: bubbleRadius('project', n),
    color: project.color,
    enterable: true,
  };
}

export function groupNode(group: Group, projects: Project[]): SceneNode {
  const services = projects.reduce((sum, p) => sum + p.services.length, 0);
  return {
    id: group.id,
    kind: 'group',
    name: group.name,
    monogram: monogram(group.name),
    subtitle: tn('count.projects', projects.length),
    health: group.health,
    serviceCount: services,
    radius: bubbleRadius('group', services),
    color: group.color,
    enterable: true,
  };
}

function groupProjects(tree: Tree, group: Group): Project[] {
  const byId = new Map(tree.projects.map((p) => [p.id, p]));
  return group.projectIds.flatMap((id) => byId.get(id) ?? []);
}

/** Nodi di un livello; `null` se il nodo del livello non esiste più. */
export function buildLevel(tree: Tree, level: Level): SceneLevel | null {
  switch (level.kind) {
    case 'root': {
      const groups = tree.groups.map((g) => groupNode(g, groupProjects(tree, g)));
      const loose = tree.projects.filter((p) => p.groupId === null).map(projectNode);
      return { level, core: null, nodes: [...groups, ...loose] };
    }
    case 'group': {
      const group = tree.groups.find((g) => g.id === level.id);
      if (!group) {
        return null;
      }
      const projects = groupProjects(tree, group);
      const core = groupNode(group, projects);
      core.radius = coreRadius('group', core.serviceCount);
      return { level, core, nodes: projects.map(projectNode) };
    }
    case 'project': {
      const project = tree.projects.find((p) => p.id === level.id);
      if (!project) {
        return null;
      }
      const core = projectNode(project);
      core.radius = coreRadius('project', core.serviceCount);
      return { level, core, nodes: project.services.map(serviceNode) };
    }
  }
}

export type NodeRef =
  | { kind: 'group'; group: Group }
  | { kind: 'project'; project: Project }
  | { kind: 'service'; service: Service; project: Project };

/** Trova un nodo per chiave UI (vedi `serviceKey`) o per id del core. */
export function findNode(tree: Tree, id: string): NodeRef | null {
  if (id.startsWith(SERVICE_KEY_PREFIX)) {
    const raw = id.slice(SERVICE_KEY_PREFIX.length);
    for (const project of tree.projects) {
      const service = project.services.find((s) => s.id === raw);
      if (service) {
        return { kind: 'service', service, project };
      }
    }
    return null;
  }
  const group = tree.groups.find((g) => g.id === id);
  if (group) {
    return { kind: 'group', group };
  }
  for (const project of tree.projects) {
    if (project.id === id) {
      return { kind: 'project', project };
    }
    const service = project.services.find((s) => s.id === id);
    if (service) {
      return { kind: 'service', service, project };
    }
  }
  return null;
}

/** Id del core del nodo (per i comandi IPC e gli override). */
export function coreId(ref: NodeRef): string {
  switch (ref.kind) {
    case 'group':
      return ref.group.id;
    case 'project':
      return ref.project.id;
    case 'service':
      return ref.service.id;
  }
}

/** Chiave UI del nodo (selezione, menu, palette). */
export function nodeKey(ref: NodeRef): string {
  return ref.kind === 'service' ? serviceKey(ref.service.id) : coreId(ref);
}

/** Livelli da attraversare per mostrare un nodo (il nodo è visibile nell'ultimo). */
export function pathTo(tree: Tree, id: string): Level[] {
  const ref = findNode(tree, id);
  const root: Level = { kind: 'root' };
  if (!ref || ref.kind === 'group') {
    return [root];
  }
  const project = ref.project;
  const viaGroup: Level[] =
    project.groupId !== null && tree.groups.some((g) => g.id === project.groupId)
      ? [{ kind: 'group', id: project.groupId }]
      : [];
  if (ref.kind === 'project') {
    return [root, ...viaGroup];
  }
  return [root, ...viaGroup, { kind: 'project', id: project.id }];
}

/** Nome visualizzato di un nodo, per breadcrumb e annunci. */
export function nodeName(tree: Tree, id: string): string | null {
  const ref = findNode(tree, id);
  if (!ref) {
    return null;
  }
  switch (ref.kind) {
    case 'group':
      return ref.group.name;
    case 'project':
      return ref.project.name;
    case 'service':
      return ref.service.name;
  }
}

/** Uguaglianza tra livelli. */
export function sameLevel(a: Level, b: Level): boolean {
  return a.kind === b.kind && (a.kind === 'root' || a.id === (b as { id: string }).id);
}

/** Chiave stabile di un livello. */
export function levelKey(level: Level): string {
  return level.kind === 'root' ? 'root' : `${level.kind}:${level.id}`;
}
