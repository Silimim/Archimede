<script lang="ts">
  /**
   * Struttura della finestra (§6.1): canvas a tutta finestra con barra superiore,
   * inspector e dock di vetro sopra; palette, menu, dialog, onboarding e overlay.
   */
  import { onMount } from 'svelte';
  import type { Command } from './actions/palette';
  import Constellation from './canvas/Constellation.svelte';
  import ActionDialog from './components/ActionDialog.svelte';
  import AiPanel from './components/AiPanel.svelte';
  import CommandPalette from './components/CommandPalette.svelte';
  import ContextMenuHost from './components/ContextMenuHost.svelte';
  import EmptyState from './components/EmptyState.svelte';
  import FpsOverlay from './components/FpsOverlay.svelte';
  import DockerConfigDialog from './components/DockerConfigDialog.svelte';
  import DockerOperationDialog from './components/DockerOperationDialog.svelte';
  import GitOperationDialog from './components/GitOperationDialog.svelte';
  import Inspector, { INSPECTOR_WIDTH } from './components/Inspector.svelte';
  import Onboarding from './components/Onboarding.svelte';
  import OperationsDock from './components/OperationsDock.svelte';
  import SettingsDialog from './components/SettingsDialog.svelte';
  import Toasts from './components/Toasts.svelte';
  import ToolsPanel from './components/ToolsPanel.svelte';
  import TopBar from './components/TopBar.svelte';
  import Dialog from './glass/Dialog.svelte';
  import { glass } from './glass/runtime.svelte';
  import { TIERS, type Quality } from './glass/tier';
  import { t, type MessageKey } from './i18n';
  import { ai } from './stores/ai.svelte';
  import { github } from './stores/github.svelte';
  import { jobs } from './stores/jobs.svelte';
  import { nav } from './stores/navigation.svelte';
  import { settings } from './stores/settings.svelte';
  import { tools } from './stores/tools.svelte';
  import { ui } from './stores/ui.svelte';
  import { workspace } from './stores/workspace.svelte';

  let toolsOpen = $state(false);
  let canvasStats = $state({ bubbles: 0, simulating: false });
  let onboardingChecked = false;

  const tree = $derived(workspace.tree);
  const insets = $derived({
    top: 72,
    bottom: 66,
    left: 0,
    right: ui.inspectorOpen ? INSPECTOR_WIDTH + 20 : 0,
  });

  const emptyKind = $derived.by<'noRoots' | 'noProjects' | 'scanning' | 'error' | null>(() => {
    if (workspace.loadError && !tree) return 'error';
    if (!tree) return workspace.busy === 'load' ? 'scanning' : null;
    if (tree.roots.length === 0) return 'noRoots';
    if (tree.projects.length === 0)
      return tree.fromCache || workspace.busy === 'scan' ? 'scanning' : 'noProjects';
    return null;
  });

  // L'albero cambia: i livelli aperti e la selezione restano validi.
  $effect(() => {
    if (tree) nav.reconcile(tree);
  });

  // Primo avvio: senza radici si apre l'introduzione (una volta per sessione).
  $effect(() => {
    if (!tree || onboardingChecked || workspace.mode !== 'live') return;
    onboardingChecked = true;
    ui.onboardingOpen = tree.roots.length === 0 || !settings.onboardingDone;
  });

  // Effetto di sistema (Mica) in base a tier e preferenze.
  $effect(() => {
    void [glass.decision.tier, settings.windowEffect, settings.effectiveTheme, glass.env.os];
    void glass.syncWindowEffect();
  });

  $effect(() => {
    if (workspace.appInfo) glass.setOs(workspace.appInfo.os);
  });

  // GitHub: il core osserva solo ciò che è a schermo, con la finestra attiva (§10.3).
  $effect(() => {
    if (tree) github.watch(tree, nav.current, nav.selectedId);
  });

  function setQuality(quality: Quality): void {
    settings.update({ quality });
    ui.notify(t('toast.quality', { tier: t(`tier.${glass.decision.tier}` as MessageKey) }));
  }

  function general(): Command[] {
    const section = t('palette.sectionGeneral');
    const cmds: Command[] = [
      {
        id: 'app:rescan',
        title: t('workspace.rescan'),
        section,
        icon: 'refresh',
        enabled: workspace.hasRoots,
        ...(workspace.hasRoots ? {} : { reason: t('workspace.noRootsReason') }),
        run: () => void workspace.rescan(),
      },
      {
        id: 'app:add',
        title: t('workspace.add'),
        section,
        icon: 'plus',
        enabled: true,
        run: () => void workspace.addRoot(),
      },
      {
        id: 'app:root',
        title: t('palette.goRoot'),
        section,
        icon: 'home',
        enabled: nav.depth > 0,
        run: () => nav.goTo(0),
      },
      {
        id: 'app:inspector',
        title: ui.inspectorOpen ? t('palette.hideInspector') : t('palette.showInspector'),
        section,
        icon: 'info',
        enabled: true,
        shortcut: 'Ctrl+I',
        run: () => (ui.inspectorOpen = !ui.inspectorOpen),
      },
      {
        id: 'app:dock',
        title: t('palette.toggleDock'),
        section,
        icon: 'dock',
        enabled: true,
        shortcut: 'Ctrl+L',
        run: () => (ui.dockExpanded = !ui.dockExpanded),
      },
      {
        id: 'app:cancelJob',
        title: t('palette.cancelJob'),
        section,
        icon: 'close',
        shortcut: 'Ctrl+.',
        enabled: jobs.active.length > 0,
        ...(jobs.active.length > 0 ? {} : { reason: t('toast.noActiveJob') }),
        run: () => jobs.cancelActive(),
      },
      {
        id: 'app:theme',
        title:
          settings.effectiveTheme === 'dark' ? t('palette.lightTheme') : t('palette.darkTheme'),
        section,
        icon: settings.effectiveTheme === 'dark' ? 'sun' : 'moon',
        enabled: true,
        run: () =>
          settings.update({ theme: settings.effectiveTheme === 'dark' ? 'light' : 'dark' }),
      },
      ...(['auto', ...TIERS] as Quality[]).map((q): Command => ({
        id: `app:quality:${q}`,
        title: t('palette.quality', { tier: t(`tier.${q}` as MessageKey) }),
        section,
        icon: 'gauge',
        keywords: 'effetti glass tier',
        enabled: settings.quality !== q,
        ...(settings.quality === q ? { reason: t('palette.current') } : {}),
        run: () => setQuality(q),
      })),
      {
        id: 'app:tools',
        title: t('palette.tools'),
        section,
        icon: 'terminal',
        enabled: true,
        run: () => (toolsOpen = true),
      },
      {
        id: 'app:settings',
        title: t('settings.title'),
        section,
        icon: 'settings',
        enabled: true,
        run: () => (ui.settingsOpen = true),
      },
      {
        id: 'app:intro',
        title: t('empty.showIntro'),
        section,
        icon: 'info',
        enabled: true,
        run: () => (ui.onboardingOpen = true),
      },
      {
        id: 'app:fps',
        title: t('palette.fps'),
        section,
        icon: 'fps',
        shortcut: 'Ctrl+Shift+P',
        enabled: true,
        run: () => (ui.fpsOverlay = !ui.fpsOverlay),
      },
      {
        id: 'app:stress',
        title: workspace.mode === 'stress' ? t('palette.stressOff') : t('palette.stressOn'),
        section,
        icon: 'fps',
        keywords: 'debug prestazioni 300',
        enabled: true,
        run: () => {
          nav.goTo(0);
          workspace.setStress(workspace.mode === 'stress' ? null : 300);
        },
      },
    ];
    if (import.meta.env.DEV) {
      cmds.push({
        id: 'app:playground',
        title: t('palette.playground'),
        section,
        icon: 'palette',
        enabled: true,
        run: () => (location.hash = '#/playground'),
      });
    }
    return cmds;
  }

  function onkeydown(event: KeyboardEvent): void {
    const ctrl = event.ctrlKey || event.metaKey;
    const key = event.key.toLowerCase();
    if (ctrl && event.shiftKey && key === 'p') {
      ui.fpsOverlay = !ui.fpsOverlay;
    } else if (ctrl && !event.shiftKey && key === 'k') {
      ui.paletteOpen = !ui.paletteOpen;
    } else if (ctrl && key === 'l') {
      ui.dockExpanded = !ui.dockExpanded;
    } else if (ctrl && key === 'i') {
      ui.inspectorOpen = !ui.inspectorOpen;
    } else if (ctrl && key === '.') {
      if (!jobs.cancelActive()) ui.notify(t('toast.noActiveJob'));
    } else if (ctrl && key === ',') {
      ui.settingsOpen = true;
    } else if (event.key === 'Escape' && !ui.overlayOpen && !toolsOpen && !event.defaultPrevented) {
      if (!nav.up()) return;
    } else {
      return;
    }
    event.preventDefault();
  }

  onMount(() => {
    void workspace.init().then(() => {
      // Misura dei frame mentre la costellazione si assesta (§12.3).
      setTimeout(() => void glass.probe(), 250);
    });
    void tools.refresh();
    void jobs.init();
    void ai.init();
    void github.init();

    // Inattività: dopo 15 s senza input, o con la finestra non attiva, il galleggiamento
    // delle bolle si ferma (CPU ~0% a riposo, §12.2).
    const root = document.documentElement;
    let timer: ReturnType<typeof setTimeout> | null = null;
    const active = (): void => {
      if (root.dataset.idle !== 'false') root.dataset.idle = 'false';
      if (timer) clearTimeout(timer);
      timer = setTimeout(() => (root.dataset.idle = 'true'), 15000);
    };
    const idle = (): void => {
      if (timer) clearTimeout(timer);
      root.dataset.idle = 'true';
    };
    const opts = { passive: true, capture: true } as const;
    window.addEventListener('pointermove', active, opts);
    window.addEventListener('pointerdown', active, opts);
    window.addEventListener('keydown', active, opts);
    window.addEventListener('wheel', active, opts);
    window.addEventListener('focus', active);
    window.addEventListener('blur', idle);
    const refreshDocker = (): void => {
      tools.onFocus();
      ai.onFocus();
    };
    window.addEventListener('focus', refreshDocker);
    active();
    return () => {
      if (timer) clearTimeout(timer);
      window.removeEventListener('pointermove', active, opts);
      window.removeEventListener('pointerdown', active, opts);
      window.removeEventListener('keydown', active, opts);
      window.removeEventListener('wheel', active, opts);
      window.removeEventListener('focus', active);
      window.removeEventListener('blur', idle);
      window.removeEventListener('focus', refreshDocker);
      workspace.dispose();
      jobs.dispose();
      ai.dispose();
      github.dispose();
    };
  });
