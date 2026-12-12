<script lang="ts">
  import { TOOLTIP_ID, tooltipState as tip } from './tooltip.svelte';
</script>

<div
  id={TOOLTIP_ID}
  role="tooltip"
  class="tooltip {tip.placement}"
  class:visible={tip.visible}
  style:transform="translate({tip.x}px, {tip.y}px)"
>
  <span class="bubble">{tip.text}</span>
</div>

<style>
  .tooltip {
    position: fixed;
    left: 0;
    top: 0;
    z-index: var(--z-tooltip);
    pointer-events: none;
    opacity: 0;
    transition: opacity var(--dur-fast) var(--ease-out);
  }

  .tooltip.visible {
    opacity: 1;
  }

  .bubble {
    position: absolute;
    left: 0;
    width: max-content;
    max-width: 320px;
    padding: 6px 10px;
    border-radius: 8px;
    background: var(--bg-elevated);
    border: 1px solid var(--line-strong);
    box-shadow: 0 10px 30px -10px rgb(0 0 0 / 0.5);
    color: var(--text);
    font-size: var(--text-sm);
    line-height: 1.4;
    transform: translateX(-50%);
  }

  .top .bubble {
    bottom: 0;
  }

  .bottom .bubble {
    top: 0;
  }
</style>
