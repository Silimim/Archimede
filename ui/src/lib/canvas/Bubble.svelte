<script lang="ts">
  import type { Action } from 'svelte/action';
  import type { CiState } from '../bindings';
  import { CI_META, ciActive, ciText } from '../github';
  import Icon from '../glass/Icon.svelte';
  import HealthRing from '../glass/HealthRing.svelte';
  import StateBadge from '../glass/StateBadge.svelte';
  import { healthDescription } from '../glass/health';
  import { t } from '../i18n';
  import type { SceneNode } from './scene';

  let {
    node,
    core = false,
    selected = false,
    tabbable = false,
    index = 0,
    place,
    ci = null,
  }: {
    node: SceneNode;
    /** Bolla al centro del livello (il nodo in cui si è entrati). */
    core?: boolean;
    selected?: boolean;
    /** Tabindex "roving": una sola bolla per livello è raggiungibile con Tab. */
    tabbable?: boolean;
    /** Indice per variare il galleggiamento tra le bolle. */
    index?: number;
    /** Registra l'elemento per il posizionamento imperativo (transform). */
    place?: Action<HTMLElement, string>;
    /** Stato della CI di GitHub (solo servizi con run sul branch). */
    ci?: CiState | null;
  } = $props();

  const size = $derived(node.radius * 2);
  const health = $derived(node.health);
  const state = $derived(health.state);
  const counts = $derived(health.counts);
  const badge = $derived.by(() => {
    // Il badge conta gli errori aperti (§8.7); senza, i servizi in errore.
    if (counts.error > 0 || health.openErrors > 0) {
      return { state: 'error' as const, count: health.openErrors || counts.error };
    }
    if (counts.analyzing > 0) return { state: 'analyzing' as const, count: undefined };
    if (counts.running > 0) return { state: 'running' as const, count: undefined };
    if (counts.warning > 0 || state === 'warning') {
      return { state: 'warning' as const, count: counts.warning > 1 ? counts.warning : undefined };
    }
    return null;
  });

  const kindLabel = $derived(t(`kind.${node.kind}`));
  const aria = $derived(
    [
      node.name,
      kindLabel,
      node.kind !== 'service'
        ? node.subtitle
        : node.subtitle && t('bubble.branch', { branch: node.subtitle }),
      t('bubble.state', { state: healthDescription(health) }),
      ci ? t('bubble.ci', { state: ciText(ci) }) : '',
      core ? '' : node.enterable ? t('bubble.hintEnter') : t('bubble.hintSelect'),
    ]
      .filter(Boolean)
      .join('. '),
  );

  // Galleggiamento: tre varianti e durate diverse, così le bolle non si muovono all'unisono.
  const floatVariant = $derived(`float-${index % 3}`);
  const floatDur = $derived(`${7 + ((index * 1.7) % 5)}s`);
  const floatDelay = $derived(`${-((index * 2.3) % 7)}s`);

  const noop: Action<HTMLElement, string> = () => {};
  const placeAction = $derived(place ?? noop);
</script>

<div
  class="slot"
  data-node-id={node.id}
  use:placeAction={node.id}
  style:width="{size}px"
  style:height="{size}px"
