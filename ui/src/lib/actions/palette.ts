/**
 * Command palette (`Ctrl+K`, §6.1): ogni azione del menu contestuale è anche un comando
 * testuale, più la navigazione verso qualsiasi nodo e i comandi generali.
 */
import type { IconName } from '../glass/icons';

export interface Command {
  id: string;
  title: string;
  /** Riga secondaria (percorso, motivo di disabilitazione…). */
  subtitle?: string;
  section: string;
  icon: IconName;
  /** Parole aggiuntive per la ricerca. */
  keywords?: string;
  enabled: boolean;
  reason?: string;
  shortcut?: string;
  run: () => void;
}

/** Normalizza per la ricerca: minuscole, senza accenti. */
export function normalize(text: string): string {
  return text
    .normalize('NFD')
    .replace(/\p{Diacritic}/gu, '')
    .toLowerCase();
}

/**
 * Punteggio di corrispondenza (più alto = migliore), `null` se non corrisponde. Premia
 * prefissi, inizi di parola e lettere consecutive; ogni parola della query deve trovarsi.
 */
export function score(query: string, text: string): number | null {
  const q = normalize(query).trim();
  if (q === '') {
    return 0;
  }
  const hay = normalize(text);
  let total = 0;
  for (const word of q.split(/\s+/)) {
    const s = wordScore(word, hay);
    if (s === null) {
      return null;
    }
    total += s;
  }
  return total;
}

function wordScore(word: string, hay: string): number | null {
  const direct = hay.indexOf(word);
  if (direct >= 0) {
    const atWordStart = direct === 0 || /[\s\-_/.:\\]/.test(hay[direct - 1] ?? '');
    return 100 + word.length * 4 + (direct === 0 ? 40 : atWordStart ? 20 : 0) - direct * 0.1;
  }
  // Sottosequenza (es. "pt" → "promo-tool").
  let pos = -1;
  let gaps = 0;
  for (const ch of word) {
    const next = hay.indexOf(ch, pos + 1);
    if (next < 0) {
      return null;
    }
    gaps += pos < 0 ? 0 : next - pos - 1;
    pos = next;
  }
  // Lettere troppo sparse (es. "stress" dentro un percorso lungo) non sono una corrispondenza.
  if (gaps > Math.max(8, word.length * 2)) {
    return null;
  }
  return Math.max(1, 40 - gaps);
}

/** Comandi che corrispondono alla query, i migliori prima (a parità, ordine originale). */
export function filterCommands(commands: readonly Command[], query: string, limit = 60): Command[] {
  if (query.trim() === '') {
    return commands.slice(0, limit);
  }
  return commands
    .map((c, index) => {
      const s = score(query, `${c.title} ${c.subtitle ?? ''} ${c.keywords ?? ''}`);
      return { c, index, s: s === null ? null : s + (c.enabled ? 5 : 0) };
    })
    .filter((x): x is { c: Command; index: number; s: number } => x.s !== null)
    .sort((a, b) => b.s - a.s || a.index - b.index)
    .slice(0, limit)
    .map((x) => x.c);
}
