import { describe, expect, it } from 'vitest';
import { DEFAULT_SETTINGS, parseSettings, Settings, SETTINGS_KEY } from './settings.svelte';

function memoryStorage(initial: Record<string, string> = {}) {
  const data = new Map(Object.entries(initial));
  return {
    data,
    getItem: (k: string) => data.get(k) ?? null,
    setItem: (k: string, v: string) => void data.set(k, v),
  };
}

describe('impostazioni', () => {
  it('valori assenti, illeggibili o sconosciuti tornano ai default', () => {
    expect(parseSettings(null)).toEqual(DEFAULT_SETTINGS);
    expect(parseSettings('{rotto')).toEqual(DEFAULT_SETTINGS);
    expect(parseSettings('42')).toEqual(DEFAULT_SETTINGS);
    expect(
      parseSettings(
        JSON.stringify({ theme: 'viola', language: 'fr', quality: 'ultra', windowEffect: 'sì' }),
      ),
    ).toEqual(DEFAULT_SETTINGS);
  });

  it('il tema predefinito è scuro e la qualità automatica', () => {
    expect(DEFAULT_SETTINGS.theme).toBe('dark');
    expect(DEFAULT_SETTINGS.quality).toBe('auto');
  });

  it('la lingua predefinita è l’italiano', () => {
    expect(DEFAULT_SETTINGS.language).toBe('it');
    expect(new Settings(null).effectiveLocale).toBe('it');
    const s = new Settings(null);
    s.language = 'en';
    expect(s.effectiveLocale).toBe('en');
  });

  it('mantiene i valori validi', () => {
    const raw = JSON.stringify({
      theme: 'light',
      language: 'en',
      quality: 'bilanciato',
      motion: 'reduced',
      windowEffect: false,
      onboardingDone: true,
      aiModel: ' gemini-4-hydrogen-high ',
      aiTimeoutSecs: 900,
      aiCommitModel: ' gemini-helium-low ',
      aiAutoAnalyze: true,
      aiSkipPermissions: true,
    });
    expect(parseSettings(raw)).toEqual({
      theme: 'light',
      language: 'en',
      quality: 'bilanciato',
      motion: 'reduced',
      windowEffect: false,
      onboardingDone: true,
      aiModel: 'gemini-4-hydrogen-high',
      aiTimeoutSecs: 900,
      aiCommitModel: 'gemini-helium-low',
      aiAutoAnalyze: true,
      aiSkipPermissions: true,
    });
  });

  it('AI: analisi automatica e permessi avanzati spenti di default, timeout nei limiti', () => {
    expect(DEFAULT_SETTINGS.aiAutoAnalyze).toBe(false);
    expect(DEFAULT_SETTINGS.aiSkipPermissions).toBe(false);
    expect(DEFAULT_SETTINGS.aiModel).toBe('');
    // Messaggi di commit: in automatico il modello più leggero.
    expect(DEFAULT_SETTINGS.aiCommitModel).toBe('');
    expect(parseSettings(JSON.stringify({ aiTimeoutSecs: 5 })).aiTimeoutSecs).toBe(30);
    expect(parseSettings(JSON.stringify({ aiTimeoutSecs: 99999 })).aiTimeoutSecs).toBe(3600);
    expect(parseSettings(JSON.stringify({ aiTimeoutSecs: 'x' })).aiTimeoutSecs).toBe(600);
    expect(parseSettings(JSON.stringify({ aiAutoAnalyze: 'si' })).aiAutoAnalyze).toBe(false);
  });

  it('legge dallo storage e salva a ogni modifica', () => {
    const storage = memoryStorage({ [SETTINGS_KEY]: JSON.stringify({ theme: 'light' }) });
    const s = new Settings(storage);
    expect(s.theme).toBe('light');
    expect(s.effectiveTheme).toBe('light');
    s.update({ quality: 'prestazioni', motion: 'reduced' });
    expect(s.reducedMotion).toBe(true);
    expect(JSON.parse(storage.data.get(SETTINGS_KEY) ?? '{}')).toMatchObject({
      theme: 'light',
      quality: 'prestazioni',
      motion: 'reduced',
    });
    expect(new Settings(storage).quality).toBe('prestazioni');
  });

  it('funziona anche senza storage o con storage pieno', () => {
    const s = new Settings(null);
    s.update({ theme: 'light' });
    expect(s.theme).toBe('light');
    const full = {
      getItem: () => null,
      setItem: () => {
        throw new Error('QuotaExceededError');
      },
    };
    expect(() => new Settings(full).update({ theme: 'dark' })).not.toThrow();
  });
});
