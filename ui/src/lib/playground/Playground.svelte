<script lang="ts">
  /**
   * Playground interno del design system (solo in sviluppo: `#/playground` o dalla
   * palette). Mostra token, componenti e stati in tutti i temi e tier.
   */
  import type { Health, HealthCounts } from '../bindings';
  import Bubble from '../canvas/Bubble.svelte';
  import { bubbleRadius, monogram, type SceneNode } from '../canvas/scene';
  import { summary } from '../demo';
  import Button from '../glass/Button.svelte';
  import Dialog from '../glass/Dialog.svelte';
  import GlassPanel from '../glass/GlassPanel.svelte';
  import HealthRing from '../glass/HealthRing.svelte';
  import Menu, { type MenuItem } from '../glass/Menu.svelte';
  import StateBadge from '../glass/StateBadge.svelte';
  import { tooltip } from '../glass/tooltip.svelte';
  import { glass } from '../glass/runtime.svelte';
  import { TIERS, type Quality } from '../glass/tier';
  import { t, type MessageKey } from '../i18n';
  import { settings } from '../stores/settings.svelte';
  import { ui } from '../stores/ui.svelte';
  import Toasts from '../components/Toasts.svelte';
  import { ICONS, type IconName } from '../glass/icons';
  import Icon from '../glass/Icon.svelte';

  const STATES: Health[] = ['idle', 'running', 'warning', 'error', 'analyzing', 'unknown'];
  const QUALITIES: Quality[] = ['auto', ...TIERS];
  const TOKENS = [
    '--state-ok',
    '--state-run',
    '--state-warn',
    '--state-err',
    '--state-ai',
    '--state-unknown',
    '--accent',
    '--text',
    '--text-muted',
    '--text-faint',
    '--bg-base',
    '--bg-elevated',
  ];

  function node(name: string, kind: SceneNode['kind'], counts: Partial<HealthCounts>): SceneNode {
    const n = Object.values(counts).reduce((a, b) => a + (b ?? 0), 0);
    return {
      id: `pg:${name}`,
      kind,
      name,
      monogram: monogram(name),
      subtitle: kind === 'service' ? 'main' : `${n} servizi`,
      health: summary(counts),
      serviceCount: n,
      radius: bubbleRadius(kind, n),
      color: null,
      enterable: kind !== 'service',
    };
  }

  const bubbles: SceneNode[] = [
    node('blog', 'project', { idle: 1 }),
    node('shop', 'project', { idle: 3, error: 2, warning: 1, running: 1 }),
    node('kiwi-crud', 'service', { running: 1 }),
    node('promo-tool', 'project', { warning: 2 }),
    node('ai-lab', 'project', { analyzing: 1, idle: 2 }),
    node('nuovo', 'service', { unknown: 1 }),
    node('Clienti', 'group', { idle: 9, warning: 2, error: 1 }),
  ];

  const ringSamples: Partial<HealthCounts>[] = [
    { idle: 1 },
    { idle: 5, error: 2 },
    { idle: 2, warning: 2, error: 1, running: 1, analyzing: 1 },
    { unknown: 3 },
  ];

  let dialogOpen = $state(false);
  let menuAt = $state<{ x: number; y: number } | null>(null);
  const menuItems: MenuItem[] = [
    {
      id: 'rename',
      label: 'Rinomina…',
      icon: 'pencil',
      enabled: true,
      shortcut: 'F2',
      section: 'a',
    },
    { id: 'move', label: 'Sposta…', icon: 'move', enabled: true, section: 'a' },
    {
      id: 'build',
      label: 'Docker build',
      icon: 'build',
      enabled: false,
      reason: 'Docker non è avviato',
      section: 'b',
    },
    {
      id: 'exclude',
      label: 'Escludi…',
      icon: 'eyeOff',
      enabled: true,
      destructive: true,
      section: 'c',
    },
  ];
</script>

