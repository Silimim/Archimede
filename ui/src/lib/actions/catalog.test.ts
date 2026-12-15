import { describe, expect, it } from 'vitest';
import { findNode, type NodeRef } from '../canvas/scene';
import { demoTree } from '../demo';
import type { AiStatus } from '../ai';
import { t } from '../i18n';
import type { ToolHealth } from '../stores/tools.svelte';
import type { ToolId } from '../bindings';
import type { Tree } from '../workspace';
import {
  actionsFor,
  descendantServices,
  DOCKER_DIALOG,
  GIT_DIALOG,
  IMMEDIATE,
  type ActionContext,
  type ActionId,
} from './catalog';

const tree = demoTree();

function ref(id: string, from: Tree = tree): NodeRef {
  const r = findNode(from, id);
  if (!r) throw new Error(`nodo ${id} non trovato`);
  return r;
}

function menu(
  id: string,
  tools: Partial<Record<ToolId, ToolHealth>> = {},
  from: Tree = tree,
  jobs?: ActionContext['jobs'],
  buildxMissing = false,
  ai?: AiStatus,
) {
  const entries = actionsFor(ref(id, from), {
    tree: from,
    tool: (tool) => tools[tool] ?? 'ok',
    buildxMissing,
    ...(jobs ? { jobs } : {}),
    ...(ai ? { ai } : {}),
  });
  return new Map(entries.map((e) => [e.id, e]));
}

const PHASE_1: ActionId[] = ['rename', 'move', 'merge', 'split', 'exclude'];

