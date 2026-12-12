/**
 * Stato del glass a runtime: ambiente rilevato, misura dei frame all'avvio, tier deciso,
 * effetto finestra di sistema. Applica tema, tier e movimento al documento.
 */
import { isTauri } from '@tauri-apps/api/core';
import { commands, type WindowEffect } from '../bindings';
import { frameLoop } from '../canvas/frame-loop';
import { settings } from '../stores/settings.svelte';
import { applyAurora } from './aurora';
import {
  analyzeFrames,
  detectEngine,
  detectOs,
  liveGlass,
  resolveTier,
  type Environment,
  type FrameStats,
  type TierDecision,
} from './tier';

export function detectEnvironment(os: string | null = null): Environment {
  const ua = typeof navigator === 'undefined' ? '' : navigator.userAgent;
  const supports = (prop: string, value: string): boolean =>
    typeof CSS !== 'undefined' && CSS.supports(prop, value);
  const reducedTransparency =
    typeof matchMedia !== 'undefined' &&
    matchMedia('(prefers-reduced-transparency: reduce)').matches;
  return {
    os: detectOs(os, ua),
    engine: detectEngine(ua),
    backdropFilter:
      supports('backdrop-filter', 'blur(2px)') || supports('-webkit-backdrop-filter', 'blur(2px)'),
    cores: typeof navigator !== 'undefined' ? (navigator.hardwareConcurrency ?? null) : null,
    reducedTransparency,
  };
}

/** Misura gli intervalli tra frame per `durationMs`, usando il loop unico. */
export function probeFrames(durationMs = 1500): Promise<FrameStats> {
  return new Promise((resolve) => {
    const intervals: number[] = [];
    let start = 0;
    let previous = 0;
    const remove = frameLoop.add((now) => {
      if (start === 0) {
        start = now;
        previous = now;
        return true;
      }
      intervals.push(now - previous);
      previous = now;
      if (now - start < durationMs) {
        return true;
      }
      remove();
      resolve(analyzeFrames(intervals));
      return false;
    });
  });
}

class GlassRuntime {
  env = $state<Environment>(detectEnvironment());
  stats = $state<FrameStats | null>(null);
  probing = $state(false);
  windowEffect = $state<WindowEffect>('none');
  windowEffectReason = $state<string | null>(null);
  liveSurfaces = $state(0);

  decision: TierDecision = $derived(resolveTier(settings.quality, this.env, this.stats));

  /** Il blur live è applicato davvero (tier Alto e nessun effetto finestra, vedi tokens.css). */
  liveBlur = $derived(this.decision.tier === 'alto' && this.windowEffect === 'none');

  constructor() {
    liveGlass.subscribe((n) => (this.liveSurfaces = n));
  }

  /** Aggiorna il sistema operativo con quello riportato da Rust. */
  setOs(os: string): void {
    this.env = detectEnvironment(os);
  }

  /** Misura i frame all'avvio (una volta), mentre la costellazione si assesta. */
  async probe(): Promise<void> {
    if (this.probing || this.stats) {
      return;
    }
    this.probing = true;
    this.stats = await probeFrames();
    this.probing = false;
  }

  /** Ripete la misura (dalle impostazioni). */
  async reprobe(): Promise<void> {
    this.stats = null;
    await this.probe();
  }

  /** Applica l'effetto di sistema (Mica) se il tier è Alto su Windows. */
  async syncWindowEffect(): Promise<void> {
    const wanted: WindowEffect =
      this.decision.tier === 'alto' && settings.windowEffect && this.env.os === 'windows'
        ? 'mica'
        : 'none';
    if (!isTauri()) {
      this.windowEffect = 'none';
      return;
    }
    try {
      const outcome = await commands.setWindowEffect(wanted, settings.effectiveTheme === 'dark');
      this.windowEffect = outcome.applied;
      this.windowEffectReason = outcome.reason;
    } catch (cause) {
      this.windowEffect = 'none';
      this.windowEffectReason = cause instanceof Error ? cause.message : String(cause);
    }
  }
}

export const glass = new GlassRuntime();

/** Scrive tema, tier, movimento ed effetto finestra sul documento. */
export function applyToDocument(root: HTMLElement): void {
  const theme = settings.effectiveTheme;
  root.dataset.theme = theme;
  root.dataset.tier = glass.decision.tier;
  root.dataset.motion = settings.reducedMotion ? 'reduced' : 'full';
  root.dataset.windowEffect = glass.windowEffect;
  applyAurora(root, theme, window.innerWidth, window.innerHeight);
}
