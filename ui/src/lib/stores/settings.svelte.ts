/**
 * Preferenze dell'interfaccia (tema, qualità effetti, movimento), salvate nel
 * `localStorage` della webview. Sono preferenze di sola UI: la configurazione del
 * workspace resta nel database del core.
 */
import { prefersReducedMotion } from 'svelte/motion';
import { MediaQuery } from 'svelte/reactivity';
import { AI_TIMEOUT_DEFAULT, clampTimeout } from '../ai';
import type { Quality } from '../glass/tier';
import { TIERS } from '../glass/tier';
import { systemLocale, type Locale } from '../i18n';

export type ThemePreference = 'dark' | 'light' | 'system';
export type LanguagePreference = 'it' | 'en' | 'system';
export type MotionPreference = 'auto' | 'full' | 'reduced';

export interface SettingsData {
  theme: ThemePreference;
  /** Lingua dell'interfaccia: italiano di default (D5). */
  language: LanguagePreference;
  quality: Quality;
  motion: MotionPreference;
  /** Usa l'effetto di sistema (Mica) nel tier Alto, se disponibile. */
  windowEffect: boolean;
  /** L'introduzione è stata completata o chiusa. */
  onboardingDone: boolean;
  /** Modello di agy (id della CLI); vuoto: quello predefinito della CLI. */
  aiModel: string;
  /** Tempo massimo di una sessione AI, in secondi. */
  aiTimeoutSecs: number;
  /**
   * Modello per i messaggi di commit generati; vuoto: il più leggero tra quelli offerti
   * da agy (un Claude Haiku se c'è).
   */
  aiCommitModel: string;
  /** Analisi automatica di ogni errore (D6), spenta di default. */
  aiAutoAnalyze: boolean;
  /** Opzione avanzata: agy approva da solo le richieste di permesso dei tool. */
  aiSkipPermissions: boolean;
}

export const DEFAULT_SETTINGS: Readonly<SettingsData> = {
  theme: 'dark',
  language: 'it',
  quality: 'auto',
  motion: 'auto',
  // Opzionale: con Mica la webview (WebView2) non applica `backdrop-filter`, quindi i
  // pannelli passano al finto vetro. Il blur live dei pannelli è il default più visibile.
  windowEffect: false,
  onboardingDone: false,
  aiModel: '',
  aiTimeoutSecs: AI_TIMEOUT_DEFAULT,
  aiCommitModel: '',
  aiAutoAnalyze: false,
  aiSkipPermissions: false,
};

export const SETTINGS_KEY = 'archimede.settings.v1';

/** Legge e valida le preferenze salvate: valori sconosciuti tornano ai default. */
export function parseSettings(raw: string | null): SettingsData {
  if (!raw) {
    return { ...DEFAULT_SETTINGS };
  }
  let data: Record<string, unknown>;
  try {
    const parsed: unknown = JSON.parse(raw);
    data = parsed && typeof parsed === 'object' ? (parsed as Record<string, unknown>) : {};
  } catch {
    return { ...DEFAULT_SETTINGS };
  }
  const pick = <T>(value: unknown, allowed: readonly T[], fallback: T): T =>
    allowed.includes(value as T) ? (value as T) : fallback;
  return {
    theme: pick(data.theme, ['dark', 'light', 'system'] as const, DEFAULT_SETTINGS.theme),
    language: pick(data.language, ['it', 'en', 'system'] as const, DEFAULT_SETTINGS.language),
    quality: pick(data.quality, ['auto', ...TIERS] as const, DEFAULT_SETTINGS.quality),
    motion: pick(data.motion, ['auto', 'full', 'reduced'] as const, DEFAULT_SETTINGS.motion),
    windowEffect:
      typeof data.windowEffect === 'boolean' ? data.windowEffect : DEFAULT_SETTINGS.windowEffect,
    onboardingDone:
      typeof data.onboardingDone === 'boolean'
        ? data.onboardingDone
        : DEFAULT_SETTINGS.onboardingDone,
    aiModel: typeof data.aiModel === 'string' ? data.aiModel.trim() : DEFAULT_SETTINGS.aiModel,
    aiTimeoutSecs: clampTimeout(data.aiTimeoutSecs),
    aiCommitModel:
      typeof data.aiCommitModel === 'string'
        ? data.aiCommitModel.trim()
        : DEFAULT_SETTINGS.aiCommitModel,
    aiAutoAnalyze:
      typeof data.aiAutoAnalyze === 'boolean' ? data.aiAutoAnalyze : DEFAULT_SETTINGS.aiAutoAnalyze,
    aiSkipPermissions:
      typeof data.aiSkipPermissions === 'boolean'
        ? data.aiSkipPermissions
        : DEFAULT_SETTINGS.aiSkipPermissions,
  };
}

