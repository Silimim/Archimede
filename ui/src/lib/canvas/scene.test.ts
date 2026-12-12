import { describe, expect, it } from 'vitest';
import { demoTree } from '../demo';
import type { Tree } from '../workspace';
import {
  bubbleRadius,
  coreId,
  nodeKey,
  serviceKey,
  buildLevel,
  findNode,
  levelKey,
  monogram,
  nodeName,
  pathTo,
  sameLevel,
} from './scene';

const tree = demoTree();

describe('scena', () => {
  it('il raggio cresce con i servizi, con un limite', () => {
    expect(bubbleRadius('project', 1)).toBeLessThan(bubbleRadius('project', 7));
    expect(bubbleRadius('project', 10_000)).toBe(110);
    expect(bubbleRadius('group', 10_000)).toBe(130);
    expect(bubbleRadius('service', 9)).toBe(40);
    expect(bubbleRadius('project', 0)).toBe(bubbleRadius('project', 1));
  });

  it('monogrammi leggibili', () => {
    expect(monogram('promo-tool-backend')).toBe('PT');
    expect(monogram('kiwiCrud')).toBe('KC');
    expect(monogram('shop')).toBe('SH');
    expect(monogram('.dotfiles')).toBe('DO');
    expect(monogram('---')).toBe('?');
  });

  it('la radice mostra gruppi e progetti liberi', () => {
    const root = buildLevel(tree, { kind: 'root' });
    expect(root?.core).toBeNull();
    const ids = root?.nodes.map((n) => n.id) ?? [];
    expect(ids).toContain('group:1');
    expect(ids).toContain('demo:/shop');
    expect(ids).not.toContain('demo:/cliente-rossi');
    const group = root?.nodes.find((n) => n.id === 'group:1');
    expect(group?.serviceCount).toBe(6);
    expect(group?.enterable).toBe(true);
  });

  it('un progetto mostra i servizi come satelliti attorno al nucleo', () => {
    const level = buildLevel(tree, { kind: 'project', id: 'demo:/shop' });
    expect(level?.core?.id).toBe('demo:/shop');
    expect(level?.nodes).toHaveLength(7);
    expect(level?.nodes.every((n) => n.kind === 'service' && !n.enterable)).toBe(true);
    expect(buildLevel(tree, { kind: 'project', id: 'sparito' })).toBeNull();
    expect(buildLevel(tree, { kind: 'group', id: 'sparito' })).toBeNull();
  });

  it('trova i nodi e il percorso per mostrarli', () => {
    expect(findNode(tree, 'demo:/shop/api')?.kind).toBe('service');
    expect(pathTo(tree, 'demo:/cliente-rossi/backend')).toEqual([
      { kind: 'root' },
      { kind: 'group', id: 'group:1' },
      { kind: 'project', id: 'demo:/cliente-rossi' },
    ]);
    expect(pathTo(tree, 'demo:/shop')).toEqual([{ kind: 'root' }]);
    expect(nodeName(tree, 'group:1')).toBe('Clienti');
    expect(nodeName(tree, 'sparito')).toBeNull();
  });

  it('confronto e chiave dei livelli', () => {
    expect(sameLevel({ kind: 'root' }, { kind: 'root' })).toBe(true);
    expect(sameLevel({ kind: 'project', id: 'a' }, { kind: 'group', id: 'a' })).toBe(false);
    expect(levelKey({ kind: 'project', id: 'a' })).toBe('project:a');
  });

  it('un progetto a repo singolo e il suo servizio hanno chiavi UI diverse', () => {
    // Come nel core: progetto `auto_single` e servizio condividono il percorso normalizzato.
    const blog = tree.projects.find((p) => p.name === 'blog');
    const service = blog?.services[0];
    if (!blog || !service) throw new Error('dati demo cambiati');
    const same: Tree = {
      ...tree,
      projects: tree.projects.map((p) =>
        p === blog ? { ...p, services: [{ ...service, id: blog.id }] } : p,
      ),
    };
    const level = buildLevel(same, { kind: 'project', id: blog.id });
    const ids = [level?.core?.id, ...(level?.nodes.map((n) => n.id) ?? [])];
    expect(new Set(ids).size).toBe(ids.length);
    expect(findNode(same, blog.id)?.kind).toBe('project');
    const svc = findNode(same, serviceKey(blog.id));
    expect(svc?.kind).toBe('service');
    if (!svc) return;
    expect(coreId(svc)).toBe(blog.id);
    expect(nodeKey(svc)).toBe(serviceKey(blog.id));
    expect(pathTo(same, serviceKey(blog.id))).toEqual([
      { kind: 'root' },
      { kind: 'project', id: blog.id },
    ]);
    expect(findNode(same, serviceKey('sparito'))).toBeNull();
  });
});