describe('menu contestuale (§6.2)', () => {
  it('le voci dipendono dal livello', () => {
    const group = menu('group:1');
    const project = menu('demo:/shop');
    const service = menu('demo:/shop/api');
    expect(group.has('analyze')).toBe(false);
    expect(group.has('openFileManager')).toBe(false);
    expect(project.has('retryFailed')).toBe(true);
    expect(project.has('openGithub')).toBe(false);
    expect(service.has('retryFailed')).toBe(false);
    expect(service.has('openGithub')).toBe(true);
  });

  it('l’analisi AI è attiva sugli errori aperti, altrimenti dice perché no', () => {
    const service = menu('demo:/shop/api', {}, tree, undefined, false, 'ok');
    expect(service.get('analyze')?.enabled).toBe(true);
    expect(service.get('analyze')?.label).toBe(t('action.analyze'));
    expect(IMMEDIATE.has('analyze')).toBe(true);
    // Un servizio del progetto è già in analisi: niente seconda sessione.
    const project = menu('demo:/shop', {}, tree, undefined, false, 'ok');
    expect(project.get('analyze')?.label).toBe(t('action.analyzeAll'));
    expect(project.get('analyze')?.reason).toBe(t('reason.aiRunning'));
    expect(menu('demo:/blog', {}, tree, undefined, false, 'ok').get('analyze')?.reason).toBe(
      t('reason.noErrors'),
    );
    expect(
      menu('demo:/shop/api', {}, tree, undefined, false, 'unauthenticated').get('analyze')?.reason,
    ).toBe(t('reason.agyNotAuthenticated'));
    // Il core trova agy anche fuori dal PATH: il suo stato vale più del rilevamento.
    expect(
      menu('demo:/shop/api', { agy: 'missing' }, tree, undefined, false, 'ok').get('analyze')
        ?.enabled,
    ).toBe(true);
    expect(
      menu('demo:/shop/api', {}, tree, undefined, false, 'missing').get('analyze')?.reason,
    ).toBe(t('reason.agyMissing'));
  });

  it('git e Docker sono attivi', () => {
    const service = menu('demo:/shop/api');
    for (const id of ['dockerBuild', 'dockerPush', 'dockerBuildPush'] as ActionId[]) {
      expect(service.get(id)?.enabled, id).toBe(true);
      expect(DOCKER_DIALOG.has(id)).toBe(true);
      expect(IMMEDIATE.has(id)).toBe(false);
    }
    expect(service.get('dockerConfig')?.enabled).toBe(true);
    expect(menu('demo:/shop').get('dockerConfig')?.label).toBe(t('action.dockerConfig'));
    expect(menu('group:1').has('dockerConfig')).toBe(false);
    for (const id of ['pull', 'gitPush', 'switchBranch'] as ActionId[]) {
      expect(service.get(id)?.enabled, id).toBe(true);
      expect(GIT_DIALOG.has(id)).toBe(true);
    }
  });

  it('log e "riprova i falliti" dipendono dai job dei servizi', () => {
    expect(menu('demo:/shop/api').get('showLog')?.reason).toBe(t('reason.noJobs'));
    expect(menu('demo:/shop').get('retryFailed')?.reason).toBe(t('reason.noFailedJobs'));
    const seen: string[][] = [];
    const jobs: ActionContext['jobs'] = {
      retryable: (ids) => {
        seen.push([...ids]);
        return ids.has('demo:/shop/api');
      },
      any: (ids) => ids.size > 0,
    };
    expect(menu('demo:/shop', {}, tree, jobs).get('retryFailed')?.enabled).toBe(true);
    expect(seen[0]).toContain('demo:/shop/web');
    expect(menu('demo:/blog', {}, tree, jobs).get('retryFailed')?.enabled).toBe(false);
    expect(menu('demo:/shop/api', {}, tree, jobs).get('showLog')?.enabled).toBe(true);
    expect(IMMEDIATE.has('showLog') && IMMEDIATE.has('retryFailed')).toBe(true);
  });

  it('le azioni già possibili con la Fase 1 sono attive', () => {
    const project = menu('demo:/shop');
    for (const id of [...PHASE_1, 'openFileManager'] as ActionId[]) {
      expect(project.get(id)?.enabled, id).toBe(true);
    }
    expect(menu('demo:/shop/api').get('openGithub')?.enabled).toBe(true);
    expect(IMMEDIATE.has('openGithub')).toBe(true);
  });

  it('il motivo di Docker spiega cosa manca', () => {
    expect(menu('demo:/blog').get('dockerBuild')?.reason).toBe(t('reason.noDockerfile'));
    expect(menu('demo:/shop', { docker: 'stopped' }).get('dockerBuild')?.reason).toBe(
      t('reason.dockerStopped'),
    );
    expect(menu('demo:/shop', { docker: 'missing' }).get('dockerPush')?.reason).toBe(
      t('reason.dockerMissing'),
    );
    // Senza buildx niente build, ma il push delle immagini già costruite resta possibile.
    const noBuildx = menu('demo:/shop', {}, tree, undefined, true);
    expect(noBuildx.get('dockerBuild')?.reason).toBe(t('reason.buildxMissing'));
    expect(noBuildx.get('dockerBuildPush')?.enabled).toBe(false);
    expect(noBuildx.get('dockerPush')?.enabled).toBe(true);
    expect(menu('demo:/shop', { git: 'missing' }).get('pull')?.reason).toBe(t('reason.gitMissing'));
    expect(menu('demo:/shop', { agy: 'missing' }).get('analyze')?.reason).toBe(
      t('reason.agyMissing'),
    );
  });

  it('organizzazione: casi non applicabili', () => {
    expect(menu('demo:/shop/api').get('merge')?.reason).toBe(t('reason.mergeService'));
    expect(menu('demo:/blog').get('split')?.reason).toBe(t('reason.splitNeedsTwo'));
    expect(menu('demo:/blog/blog').get('split')?.reason).toBe(t('reason.alreadyAlone'));
    expect(menu('group:1').get('exclude')?.reason).toBe(t('reason.excludeGroup'));
    expect(menu('group:1').get('move')?.enabled).toBe(false);
  });

  it('un servizio senza GitHub non si apre su GitHub', () => {
    const noGithub: Tree = {
      ...tree,
      projects: tree.projects.map((p) => ({
        ...p,
        services: p.services.map((s) => (s.git ? { ...s, git: { ...s.git, github: null } } : s)),
      })),
    };
    expect(menu('demo:/shop/api', {}, noGithub).get('openGithub')?.enabled).toBe(false);
  });

  it('solo i progetti manuali si possono eliminare', () => {
    expect(menu('demo:/shop').has('deleteProject')).toBe(false);
    const manual: Tree = {
      ...tree,
      projects: tree.projects.map((p) =>
        p.id === 'demo:/shop' ? { ...p, origin: 'manual', anchorPath: null } : p,
      ),
    };
    const entries = menu('demo:/shop', {}, manual);
    expect(entries.get('deleteProject')?.enabled).toBe(true);
    expect(entries.get('openFileManager')?.enabled).toBe(false);
    expect(entries.get('exclude')?.enabled).toBe(false);
  });

  it('i servizi di un gruppo sono quelli dei suoi progetti', () => {
    expect(descendantServices(ref('group:1'), tree)).toHaveLength(6);
  });
});
