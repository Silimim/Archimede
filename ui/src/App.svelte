<script lang="ts">
  /**
   * Radice dell'interfaccia: applica tema, tier del glass e movimento al documento e
   * sceglie la vista (app o playground del design system, solo in sviluppo).
   */
  import { onMount } from 'svelte';
  import TooltipHost from './lib/glass/TooltipHost.svelte';
  import { applyToDocument, glass } from './lib/glass/runtime.svelte';
  import Shell from './lib/Shell.svelte';
  import { setLocale } from './lib/i18n';
  import { settings } from './lib/stores/settings.svelte';

  let hash = $state(typeof location === 'undefined' ? '' : location.hash);
  // Il ramo morto viene eliminato in produzione: il playground non entra nel bundle.
  const loadPlayground = import.meta.env.DEV
    ? () => import('./lib/playground/Playground.svelte')
    : null;
  const playground = $derived(loadPlayground !== null && hash === '#/playground');

  // Lingua dell'interfaccia (i testi si aggiornano da soli, vedi i18n/state.svelte.ts).
  $effect.pre(() => {
    setLocale(settings.effectiveLocale);
  });

  // Tema, tier, movimento ed effetto finestra: un solo punto che scrive sul documento.
  $effect(() => {
    void [settings.effectiveTheme, settings.reducedMotion, glass.decision.tier, glass.windowEffect];
    applyToDocument(document.documentElement);
  });

  onMount(() => {
    const onHash = (): void => {
      hash = location.hash;
    };
    let resizeTimer: ReturnType<typeof setTimeout> | null = null;
    const onResize = (): void => {
      if (resizeTimer) clearTimeout(resizeTimer);
      resizeTimer = setTimeout(() => applyToDocument(document.documentElement), 120);
    };
    window.addEventListener('hashchange', onHash);
    window.addEventListener('resize', onResize);
    return () => {
      window.removeEventListener('hashchange', onHash);
      window.removeEventListener('resize', onResize);
    };
  });
</script>

{#if playground && loadPlayground}
  <!-- Caricato a richiesta, solo in sviluppo. -->
  {#await loadPlayground() then module}
    <module.default />
  {/await}
{:else}
  <Shell />
{/if}
<TooltipHost />
