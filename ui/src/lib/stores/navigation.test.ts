import { describe, expect, it } from 'vitest';
import { demoTree } from '../demo';
import type { Tree } from '../workspace';
import { Navigation } from './navigation.svelte';

const tree = demoTree();
const GROUP = 'group:1';
const CLIENT = 'demo:/cliente-rossi';
const CLIENT_SERVICE = 'demo:/cliente-rossi/backend';
const SHOP = 'demo:/shop';

describe('navigazione', () => {
  it('entra e risale annotando lo spostamento', () => {
    const nav = new Navigation();
    expect(nav.depth).toBe(0);
    nav.enter('group', GROUP);
    nav.enter('project', CLIENT);
    expect(nav.depth).toBe(2);
    expect(nav.current).toEqual({ kind: 'project', id: CLIENT });
    expect(nav.lastMove).toEqual({ kind: 'enter', fromId: CLIENT });
    expect(nav.selectedId).toBe(CLIENT);

    expect(nav.up()).toBe(true);
    expect(nav.current).toEqual({ kind: 'group', id: GROUP });
    expect(nav.lastMove).toEqual({ kind: 'exit', toId: CLIENT });
    expect(nav.selectedId).toBe(CLIENT);
  });

  it('alla radice Esc toglie prima la selezione, poi non fa nulla', () => {
    const nav = new Navigation();
    nav.select(SHOP);
    expect(nav.up()).toBe(true);
    expect(nav.selectedId).toBeNull();
    expect(nav.up()).toBe(false);
  });

  it('entrare nel livello corrente seleziona soltanto', () => {
    const nav = new Navigation();
    nav.enter('project', SHOP);
    nav.enter('project', SHOP);
    expect(nav.depth).toBe(1);
  });

  it('il breadcrumb salta a un livello qualsiasi', () => {
    const nav = new Navigation();
    nav.enter('group', GROUP);
    nav.enter('project', CLIENT);
    nav.goTo(0);
    expect(nav.depth).toBe(0);
    expect(nav.lastMove).toEqual({ kind: 'jump' });
    expect(nav.selectedId).toBeNull();
    nav.goTo(5);
    expect(nav.depth).toBe(0);
  });

  it('il breadcrumb sul penultimo livello equivale a risalire', () => {
    const nav = new Navigation();
    nav.enter('group', GROUP);
    nav.enter('project', CLIENT);
    nav.goTo(1);
    expect(nav.lastMove).toEqual({ kind: 'exit', toId: CLIENT });
  });

  it('reveal apre i livelli necessari per un servizio dentro un gruppo', () => {
    const nav = new Navigation();
    nav.reveal(tree, CLIENT_SERVICE);
    expect(nav.path).toEqual([
      { kind: 'root' },
      { kind: 'group', id: GROUP },
      { kind: 'project', id: CLIENT },
    ]);
    expect(nav.selectedId).toBe(CLIENT_SERVICE);
    expect(nav.lastMove).toEqual({ kind: 'jump' });
  });

  it('reveal di un progetto visibile lo apre con l’animazione di ingresso', () => {
    const nav = new Navigation();
    nav.reveal(tree, SHOP);
    expect(nav.current).toEqual({ kind: 'project', id: SHOP });
    expect(nav.lastMove).toEqual({ kind: 'enter', fromId: SHOP });
    nav.reveal(tree, 'non-esiste');
    expect(nav.selectedId).toBe(SHOP);
  });

  it('reconcile elimina i livelli spariti e corregge i progetti spostati', () => {
    const nav = new Navigation();
    nav.reveal(tree, CLIENT_SERVICE);
    // Il gruppo viene sciolto: il progetto torna alla radice.
    const dissolved: Tree = {
      ...tree,
      groups: [],
      projects: tree.projects.map((p) => ({ ...p, groupId: null })),
    };
    nav.reconcile(dissolved);
    expect(nav.path).toEqual([{ kind: 'root' }]);

    nav.enter('project', CLIENT);
    nav.reconcile(tree);
    expect(nav.path).toEqual([
      { kind: 'root' },
      { kind: 'group', id: GROUP },
      { kind: 'project', id: CLIENT },
    ]);
    expect(nav.lastMove).toEqual({ kind: 'jump' });
  });

  it('reconcile toglie una selezione che non esiste più', () => {
    const nav = new Navigation();
    nav.enter('project', SHOP);
    nav.select('demo:/shop/api');
    nav.reconcile({
      ...tree,
      projects: tree.projects.map((p) =>
        p.id === SHOP ? { ...p, services: p.services.filter((s) => s.name !== 'api') } : p,
      ),
    });
    expect(nav.selectedId).toBe(SHOP);
  });
});
