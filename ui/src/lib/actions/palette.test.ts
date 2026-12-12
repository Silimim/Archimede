import { describe, expect, it } from 'vitest';
import { filterCommands, normalize, score, type Command } from './palette';

const cmd = (id: string, title: string, extra: Partial<Command> = {}): Command => ({
  id,
  title,
  section: 'test',
  icon: 'search',
  enabled: true,
  run: () => {},
  ...extra,
});

describe('ricerca della palette', () => {
  it('ignora maiuscole e accenti', () => {
    expect(normalize('Qualità Effetti')).toBe('qualita effetti');
    expect(score('qualita', 'Qualità effetti')).not.toBeNull();
  });

  it('premia prefissi e inizi di parola rispetto alle sottosequenze', () => {
    const prefix = score('promo', 'promo-tool') ?? 0;
    const wordStart = score('tool', 'promo-tool') ?? 0;
    const inside = score('omo', 'promo-tool') ?? 0;
    const subsequence = score('pt', 'promo-tool') ?? 0;
    expect(prefix).toBeGreaterThan(wordStart);
    expect(wordStart).toBeGreaterThan(inside);
    expect(inside).toBeGreaterThan(subsequence);
    expect(subsequence).toBeGreaterThan(0);
  });

  it('ogni parola della query deve corrispondere', () => {
    expect(score('shop api', 'shop / api')).not.toBeNull();
    expect(score('shop zzz', 'shop / api')).toBeNull();
    expect(score('   ', 'qualsiasi')).toBe(0);
  });

  it('scarta le sottosequenze troppo sparse', () => {
    expect(
      score('stress', 'gesi-docenti-frontend GESI · master C:\\Projects\\GESI\\docenti'),
    ).toBeNull();
    expect(score('pt', 'promo-tool')).not.toBeNull();
  });

  it('ordina per punteggio, preferisce i comandi attivi e rispetta il limite', () => {
    const commands = [
      cmd('a', 'Apri nel file manager'),
      cmd('b', 'Build Docker', { enabled: false, keywords: 'immagine' }),
      cmd('c', 'Build e push', { subtitle: 'docker' }),
      cmd('d', 'Impostazioni'),
    ];
    expect(filterCommands(commands, '').map((c) => c.id)).toEqual(['a', 'b', 'c', 'd']);
    expect(filterCommands(commands, '', 2)).toHaveLength(2);
    expect(filterCommands(commands, 'build').map((c) => c.id)).toEqual(['c', 'b']);
    expect(filterCommands(commands, 'immagine').map((c) => c.id)).toEqual(['b']);
    expect(filterCommands(commands, 'xyz')).toEqual([]);
  });
});
