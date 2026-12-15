// Changelog generato dalla storia git.
//
// Per ogni commit sulla linea principale (first-parent) tra il tag precedente e `--to`:
// le pull request unite diventano una voce con il loro titolo e i commit del branch come
// sotto-voci; i commit diretti restano voci semplici. Nessuna convenzione richiesta sui
// messaggi: si usa l'oggetto del commit così com'è.
//
//   node scripts/changelog.mjs [--version 1.0.0] [--from <ref>] [--to <ref>]
//                              [--repo owner/nome] [--out file]
//
// Senza --from si parte dal tag `v*` precedente raggiungibile da --to (o dall'inizio).
// Tutti i comandi git sono programma + argomenti.

import { spawnSync } from 'node:child_process';
import { writeFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';

function git(args) {
  const out = spawnSync('git', args, { encoding: 'utf8' });
  if (out.status !== 0) {
    throw new Error(`git ${args.join(' ')}: ${out.stderr.trim()}`);
  }
  return out.stdout;
}

function previousTag(to) {
  const out = spawnSync('git', ['describe', '--tags', '--abbrev=0', '--match', 'v*', `${to}^`], {
    encoding: 'utf8',
  });
  return out.status === 0 ? out.stdout.trim() : null;
}

const SEP = '\u001f';
const END = '\u001e';

/** Commit nel formato `hash, genitori, oggetto, corpo`. */
function commits(range, extra = []) {
  const raw = git(['log', ...extra, `--format=%H${SEP}%P${SEP}%s${SEP}%b${END}`, range]);
  return raw
    .split(END)
    .map((entry) => entry.trim())
    .filter(Boolean)
    .map((entry) => {
      const [hash, parents, subject, body] = entry.split(SEP);
      return { hash, parents: parents.split(' ').filter(Boolean), subject, body: body ?? '' };
    });
}

const MERGE_PR = /^Merge pull request #(\d+) from \S+$/;
const MERGE_ANY = /^Merge (pull request|branch|remote-tracking branch)\b/;

/** Voci del changelog (struttura, senza formattazione). */
export function entries(range) {
  const result = [];
  for (const c of commits(range, ['--first-parent'])) {
    const pr = MERGE_PR.exec(c.subject);
    const isMerge = c.parents.length > 1;
    if (isMerge) {
      const title = c.body
        .split('\n')
        .find((line) => line.trim() !== '')
        ?.trim();
      const children = commits(`${c.parents[0]}..${c.parents[1]}`, ['--no-merges', '--reverse'])
        .map((child) => child.subject)
        .filter((subject) => !MERGE_ANY.test(subject));
      result.push({
        title: title || c.subject.replace(MERGE_ANY, '').trim() || c.subject,
        pr: pr ? Number(pr[1]) : null,
        children,
      });
    } else if (!MERGE_ANY.test(c.subject)) {
      result.push({ title: c.subject, pr: null, children: [] });
    }
  }
  return result;
}

/** Markdown di una sezione del changelog. */
export function render({ version, date, items, repo }) {
  const lines = [`## ${version} — ${date}`, ''];
  if (items.length === 0) {
    lines.push('- Nessuna modifica.');
  }
  for (const item of items) {
    const link = item.pr
      ? repo
        ? ` ([#${item.pr}](https://github.com/${repo}/pull/${item.pr}))`
        : ` (#${item.pr})`
      : '';
    lines.push(`- ${item.title}${link}`);
    for (const child of item.children) {
      lines.push(`  - ${child}`);
    }
  }
  return `${lines.join('\n')}\n`;
}

function parseArgs(argv) {
  const args = {};
  for (let i = 0; i < argv.length; i += 2) {
    const key = argv[i]?.replace(/^--/, '');
    if (!key || argv[i + 1] === undefined) {
      throw new Error(`argomento non valido: ${argv[i]}`);
    }
    args[key] = argv[i + 1];
  }
  return args;
}

if (process.argv[1] && pathToFileURL(process.argv[1]).href === import.meta.url) {
  const args = parseArgs(process.argv.slice(2));
  const to = args.to ?? 'HEAD';
  const from = args.from ?? previousTag(to);
  const range = from ? `${from}..${to}` : to;
  const version = args.version ?? 'Non rilasciato';
  const date = new Date().toISOString().slice(0, 10);
  const markdown = render({ version, date, items: entries(range), repo: args.repo });
  if (args.out) {
    writeFileSync(args.out, markdown);
  } else {
    process.stdout.write(markdown);
  }
}
