// Commit e push con il messaggio generato dall'AI (agy finto) su un remote locale.
import { spawnSync } from 'node:child_process';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';

import {
  browser,
  button,
  dialog,
  expect,
  fixture,
  menuItem,
  openDock,
  openMenu,
  waitForJob,
  ready,
} from '../helpers.mjs';

function remoteSubject(base) {
  const out = spawnSync('git', ['log', '-1', '--format=%s', 'main'], {
    cwd: join(base, 'remotes', 'web.git'),
    encoding: 'utf8',
  });
  return out.stdout.trim();
}

describe('Commit e push', () => {
  before(ready);

  it('committa le modifiche con il messaggio proposto dall’AI e le pubblica', async () => {
    const fx = fixture();
    writeFileSync(join(fx.workspace, 'negozio', 'web', 'README.md'), '# web\n\nNuova sezione.\n');

    const m = await openMenu('negozio');
    await menuItem(m, 'Commit e push').click();
    const push = dialog('Commit e push');
    await push.waitForDisplayed();
    // Su un progetto con più servizi il commit va attivato; il campo compare solo per il
    // servizio con modifiche.
    const commit = push.$('//label[contains(normalize-space(.), "Committa le modifiche")]/input');
    await commit.click();
    const message = push.$('textarea');
    await message.waitForDisplayed({ timeout: 20000 });
    await expect(push).toHaveText(expect.stringContaining('Messaggio del commit di web'));
    await expect(push).toHaveText(expect.stringContaining('README.md'));

    await (await button('Genera con AI', push)).click();
    await browser.waitUntil(
      async () => (await message.getValue()).startsWith('Aggiorna il README'),
      {
        timeout: 30000,
        timeoutMsg: 'il messaggio generato non è arrivato nel campo',
      },
    );
    await expect(push).toHaveText(expect.stringContaining('gemini-4-hydrogen-low'));

    const run = await button('Esegui su 1', push);
    await browser.waitUntil(async () => run.isEnabled(), {
      timeoutMsg: 'il preflight non ha abilitato la conferma',
    });
    await run.click();
    await push.waitForDisplayed({ reverse: true });

    await openDock();
    await waitForJob('Commit & push · negozio', 'Completato');
    expect(remoteSubject(fx.base)).toBe('Aggiorna il README');
  });
});
