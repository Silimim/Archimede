/**
 * Stato dell'interfaccia: pannelli aperti, menu contestuale, dialog delle azioni, avvisi.
 */
import type { ActionId } from '../actions/catalog';

export interface MenuRequest {
  nodeId: string;
  x: number;
  y: number;
  /** Elemento a cui restituire il focus alla chiusura. */
  returnFocus: HTMLElement | null;
}

export interface DialogRequest {
  action: ActionId;
  nodeId: string;
  returnFocus: HTMLElement | null;
}

export interface Toast {
  id: number;
  kind: 'info' | 'success' | 'error';
  message: string;
  detail?: string;
}

export class UiStore {
  paletteOpen = $state(false);
  settingsOpen = $state(false);
  onboardingOpen = $state(false);
  inspectorOpen = $state(true);
  dockExpanded = $state(false);
  fpsOverlay = $state(false);
  menu = $state<MenuRequest | null>(null);
  dialog = $state<DialogRequest | null>(null);
  /** Sessione AI mostrata nel pannello AI. */
  aiSessionId = $state<string | null>(null);
  toasts = $state<Toast[]>([]);
  /** Messaggio per gli screen reader (regione live). */
  announcement = $state('');

  #toastId = 0;

  get overlayOpen(): boolean {
    return (
      this.paletteOpen ||
      this.settingsOpen ||
      this.onboardingOpen ||
      this.menu !== null ||
      this.dialog !== null ||
      this.aiSessionId !== null
    );
  }

  notify(message: string, kind: Toast['kind'] = 'info', detail?: string): void {
    const id = ++this.#toastId;
    this.toasts = [...this.toasts, { id, kind, message, ...(detail ? { detail } : {}) }].slice(-4);
    const ttl = kind === 'error' ? 8000 : 4000;
    setTimeout(() => this.dismiss(id), ttl);
  }

  dismiss(id: number): void {
    this.toasts = this.toasts.filter((t) => t.id !== id);
  }

  announce(message: string): void {
    // Svuotare prima garantisce che lo stesso messaggio venga riletto.
    this.announcement = '';
    queueMicrotask(() => (this.announcement = message));
  }
}

export const ui = new UiStore();
