// Aggiornamenti automatici (§14): controllo e installazione su richiesta, dalle
// impostazioni. Il core risponde UPDATE_DISABLED nelle build senza updater configurato
// (sviluppo, CI): la UI lo mostra come stato, non come errore.

import { isTauri } from '@tauri-apps/api/core';
import { commands, type UpdateInfo_Serialize } from '../bindings';
import { call } from '../workspace';

export type UpdatePhase =
  'idle' | 'checking' | 'upToDate' | 'available' | 'installing' | 'disabled' | 'error';

type Check = Awaited<ReturnType<typeof commands.checkUpdate>>;
type Install = Awaited<ReturnType<typeof commands.installUpdate>>;

/** Comandi usati dallo store (sostituibili nei test). */
export interface UpdateBackend {
  check(): Promise<Check>;
  install(version: string): Promise<Install>;
}

const ipc: UpdateBackend = {
  check: () => commands.checkUpdate(),
  install: (version) => commands.installUpdate(version),
};

export class UpdatesStore {
  phase = $state<UpdatePhase>('idle');
  info = $state<UpdateInfo_Serialize | null>(null);
  error = $state<string | null>(null);

  constructor(private readonly backend: UpdateBackend = ipc) {}

  /** Disponibile solo nell'app (non in `npm run dev:ui`). */
  get supported(): boolean {
    return isTauri();
  }

  async check(): Promise<void> {
    if (this.phase === 'checking' || this.phase === 'installing') return;
    this.phase = 'checking';
    this.error = null;
    const r = await call(() => this.backend.check());
    if (r.ok) {
      this.info = r.data;
      this.phase = r.data ? 'available' : 'upToDate';
    } else if (r.error.code === 'UPDATE_DISABLED') {
      this.phase = 'disabled';
    } else {
      this.phase = 'error';
      this.error = r.error.message;
    }
  }

  /** Installa la versione mostrata; se riesce l'app si riavvia da sola. */
  async install(): Promise<void> {
    const version = this.info?.version;
    if (!version || this.phase !== 'available') return;
    this.phase = 'installing';
    const r = await call(() => this.backend.install(version));
    if (!r.ok) {
      this.phase = 'error';
      this.error = r.error.message;
    }
  }
}

export const updates = new UpdatesStore();
