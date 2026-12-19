// Menu contestuale (§6.2): mouse e tastiera, voci disabilitate con motivo, un'azione.
import {
  $,
  browser,
  bubble,
  button,
  dialog,
  expect,
  menu,
  menuItem,
  openMenu,
  ready,
} from '../helpers.mjs';

describe('Menu contestuale', () => {
  before(ready);

  it('si apre con il tasto destro e mostra le azioni del progetto', async () => {
    const m = await openMenu('negozio');
    for (const label of [
      'Cambia branch…',
      'Fetch / Pull',
      'Rinomina…',
      'Escludi dalla scansione…',
    ]) {
      await expect(menuItem(m, label)).toExist();
    }
    // Voce non disponibile: disabilitata, con il motivo leggibile dalle tecnologie assistive.
    const editor = menuItem(m, 'Apri nell’editor');
    await expect(editor).toHaveAttribute('aria-disabled', 'true');
    const reasonId = await editor.getAttribute('aria-describedby');
    // L'id può iniziare con una cifra: niente selettore `#id`. Il motivo è solo per le
    // tecnologie assistive (`sr-only`): WebKitWebDriver non lo conta come testo visibile,
    // quindi si legge il DOM.
    const reason = $(`[id="${reasonId}"]`);
    await expect(reason).toExist();
    expect(await reason.getProperty('textContent')).toContain('editor');
    await browser.keys('Escape');
    await m.waitForDisplayed({ reverse: true });
  });

  it('si apre da tastiera (Maiusc+F10) e si naviga con le frecce', async () => {
    // Solo il focus, come con Tab: un clic entrerebbe nel progetto (ha due servizi) e la
    // bolla di «blog» non sarebbe più a schermo per il test successivo.
    const target = await bubble('negozio');
    await browser.execute((el) => el.focus(), target);
    await browser.keys(['Shift', 'F10']);
    const m = menu('negozio');
    await m.waitForDisplayed();
    await browser.keys('ArrowDown');
    const focused = await browser.execute(() => document.activeElement?.getAttribute('role'));
    expect(focused).toBe('menuitem');
    await browser.keys('Escape');
    await m.waitForDisplayed({ reverse: true });
    // Il focus torna alla bolla.
    const back = await browser.execute(() => document.activeElement?.classList.contains('bubble'));
    expect(back).toBe(true);
  });

  it('Rinomina cambia il nome e lo si può riportare a quello automatico', async () => {
    let m = await openMenu('blog');
    await menuItem(m, 'Rinomina…').click();
    const rename = dialog('Nuovo nome');
    await rename.waitForDisplayed();
    const input = rename.$('input');
    // Minuscolo: con WebKitWebDriver sotto xvfb le maiuscole arrivano senza Maiusc.
    await input.setValue('diario');
    await (await button('Conferma', rename)).click();
    await rename.waitForDisplayed({ reverse: true });
    await expect(bubble('diario')).toBeDisplayed();

    m = await openMenu('diario');
    await menuItem(m, 'Rinomina…').click();
    await rename.waitForDisplayed();
    // Svuotato da tastiera: clearValue non genera l'evento input e il valore legato da
    // Svelte resterebbe «diario».
    await rename.$('input').click();
    await browser.keys(['Control', 'a']);
    await browser.keys('Backspace');
    await expect(rename.$('input')).toHaveValue('');
    await (await button('Conferma', rename)).click();
    await rename.waitForDisplayed({ reverse: true });
    await expect(bubble('blog')).toBeDisplayed();
  });
});