</script>

<svelte:window {onkeydown} />

<a class="skip" href="#canvas-region">{t('a11y.skip')}</a>

<main class="shell">
  <div id="canvas-region" class="canvas" tabindex="-1">
    {#if tree && tree.projects.length + tree.groups.length > 0}
      <Constellation {tree} {insets} onstats={(s) => (canvasStats = s)} />
    {/if}
    {#if emptyKind}
      <EmptyState kind={emptyKind} />
    {/if}
  </div>

  <TopBar ontools={() => (toolsOpen = true)} />
  <Inspector />
  <OperationsDock />

  {#if workspace.mode !== 'live'}
    <div class="banner" role="status">
      {workspace.mode === 'demo' ? t('demo.banner') : t('demo.stressBanner')}
    </div>
  {/if}

  {#if ui.fpsOverlay}
    <FpsOverlay bubbles={canvasStats.bubbles} simulating={canvasStats.simulating} />
  {/if}
  <Toasts />
</main>

<ContextMenuHost />
<ActionDialog />
<AiPanel />
<GitOperationDialog />
<DockerOperationDialog />
<DockerConfigDialog />
<CommandPalette {general} />
<SettingsDialog />
<Onboarding />
<Dialog bind:open={toolsOpen} title={t('tool.title')} description={t('tool.subtitle')} size="md">
  <ToolsPanel />
</Dialog>

<style>
  .shell {
    position: fixed;
    inset: 0;
    overflow: hidden;
  }

  .canvas {
    position: absolute;
    inset: 0;
    outline: none;
  }

  .skip {
    position: fixed;
    top: 8px;
    left: 8px;
    z-index: var(--z-tooltip);
    padding: 8px 12px;
    border-radius: 8px;
    background: var(--accent);
    color: var(--text-on-accent);
    transform: translateY(-200%);
  }

  .skip:focus {
    transform: none;
  }

  .banner {
    position: absolute;
    top: 72px;
    left: 50%;
    z-index: var(--z-chrome);
    padding: 4px 12px;
    border-radius: var(--radius-pill);
    background: color-mix(in oklch, var(--state-warn) 20%, var(--bg-elevated));
    border: 1px solid color-mix(in oklch, var(--state-warn) 45%, transparent);
    font-size: var(--text-sm);
    transform: translateX(-50%);
  }
</style>
