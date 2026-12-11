/**
 * Navigazione nella costellazione: pila dei livelli (radice → gruppo → progetto), nodo
 * selezionato (mostrato nell'inspector) e ultimo spostamento (per scegliere l'animazione).
 */
import { findNode, pathTo, sameLevel, type Level } from '../canvas/scene';
import type { Tree } from '../workspace';

export type Move =
  { kind: 'enter'; fromId: string } | { kind: 'exit'; toId: string } | { kind: 'jump' };

const ROOT: Level = { kind: 'root' };

export class Navigation {
  path = $state<Level[]>([ROOT]);
  selectedId = $state<string | null>(null);
  lastMove = $state<Move>({ kind: 'jump' });

  get current(): Level {
    return this.path[this.path.length - 1] ?? ROOT;
  }

  get depth(): number {
    return this.path.length - 1;
  }

  /** Entra in un gruppo o progetto visibile nel livello corrente. */
  enter(kind: 'group' | 'project', id: string): void {
    const level: Level = { kind, id };
    if (sameLevel(this.current, level)) {
      this.selectedId = id;
      return;
    }
    this.lastMove = { kind: 'enter', fromId: id };
    this.path = [...this.path, level];
    this.selectedId = id;
  }

  /** Risale di un livello; `false` se si è già alla radice. */
  up(): boolean {
    if (this.path.length <= 1) {
      if (this.selectedId !== null) {
        this.selectedId = null;
        return true;
      }
      return false;
    }
    const left = this.current;
    this.path = this.path.slice(0, -1);
    const id = left.kind === 'root' ? null : left.id;
    this.lastMove = id ? { kind: 'exit', toId: id } : { kind: 'jump' };
    this.selectedId = id;
    return true;
  }

  /** Torna al livello `depth` della pila (breadcrumb). */
  goTo(depth: number): void {
    if (depth >= this.path.length - 1 || depth < 0) {
      return;
    }
    if (depth === this.path.length - 2) {
      this.up();
      return;
    }
    const target = this.path[depth];
    this.path = this.path.slice(0, depth + 1);
    this.lastMove = { kind: 'jump' };
    this.selectedId = target && target.kind !== 'root' ? target.id : null;
  }

  select(id: string | null): void {
    this.selectedId = id;
  }

  /** Porta in vista un nodo qualsiasi (palette): apre i livelli necessari e lo seleziona. */
  reveal(tree: Tree, id: string): void {
    const ref = findNode(tree, id);
    if (!ref) {
      return;
    }
    let path = pathTo(tree, id);
    // Un progetto o un gruppo si "apre": si mostrano i suoi contenuti.
    if (ref.kind === 'project') {
      path = [...path, { kind: 'project', id }];
    } else if (ref.kind === 'group') {
      path = [...path, { kind: 'group', id }];
    }
    const same =
      path.length === this.path.length && path.every((l, i) => sameLevel(l, this.path[i] ?? ROOT));
    if (!same) {
      const last = path[path.length - 1];
      const extendsCurrent =
        path.length === this.path.length + 1 &&
        this.path.every((l, i) => sameLevel(l, path[i] ?? ROOT));
      this.lastMove =
        extendsCurrent && last && last.kind !== 'root'
          ? { kind: 'enter', fromId: last.id }
          : { kind: 'jump' };
      this.path = path;
    }
    this.selectedId = id;
  }

  /** Dopo un cambio dell'albero: elimina i livelli e la selezione che non esistono più. */
  reconcile(tree: Tree): void {
    const valid = (level: Level): boolean =>
      level.kind === 'root' ||
      (level.kind === 'group'
        ? tree.groups.some((g) => g.id === level.id)
        : tree.projects.some((p) => p.id === level.id));
    const keep: Level[] = [];
    for (const level of this.path) {
      if (!valid(level)) {
        break;
      }
      keep.push(level);
    }
    // Un progetto spostato in un gruppo: il percorso salvato non è più quello giusto.
    const last = keep[keep.length - 1];
    if (last && last.kind === 'project') {
      const expected = pathTo(tree, last.id);
      if (expected.length !== keep.length - 1) {
        keep.splice(0, keep.length, ...expected, last);
      }
    }
    if (keep.length !== this.path.length || keep.some((l, i) => l !== this.path[i])) {
      this.lastMove = { kind: 'jump' };
      this.path = keep.length > 0 ? keep : [ROOT];
    }
    if (this.selectedId !== null && !findNode(tree, this.selectedId)) {
      const cur = this.current;
      this.selectedId = cur.kind === 'root' ? null : cur.id;
    }
  }
}

export const nav = new Navigation();
