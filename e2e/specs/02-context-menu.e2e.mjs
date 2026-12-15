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
    await expect($(`#${reasonId}`)).toHaveText(expect.stringContaining('editor'));
    await browser.keys('Escape');
    await m.waitForDisplayed({ reverse: true });
  });

  it('si apre da tastiera (Maiusc+F10) e si naviga con le frecce', async () => {
    const target = bubble('negozio');
    await target.click();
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
    await input.setValue('Diario');
    await (await button('Conferma', rename)).click();
    await rename.waitForDisplayed({ reverse: true });
    await expect(bubble('Diario')).toBeDisplayed();

    m = await openMenu('Diario');
    await menuItem(m, 'Rinomina…').click();
    await rename.waitForDisplayed();
    await rename.$('input').clearValue();
    await (await button('Conferma', rename)).click();
    await expect(bubble('blog')).toBeDisplayed();
  });
});
