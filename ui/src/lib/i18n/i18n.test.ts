import { afterEach, describe, expect, it } from 'vitest';
import { en } from './en';
import { getLocale, list, setLocale, systemLocale, t, tn } from './index';
import { it as itCatalog } from './it';

afterEach(() => setLocale('it'));

describe('i18n', () => {
  it('interpola i parametri e lascia intatti quelli mancanti', () => {
    expect(t('count.errors_other', { count: 3 })).toBe('3 errori');
    expect(t('count.errors_other')).toBe('{count} errori');
  });

  it('sceglie singolare e plurale', () => {
    expect(tn('count.errors', 1)).toBe('1 errore');
    expect(tn('count.errors', 0)).toBe('0 errori');
    expect(tn('count.errors', 2)).toBe('2 errori');
  });

  it('l’inglese è completo e conserva i parametri', () => {
    const keys = Object.keys(itCatalog) as (keyof typeof itCatalog)[];
    expect(Object.keys(en).sort()).toEqual([...keys].sort());
    const params = (text: string) => [...text.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort();
    for (const key of keys) {
      expect(en[key].trim(), key).not.toBe('');
      expect(params(en[key]), key).toEqual(params(itCatalog[key]));
    }
  });

  it('cambia lingua per testi, plurali ed elenchi', () => {
    setLocale('en');
    expect(getLocale()).toBe('en');
    expect(t('common.cancel')).toBe('Cancel');
    expect(tn('count.errors', 1)).toBe('1 error');
    expect(tn('count.errors', 3)).toBe('3 errors');
    expect(list(['git', 'docker', 'gh'])).toBe('git, docker, and gh');
    setLocale('it');
    expect(t('common.cancel')).toBe('Annulla');
  });

  it('la lingua di sistema è italiano solo se il sistema è in italiano', () => {
    expect(systemLocale(['it-IT', 'en-US'])).toBe('it');
    expect(systemLocale(['it'])).toBe('it');
    expect(systemLocale(['en-GB', 'it-IT'])).toBe('en');
    expect(systemLocale(['de-DE'])).toBe('en');
    expect(systemLocale([])).toBe('it');
  });

  it('formatta gli elenchi nella lingua corrente', () => {
    expect(list(['git', 'docker', 'gh'])).toBe('git, docker e gh');
  });
});
