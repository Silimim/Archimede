/**
 * Azione Svelte per le superfici di vetro.
 *
 * - `live: true` chiede uno slot di blur live (tier Alto, massimo ~4): se lo ottiene la
 *   superficie usa `backdrop-filter`, altrimenti ricade sul finto vetro.
 * - In ogni caso mantiene `--fg-x/--fg-y`, la posizione dell'elemento nella finestra, per
 *   allineare la texture sfocata dell'aurora (finto vetro). Le posizioni si rileggono solo
 *   quando cambiano dimensioni o layout, mai a ogni frame.
 */
import type { Action } from 'svelte/action';
import { frameLoop } from '../canvas/frame-loop';
import { liveGlass } from './tier';

export interface SurfaceOptions {
  live?: boolean;
}

let counter = 0;

export function alignFakeGlass(node: HTMLElement): void {
  const rect = node.getBoundingClientRect();
  node.style.setProperty('--fg-x', `${Math.round(rect.left)}px`);
  node.style.setProperty('--fg-y', `${Math.round(rect.top)}px`);
}

export const surface: Action<HTMLElement, SurfaceOptions | undefined> = (node, options) => {
  const id = `surface-${++counter}`;
  let live = false;

  const setLive = (wanted: boolean): void => {
    if (wanted) {
      live = liveGlass.acquire(id);
    } else {
      liveGlass.release(id);
      live = false;
    }
    node.dataset.live = String(live);
  };

  let pending: (() => void) | null = null;
  const align = (): void => {
    if (pending) {
      return;
    }
    // Letto al frame successivo, a layout stabile: un solo task, poi il loop si ferma.
    pending = frameLoop.add(() => {
      pending?.();
      pending = null;
      alignFakeGlass(node);
      return false;
    });
  };

  setLive(options?.live ?? false);
  alignFakeGlass(node);
  const observer = new ResizeObserver(align);
  observer.observe(node);
  window.addEventListener('resize', align);
  node.addEventListener('transitionend', align);

  return {
    update(next) {
      setLive(next?.live ?? false);
      align();
    },
    destroy() {
      pending?.();
      observer.disconnect();
      window.removeEventListener('resize', align);
      node.removeEventListener('transitionend', align);
      liveGlass.release(id);
    },
  };
};