type StorageLike = Pick<Storage, 'getItem' | 'setItem'>;

function defaultStorage(): StorageLike | null {
  try {
    return typeof localStorage === 'undefined' ? null : localStorage;
  } catch {
    return null;
  }
}

const prefersLight = new MediaQuery('(prefers-color-scheme: light)', false);

export class Settings {
  theme = $state<ThemePreference>(DEFAULT_SETTINGS.theme);
  language = $state<LanguagePreference>(DEFAULT_SETTINGS.language);
  quality = $state<Quality>(DEFAULT_SETTINGS.quality);
  motion = $state<MotionPreference>(DEFAULT_SETTINGS.motion);
  windowEffect = $state(DEFAULT_SETTINGS.windowEffect);
  onboardingDone = $state(DEFAULT_SETTINGS.onboardingDone);
  aiModel = $state(DEFAULT_SETTINGS.aiModel);
  aiTimeoutSecs = $state(DEFAULT_SETTINGS.aiTimeoutSecs);
  aiCommitModel = $state(DEFAULT_SETTINGS.aiCommitModel);
  aiAutoAnalyze = $state(DEFAULT_SETTINGS.aiAutoAnalyze);
  aiSkipPermissions = $state(DEFAULT_SETTINGS.aiSkipPermissions);

  #storage: StorageLike | null;

  constructor(storage: StorageLike | null = defaultStorage()) {
    this.#storage = storage;
    const data = parseSettings(storage?.getItem(SETTINGS_KEY) ?? null);
    this.theme = data.theme;
    this.language = data.language;
    this.quality = data.quality;
    this.motion = data.motion;
    this.windowEffect = data.windowEffect;
    this.onboardingDone = data.onboardingDone;
    this.aiModel = data.aiModel;
    this.aiTimeoutSecs = data.aiTimeoutSecs;
    this.aiCommitModel = data.aiCommitModel;
    this.aiAutoAnalyze = data.aiAutoAnalyze;
    this.aiSkipPermissions = data.aiSkipPermissions;
  }

  /** Tema effettivo (risolve "sistema"). */
  get effectiveTheme(): 'dark' | 'light' {
    if (this.theme === 'system') {
      return prefersLight.current ? 'light' : 'dark';
    }
    return this.theme;
  }

  /** Lingua effettiva (risolve "sistema"). */
  get effectiveLocale(): Locale {
    return this.language === 'system' ? systemLocale() : this.language;
  }

  /** Movimento ridotto: scelta esplicita o preferenza del sistema. */
  get reducedMotion(): boolean {
    if (this.motion === 'auto') {
      return prefersReducedMotion.current;
    }
    return this.motion === 'reduced';
  }

  snapshot(): SettingsData {
    return {
      theme: this.theme,
      language: this.language,
      quality: this.quality,
      motion: this.motion,
      windowEffect: this.windowEffect,
      onboardingDone: this.onboardingDone,
      aiModel: this.aiModel,
      aiTimeoutSecs: this.aiTimeoutSecs,
      aiCommitModel: this.aiCommitModel,
      aiAutoAnalyze: this.aiAutoAnalyze,
      aiSkipPermissions: this.aiSkipPermissions,
    };
  }

  update(patch: Partial<SettingsData>): void {
    Object.assign(this, patch);
    this.save();
  }

  save(): void {
    try {
      this.#storage?.setItem(SETTINGS_KEY, JSON.stringify(this.snapshot()));
    } catch {
      // Storage pieno o non disponibile: le preferenze restano valide per la sessione.
    }
  }
}

export const settings = new Settings();