<div class="playground">
  <GlassPanel live tag="header" class="pg-head">
    <h1>{t('playground.title')}</h1>
    <div class="spacer"></div>
    <div class="seg" role="group" aria-label={t('settings.theme')}>
      {#each ['dark', 'light'] as const as theme (theme)}
        <Button
          size="sm"
          pressed={settings.effectiveTheme === theme}
          onclick={() => settings.update({ theme })}
        >
          {t(`settings.theme.${theme}` as MessageKey)}
        </Button>
      {/each}
    </div>
    <div class="seg" role="group" aria-label={t('settings.quality')}>
      {#each QUALITIES as quality (quality)}
        <Button
          size="sm"
          pressed={settings.quality === quality}
          onclick={() => settings.update({ quality })}
        >
          {t(`tier.${quality}` as MessageKey)}
        </Button>
      {/each}
    </div>
    <Button size="sm" icon="chevronLeft" onclick={() => (location.hash = '')}>
      {t('playground.back')}
    </Button>
  </GlassPanel>

  <p class="note">
    {t('playground.tierNow', { tier: t(`tier.${glass.decision.tier}` as MessageKey) })}
    · {t('fps.live')}: {glass.liveSurfaces}/4
  </p>

  <section>
    <h2>{t('playground.colors')}</h2>
    <div class="swatches">
      {#each TOKENS as token (token)}
        <div class="swatch">
          <span class="chip" style:background="var({token})"></span>
          <code>{token}</code>
        </div>
      {/each}
    </div>
  </section>

  <section>
    <h2>{t('playground.type')}</h2>
    <p class="t3xl">Costellazione dei servizi</p>
    <p class="t2xl">Shop · 7 servizi</p>
    <p class="txl">Inspector — titolo</p>
    <p class="tlg">Testo grande per le descrizioni brevi.</p>
    <p class="tmd">Testo dell'interfaccia (14 px): branch, stato, azioni.</p>
    <p class="tsm">Testo secondario (12,5 px) e metadati.</p>
    <p class="mono">git switch --no-guess -- feature/login · Dockerfile:14</p>
  </section>

  <section>
    <h2>{t('playground.buttons')}</h2>
    <div class="row">
      <Button variant="primary" icon="rocket">Primario</Button>
      <Button icon="refresh">Secondario</Button>
      <Button variant="ghost" icon="settings">Fantasma</Button>
      <Button variant="danger" icon="trash">Distruttivo</Button>
      <Button disabled icon="build">Disabilitato</Button>
      <Button loading>In corso</Button>
      <Button icon="search" iconOnly>Cerca</Button>
      <Button size="sm" icon="plus">Piccolo</Button>
    </div>
  </section>

  <section>
    <h2>{t('playground.states')}</h2>
    <div class="row">
      {#each STATES as state (state)}
        <StateBadge {state} />
      {/each}
    </div>
    <div class="row">
      <StateBadge state="error" count={2} compact />
      <StateBadge state="warning" count={3} compact />
      <StateBadge state="running" compact />
      <StateBadge state="analyzing" compact />
    </div>
    <div class="row">
      {#each ringSamples as counts, i (i)}
        <div class="ring-sample">
          <HealthRing
            counts={summary(counts).counts}
            size={72}
            running={(counts.running ?? 0) > 0}
          />
        </div>
      {/each}
    </div>
  </section>

  <section>
    <h2>{t('playground.bubbles')}</h2>
    <div class="bubbles">
      {#each bubbles as b, i (b.id)}
        <div class="cell" style:width="{b.radius * 2}px" style:height="{b.radius * 2 + 44}px">
          <Bubble node={b} index={i} selected={i === 1} tabbable />
        </div>
      {/each}
    </div>
  </section>

  <section>
    <h2>{t('playground.surfaces')}</h2>
    <div class="row surfaces">
      <GlassPanel live class="sample">
        <strong>Live</strong><span>backdrop-filter (tier Alto)</span>
      </GlassPanel>
      <GlassPanel class="sample">
        <strong>Finto vetro</strong><span>texture pre-sfocata</span>
      </GlassPanel>
      <div class="sample flat"><strong>Piatta</strong><span>tier Prestazioni</span></div>
    </div>
  </section>

  <section>
    <h2>{t('playground.overlays')}</h2>
    <div class="row">
      <Button onclick={() => (dialogOpen = true)}>Dialog</Button>
      <Button
        aria-haspopup="menu"
        onclick={(e) => {
          const r = e.currentTarget.getBoundingClientRect();
          menuAt = { x: r.left, y: r.bottom + 6 };
        }}
      >
        Menu
      </Button>
      <button
        type="button"
        use:tooltip={'Tooltip: testo di aiuto o motivo di una disabilitazione'}
        class="tip"
      >
        Tooltip
      </button>
      <Button onclick={() => ui.notify('Operazione completata', 'success')}>Avviso</Button>
      <Button
        onclick={() => ui.notify('Push rifiutato', 'error', 'DOCKER_PUSH_DENIED: accesso negato')}
      >
        Avviso di errore
      </Button>
    </div>
    <div class="row">
      <label class="field">Campo <input placeholder="Nome del progetto" /></label>
      <label class="field">
        Selezione <select><option>Clienti</option><option>Side projects</option></select>
      </label>
      <label class="check"><input type="checkbox" checked /> Opzione</label>
    </div>
  </section>

  <section>
    <h2>{t('playground.icons')}</h2>
    <div class="icons">
      {#each Object.keys(ICONS) as name (name)}
        <span class="icon-cell" use:tooltip={name}><Icon name={name as IconName} size={20} /></span>
      {/each}
    </div>
  </section>
</div>

<Dialog
  bind:open={dialogOpen}
  title="Cambia branch — Shop"
  description="7 servizi · anteprima delle operazioni"
>
  <p>Contenuto del dialog di anteprima: controlli preliminari, elenco dei servizi coinvolti.</p>
  {#snippet footer()}
    <Button onclick={() => (dialogOpen = false)}>{t('common.cancel')}</Button>
    <Button variant="primary" onclick={() => (dialogOpen = false)}>{t('common.confirm')}</Button>
  {/snippet}
</Dialog>
{#if menuAt}
  <Menu
    items={menuItems}
    x={menuAt.x}
    y={menuAt.y}
    label="Menu di prova"
    onselect={() => (menuAt = null)}
    onclose={() => (menuAt = null)}
  />
{/if}
<Toasts />

<style>
  .playground {
    position: fixed;
    inset: 0;
    overflow-y: auto;
    padding: 84px 32px 48px;
  }

  .playground :global(.pg-head) {
    position: fixed;
    top: 10px;
    left: 10px;
    right: 10px;
    z-index: var(--z-chrome);
    display: flex;
    align-items: center;
    gap: var(--space-3);
    height: 56px;
    padding: 0 var(--space-4);
    border-radius: 16px;
  }

  h1 {
    margin: 0;
    font-size: var(--text-lg);
  }

  h2 {
    margin: 0 0 var(--space-3);
    font-size: var(--text-sm);
    font-weight: var(--weight-semibold);
    letter-spacing: var(--tracking-caps);
    text-transform: uppercase;
    color: var(--text-faint);
  }

  .spacer {
    flex: 1;
  }

  .seg {
    display: flex;
    gap: 4px;
  }

  .note {
    color: var(--text-muted);
    font-size: var(--text-sm);
  }

  section {
    margin-bottom: var(--space-6);
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-3);
    margin-bottom: var(--space-3);
  }

  .swatches {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(170px, 1fr));
    gap: var(--space-2);
  }

  .swatch {
    display: flex;
    align-items: center;
    gap: 8px;
    font-size: var(--text-xs);
  }

  .chip {
    width: 28px;
    height: 28px;
    border-radius: 8px;
    border: 1px solid var(--line-strong);
  }

  .t3xl {
    font-size: var(--text-3xl);
    font-weight: var(--weight-bold);
    letter-spacing: -0.02em;
    margin: 0;
  }

  .t2xl {
    font-size: var(--text-2xl);
    font-weight: var(--weight-semibold);
    margin: 0;
  }

  .txl {
    font-size: var(--text-xl);
    font-weight: var(--weight-semibold);
    margin: 0;
  }

  .tlg {
    font-size: var(--text-lg);
    margin: 0;
  }

  .tmd {
    font-size: var(--text-md);
    margin: 0;
  }

  .tsm {
    font-size: var(--text-sm);
    color: var(--text-muted);
    margin: 0;
  }

  .ring-sample {
    position: relative;
    width: 72px;
    height: 72px;
  }

  .bubbles {
    display: flex;
    flex-wrap: wrap;
    align-items: flex-end;
    gap: 48px;
    padding: 24px;
  }

  .cell {
    position: relative;
  }

  .surfaces :global(.sample),
  .sample {
    display: grid;
    gap: 4px;
    width: 240px;
    padding: var(--space-5);
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  .surfaces :global(strong) {
    color: var(--text);
    font-size: var(--text-md);
  }

  .flat {
    border-radius: var(--radius-panel);
    background: var(--glass-flat);
  }

  .tip {
    background: none;
    cursor: help;
    padding: 6px 10px;
    border: 1px dashed var(--line-strong);
    border-radius: 8px;
  }

  .field {
    display: grid;
    gap: 4px;
    font-size: var(--text-sm);
    color: var(--text-muted);
  }

  .field input,
  .field select {
    height: 34px;
    padding: 0 10px;
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-control);
    background: var(--field);
  }

  .check {
    display: flex;
    gap: 6px;
    align-items: center;
  }

  .icons {
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
  }

  .icon-cell {
    display: grid;
    place-items: center;
    width: 40px;
    height: 40px;
    border-radius: 10px;
    background: var(--hover);
  }
</style>
