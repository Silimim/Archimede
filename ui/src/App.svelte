<script lang="ts">
  import { onMount } from 'svelte';
  import { loadAppInfo, osLabel, type AppInfoState } from './lib/app-info';

  let appInfo = $state<AppInfoState>({ status: 'loading' });

  onMount(async () => {
    appInfo = await loadAppInfo();
  });
</script>

<main>
  <header>
    <h1>Archimede</h1>
    <p class="tagline">La costellazione dei tuoi servizi.</p>
  </header>

  <section class="panel" aria-labelledby="app-info-title" aria-live="polite">
    <h2 id="app-info-title">Stato dell'applicazione</h2>

    {#if appInfo.status === 'loading'}
      <p class="muted">Lettura delle informazioni dal core…</p>
    {:else if appInfo.status === 'ready'}
      <dl>
        <dt>Versione</dt>
        <dd>{appInfo.info.version} <span class="muted">(core {appInfo.info.coreVersion})</span></dd>
        <dt>Sistema</dt>
        <dd>{osLabel(appInfo.info.os)} · {appInfo.info.arch}</dd>
        <dt>Dati</dt>
        <dd><code>{appInfo.info.dataDir}</code></dd>
        <dt>Configurazione</dt>
        <dd><code>{appInfo.info.configDir}</code></dd>
        <dt>Schema DB</dt>
        <dd>versione {appInfo.info.schemaVersion}</dd>
      </dl>
    {:else}
      <div class="error" role="alert">
        <p><strong>Impossibile leggere lo stato dell'app</strong></p>
        <p><code>{appInfo.error.code}</code> — {appInfo.error.message}</p>
      </div>
    {/if}
  </section>
</main>

<style>
  main {
    display: grid;
    place-content: center;
    gap: 2rem;
    min-height: 100vh;
    padding: 2rem;
  }

  header {
    text-align: center;
  }

  h1 {
    margin: 0;
    font-size: clamp(2.5rem, 6vw, 4rem);
    font-weight: 650;
    letter-spacing: -0.03em;
  }

  .tagline {
    margin: 0.25rem 0 0;
    color: var(--text-muted);
  }

  .panel {
    width: min(36rem, 100%);
    padding: 1.5rem 1.75rem;
    border: 1px solid var(--glass-edge);
    border-radius: var(--radius-panel);
    background: var(--glass-bg);
    backdrop-filter: blur(var(--glass-blur)) saturate(var(--glass-saturate));
    box-shadow: 0 24px 64px rgb(0 0 0 / 0.35);
  }

  h2 {
    margin: 0 0 1rem;
    font-size: 0.8rem;
    font-weight: 600;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--text-muted);
  }

  dl {
    display: grid;
    grid-template-columns: max-content 1fr;
    gap: 0.6rem 1.25rem;
    margin: 0;
  }

  dt {
    color: var(--text-muted);
  }

  dd {
    margin: 0;
    overflow-wrap: anywhere;
  }

  code {
    font-family: var(--font-mono);
    font-size: 0.9em;
  }

  .muted {
    color: var(--text-muted);
  }

  .error {
    color: var(--state-err);
  }

  .error p {
    margin: 0.25rem 0;
  }
</style>