>
  <div
    class="float {floatVariant}"
    class:still={core}
    style:animation-duration={floatDur}
    style:animation-delay={floatDelay}
  >
    <button
      type="button"
      class="bubble {state} {node.kind}"
      class:core
      class:selected
      data-node-id={node.id}
      tabindex={tabbable ? 0 : -1}
      aria-label={aria}
      aria-haspopup="menu"
      aria-current={selected ? 'true' : undefined}
      style:--tint={node.color}
    >
      {#if state === 'error'}<span class="glow" aria-hidden="true"></span>{/if}
      <span class="sphere" aria-hidden="true"></span>
      <span class="ring-wrap" aria-hidden="true">
        <HealthRing {counts} {size} stroke={core ? 4 : 3} running={counts.running > 0} />
      </span>
      <span class="mono" aria-hidden="true" style:font-size="{Math.round(node.radius * 0.52)}px">
        {node.monogram}
      </span>
      {#if badge}
        <span class="badge" aria-hidden="true">
          <StateBadge state={badge.state} count={badge.count} compact />
        </span>
      {/if}
      {#if ci}
        <span
          class="ci"
          class:active={ciActive(ci)}
          aria-hidden="true"
          style:--c={CI_META[ci].color}
        >
          <Icon name={CI_META[ci].icon} size={12} />
        </span>
      {/if}
    </button>
    <span class="caption" aria-hidden="true">
      <span class="name">{node.name}</span>
      {#if node.subtitle}<span class="sub">{node.subtitle}</span>{/if}
    </span>
  </div>
</div>

<style>
  .slot {
    position: absolute;
    left: 0;
    top: 0;
    contain: layout style;
  }

  .float {
    position: absolute;
    inset: 0;
    animation-name: none;
    animation-timing-function: ease-in-out;
    animation-iteration-count: infinite;
    animation-direction: alternate;
  }

  :global(:root[data-motion='full']:not([data-tier='prestazioni'])) .float.float-0:not(.still) {
    animation-name: float-a;
  }
  :global(:root[data-motion='full']:not([data-tier='prestazioni'])) .float.float-1:not(.still) {
    animation-name: float-b;
  }
  :global(:root[data-motion='full']:not([data-tier='prestazioni'])) .float.float-2:not(.still) {
    animation-name: float-c;
  }

  /* A riposo (nessuna interazione da un po', finestra non attiva) si ferma tutto: CPU ~0%. */
  :global(:root[data-idle='true']) .float {
    animation-play-state: paused;
  }

  @keyframes float-a {
    to {
      transform: translate(3px, -5px);
    }
  }
  @keyframes float-b {
    to {
      transform: translate(-4px, 3px);
    }
  }
  @keyframes float-c {
    to {
      transform: translate(2px, 5px);
    }
  }

  .bubble {
    position: absolute;
    inset: 0;
    display: grid;
    place-items: center;
    padding: 0;
    border: none;
    border-radius: var(--radius-bubble);
    background: none;
    cursor: pointer;
    transition: transform var(--dur-med) var(--ease-spring);
  }

  .bubble:hover {
    transform: scale(1.045);
  }

  .bubble:active {
    transform: scale(0.97);
  }

  .bubble.core {
    cursor: default;
  }

  .bubble.core:hover {
    transform: none;
  }

  /* Finto vetro: texture sfocata dell'aurora allineata alla posizione (--fg-x/--fg-y). */
  .sphere {
    position: absolute;
    inset: 0;
    border-radius: inherit;
    background-image:
      radial-gradient(ellipse 34% 22% at 36% 22%, var(--bubble-highlight), transparent 72%),
      radial-gradient(circle at 66% 78%, transparent 45%, var(--bubble-shade) 100%),
      linear-gradient(
        color-mix(in oklch, var(--tint, transparent) 22%, var(--bubble-tint)),
        color-mix(in oklch, var(--tint, transparent) 22%, var(--bubble-tint))
      ),
      var(--aurora-blur-img);
    background-size:
      auto,
      auto,
      auto,
      calc(var(--vw) / var(--cam-k, 1)) calc(var(--vh) / var(--cam-k, 1));
    background-position:
      0 0,
      0 0,
      0 0,
      calc(var(--fg-x, 0px) * -1) calc(var(--fg-y, 0px) * -1);
    background-repeat: no-repeat;
    box-shadow:
      inset 0 1px 1.5px var(--bubble-rim),
      inset 0 -10px 22px -12px var(--bubble-shade),
      0 22px 44px -22px rgb(0 0 0 / 0.6);
  }

  :global(:root[data-tier='prestazioni']) .sphere {
    background: var(--glass-flat);
    box-shadow: inset 0 0 0 1px var(--line-strong);
  }

  .glow {
    position: absolute;
    inset: -18px;
    border-radius: 50%;
    background: radial-gradient(closest-side, var(--state-err-glow), transparent);
  }

  :global(:root[data-tier='prestazioni']) .glow {
    display: none;
  }

  .ring-wrap {
    position: absolute;
    inset: 0;
  }

  .analyzing .ring-wrap {
    animation: pulse 2.6s ease-in-out infinite;
  }

  @keyframes pulse {
    50% {
      opacity: 0.45;
    }
  }

  .mono {
    position: relative;
    font-weight: var(--weight-semibold);
    letter-spacing: -0.02em;
    color: var(--text);
    opacity: 0.92;
    text-shadow: 0 1px 8px rgb(0 0 0 / 0.25);
    user-select: none;
  }

  .core .mono {
    opacity: 1;
  }

  .badge {
    position: absolute;
    top: 2%;
    right: 2%;
    border-radius: var(--radius-pill);
    background: var(--bg-elevated);
  }

  /* Badge della CI: in basso a destra, l'icona dice lo stato (non solo il colore). */
  .ci {
    position: absolute;
    right: 4%;
    bottom: 4%;
    display: grid;
    place-items: center;
    width: 20px;
    height: 20px;
    border-radius: var(--radius-pill);
    background: color-mix(in oklch, var(--c) 18%, var(--bg-elevated));
    border: 1px solid color-mix(in oklch, var(--c) 45%, transparent);
    color: color-mix(in oklch, var(--c) 85%, var(--text));
  }

  .ci.active :global(.icon) {
    animation: spin 1.4s linear infinite;
  }

  :global(:root[data-idle='true']) .ci.active :global(.icon),
  :global(:root[data-motion='reduced']) .ci.active :global(.icon) {
    animation: none;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }

  .selected::after,
  .bubble:focus-visible::after {
    content: '';
    position: absolute;
    inset: -6px;
    border-radius: 50%;
    border: 2px solid var(--accent);
    pointer-events: none;
  }

  .bubble:focus-visible {
    box-shadow: none;
  }

  .bubble:focus-visible::after {
    border-style: dashed;
  }

  .caption {
    position: absolute;
    top: calc(100% + 8px);
    left: 50%;
    display: flex;
    flex-direction: column;
    align-items: center;
    width: max-content;
    max-width: 180px;
    transform: translateX(-50%);
    text-align: center;
    pointer-events: none;
    line-height: 1.25;
  }

  .name {
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: var(--text-sm);
    font-weight: var(--weight-semibold);
    color: var(--text);
    text-shadow: 0 1px 10px var(--bg-base);
  }

  .core .name,
  .float:has(.core) .name {
    font-size: var(--text-lg);
  }

  .sub {
    font-size: var(--text-xs);
    color: var(--text-muted);
    text-shadow: 0 1px 10px var(--bg-base);
  }
</style>
