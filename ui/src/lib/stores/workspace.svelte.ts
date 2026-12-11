/**
 * Stato del workspace nella UI: albero dal core (cache all'avvio, poi scansione),
 * aggiornato dagli eventi `tree_changed` / `node_health_changed` senza polling (§11.3).
 *
 * Senza Tauri (anteprima nel browser) usa i dati di esempio e le azioni rispondono con
 * un errore esplicito.
 */
import { isTauri } from '@tauri-apps/api/core';
import {
  commands,
  events,
  type AppInfo,
  type CommandError,
  type OverrideAction,
  type OverridesView,
  type ScanOptions,
} from '../bindings';
import { demoTree, stressTree } from '../demo';
import { t } from '../i18n';
import { applyHealthChange, call, type Tree } from '../workspace';

export type Busy = null | 'load' | 'scan' | 'roots' | 'override';
export type Outcome<T = void> = { ok: true; data: T } | { ok: false; error: CommandError };

const DEMO_ERROR: CommandError = { code: 'DEMO_MODE', message: '' };

export class WorkspaceStore {
  tree = $state<Tree | null>(null);
  loadError = $state<CommandError | null>(null);
  busy = $state<Busy>('load');
  appInfo = $state<AppInfo | null>(null);
  /** `demo`: dati di esempio (nessun IPC); `stress`: N progetti sintetici. */
  mode = $state<'live' | 'demo' | 'stress'>('live');

  #unlisten: (() => void)[] = [];

  get hasRoots(): boolean {
    return (this.tree?.roots.length ?? 0) > 0;
  }

  get projectCount(): number {
    return this.tree?.projects.length ?? 0;
  }

  get serviceCount(): number {
    return this.tree?.projects.reduce((n, p) => n + p.services.length, 0) ?? 0;
  }

  /** Avvia: legge l'albero (dalla cache) e si iscrive agli eventi del core. */
  async init(): Promise<void> {
    if (!isTauri()) {
      this.mode = 'demo';
      this.tree = demoTree();
      this.busy = null;
      return;
    }
    const listen = async (): Promise<void> => {
      this.#unlisten.push(
        await events.treeChanged.listen(() => {
          if (this.mode === 'live') {
            void this.refresh();
          }
        }),
        await events.nodeHealthChanged.listen((event) => {
          if (this.mode === 'live' && this.tree) {
            this.tree = applyHealthChange(this.tree, event.payload);
          }
        }),
      );
    };
    await Promise.all([
      listen().catch(() => undefined),
      call(() => commands.appInfo()).then((r) => {
        if (r.ok) {
          this.appInfo = r.data;
        }
      }),
      this.refresh(),
    ]);
    this.busy = null;
  }

  dispose(): void {
    this.#unlisten.forEach((off) => off());
    this.#unlisten = [];
  }

  async refresh(): Promise<void> {
    if (this.mode !== 'live') {
      return;
    }
    const result = await call(() => commands.getTree());
    if (result.ok) {
      this.tree = result.data;
      this.loadError = null;
    } else {
      this.loadError = result.error;
    }
  }

  /** Stress test del canvas: sostituisce l'albero con `count` progetti sintetici. */
  setStress(count: number | null): void {
    if (count === null) {
      if (isTauri()) {
        this.mode = 'live';
        void this.refresh();
      } else {
        this.mode = 'demo';
        this.tree = demoTree();
      }
      return;
    }
    this.mode = 'stress';
    this.tree = stressTree(count);
  }

  async #treeCommand(
    kind: Busy,
    command: () => ReturnType<typeof commands.getTree>,
  ): Promise<Outcome> {
    if (this.mode !== 'live') {
      return { ok: false, error: { ...DEMO_ERROR, message: t('demo.unavailable') } };
    }
    this.busy = kind;
    const result = await call(command);
    this.busy = null;
    if (!result.ok) {
      return result;
    }
    this.tree = result.data;
    return { ok: true, data: undefined };
  }

  rescan(): Promise<Outcome> {
    return this.#treeCommand('scan', () => commands.rescan());
  }

  /** Selettore cartelle del sistema, poi aggiunta della radice. `data` = annullato. */
  async addRoot(): Promise<Outcome<boolean>> {
    if (this.mode !== 'live') {
      return { ok: false, error: { ...DEMO_ERROR, message: t('demo.unavailable') } };
    }
    const picked = await call(() => commands.pickRootFolder());
    if (!picked.ok) {
      return picked;
    }
    const path = picked.data;
    if (path === null) {
      return { ok: true, data: false };
    }
    const added = await this.#treeCommand('roots', () => commands.addRoot(path, null));
    return added.ok ? { ok: true, data: true } : added;
  }

  removeRoot(id: number): Promise<Outcome> {
    return this.#treeCommand('roots', () => commands.removeRoot(id));
  }

  updateRoot(id: number, options: ScanOptions): Promise<Outcome> {
    return this.#treeCommand('roots', () => commands.updateRoot(id, options));
  }

  /** Applica un override; restituisce l'id dell'eventuale nodo creato. */
  async override(action: OverrideAction): Promise<Outcome<string | null>> {
    if (this.mode !== 'live') {
      return { ok: false, error: { ...DEMO_ERROR, message: t('demo.unavailable') } };
    }
    this.busy = 'override';
    const result = await call(() => commands.applyOverride(action));
    this.busy = null;
    if (!result.ok) {
      return result;
    }
    this.tree = result.data.tree;
    return { ok: true, data: result.data.createdId };
  }

  async overrides(): Promise<Outcome<OverridesView>> {
    if (this.mode !== 'live') {
      return { ok: false, error: { ...DEMO_ERROR, message: t('demo.unavailable') } };
    }
    return call(() => commands.listOverrides());
  }

  async openOnGithub(serviceId: string): Promise<Outcome> {
    if (this.mode !== 'live') {
      return { ok: false, error: { ...DEMO_ERROR, message: t('demo.unavailable') } };
    }
    const r = await call(() => commands.openOnGithub(serviceId, true));
    return r.ok ? { ok: true, data: undefined } : r;
  }

  async openInFileManager(nodeId: string): Promise<Outcome> {
    if (this.mode !== 'live') {
      return { ok: false, error: { ...DEMO_ERROR, message: t('demo.unavailable') } };
    }
    const r = await call(() => commands.openInFileManager(nodeId));
    return r.ok ? { ok: true, data: undefined } : r;
  }
}

export const workspace = new WorkspaceStore();
