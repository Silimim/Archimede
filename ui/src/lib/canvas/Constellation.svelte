<script lang="ts">
  /**
   * Canvas "Costellazione" (§6.1): una bolla per gruppo/progetto alla radice, i servizi come
   * satelliti dentro un progetto.
   *
   * Prestazioni (§12.4): le posizioni della radice arrivano dal worker d3-force e sono
   * scritte come `transform` da un task del loop unico, che si ferma a simulazione
   * stabile. Camera e morph tra livelli sono `Spring` di Svelte applicate a due soli
   * contenitori (transform + opacity). Nessuna animazione di layout.
   */
  import { onMount, tick, untrack } from 'svelte';
  import type { Action } from 'svelte/action';
  import { Spring } from 'svelte/motion';
  import { t, tn } from '../i18n';
  import { ciBadge } from '../github';
  import { github } from '../stores/github.svelte';
  import { nav } from '../stores/navigation.svelte';
  import { settings } from '../stores/settings.svelte';
  import { ui } from '../stores/ui.svelte';
  import type { Tree } from '../workspace';
  import Bubble from './Bubble.svelte';
  import { settle } from '../glass/motion';
  import { frameLoop, type FrameTask } from './frame-loop';
  import {
    bounds,
    fitCamera,
    lerp,
    neighbor,
    ringLayout,
    type Circle,
    type Direction,
    type Point,
  } from './layout';
  import { buildLevel, levelKey, type Level, type SceneLevel, type SceneNode } from './scene';
  import { SimulationClient } from './simulation';

  export interface Insets {
    top: number;
    right: number;
    bottom: number;
    left: number;
  }

  let {
    tree,
    insets = { top: 0, right: 0, bottom: 0, left: 0 },
    onstats,
  }: {
    tree: Tree;
    /** Spazio occupato dai pannelli sopra il canvas: la camera inquadra il resto. */
    insets?: Insets;
    /** Statistiche per l'overlay di debug. */
    onstats?: (s: { bubbles: number; simulating: boolean }) => void;
  } = $props();

  /** Camera: punto del mondo (x, y) mostrato in (cx, cy) dello schermo, con scala k. */
  interface Cam {
    x: number;
    y: number;
    k: number;
    cx: number;
    cy: number;
  }

  interface LayerState {
    key: string;
    level: Level;
    positions: Map<string, Point>;
    radii: Map<string, number>;
    elements: Map<string, HTMLElement>;
    camera: Spring<Cam>;
    place: Action<HTMLElement, string>;
    /** Firma dei nodi (id + raggio) per capire quando rifare il layout. */
    signature: string;
  }

  type Transition =
    | {
        kind: 'zoom';
        parentKey: string;
        childKey: string;
        S: Point;
        r: number;
        Rc: number;
        C: Point;
      }
    | { kind: 'fade'; fromKey: string; toKey: string };

  let width = $state(0);
  let height = $state(0);
  let viewport: HTMLDivElement | undefined = $state();
  let layers = $state.raw<LayerState[]>([]);
  let activeKey = $state('');
  let transition = $state.raw<Transition | null>(null);
  let focusId = $state<string | null>(null);
  let simulating = $state(false);
  const morph = new Spring(1, { stiffness: 0.1, damping: 0.82, precision: 0.002 });
  let transitionToken = 0;

  const reduced = $derived(settings.reducedMotion);
  const scenes = $derived(
    new Map(layers.map((l) => [l.key, buildLevel(tree, l.level)] as [string, SceneLevel | null])),
  );
  const activeScene = $derived(scenes.get(activeKey) ?? null);

  // ------------------------------------------------------------------ simulazione (radice)

  let rootLayer: LayerState | null = null;
  let simMessages = 0;
  const sim = new SimulationClient((update) => {
    simMessages++;
    simulating = !update.settled;
    pendingRootApply = true;
    pendingRootFit = update.settled || simMessages % 6 === 0;
    pendingRootSettled ||= update.settled;
    frameLoop.wake(applyTask);
  });
  let pendingRootApply = false;
  let pendingRootFit = false;
  let pendingRootSettled = false;

  /** Task del loop unico: applica le ultime posizioni arrivate dal worker. */
  const applyTask: FrameTask = () => {
    if (pendingRootApply && rootLayer) {
      pendingRootApply = false;
      placeAll(rootLayer);
      if (pendingRootFit) {
        pendingRootFit = false;
        fit(rootLayer, false);
      }
      if (pendingRootSettled) {
        pendingRootSettled = false;
        void settleFakeGlass(rootLayer);
      }
    }
    return false;
  };

  // -------------------------------------------------------------------------- layout

  function placeOne(layer: LayerState, id: string, el: HTMLElement): void {
    const p = layer.positions.get(id);
    const r = layer.radii.get(id) ?? 40;
    if (p) {
      el.style.transform = `translate3d(${p.x - r}px, ${p.y - r}px, 0)`;
    }
  }

  function placeAll(layer: LayerState): void {
    for (const [id, el] of layer.elements) {
      placeOne(layer, id, el);
    }
  }

  function circles(layer: LayerState): Circle[] {
    const out: Circle[] = [];
    for (const [id, p] of layer.positions) {
      const r = layer.radii.get(id);
      if (r !== undefined) {
        // Spazio per l'etichetta sotto la bolla.
        out.push({ x: p.x, y: p.y + 14, r: r + 22 });
      }
    }
    return out;
  }

  function cameraTarget(layer: LayerState): Cam {
    const box = {
      left: insets.left + 24,
      top: insets.top + 16,
      right: Math.max(insets.left + 100, width - insets.right - 24),
      bottom: Math.max(insets.top + 100, height - insets.bottom - 16),
    };
    const bw = box.right - box.left;
    const bh = box.bottom - box.top;
    const maxScale = layer.level.kind === 'root' ? 1 : 1.25;
    const cam = fitCamera(bounds(circles(layer)), bw, bh, 8, maxScale);
    return { ...cam, cx: box.left + bw / 2, cy: box.top + bh / 2 };
  }

  function fit(layer: LayerState, instant: boolean): void {
    if (width === 0 || height === 0) {
      return;
    }
    void settle(layer.camera.set(cameraTarget(layer), { instant: instant || reduced })).then(
      (finished) => {
        if (finished && layer.key === activeKey) {
          void settleFakeGlass(layer);
        }
      },
    );
  }

  function toScreen(layer: LayerState, p: Point, cam: Cam = layer.camera.current): Point {
    return { x: cam.cx + (p.x - cam.x) * cam.k, y: cam.cy + (p.y - cam.y) * cam.k };
  }

  /**
   * Allinea la texture del finto vetro di ogni bolla alla sua posizione sullo schermo.
   * Si fa solo a movimento finito (scrive variabili CSS, quindi ridisegna le bolle).
   */
  async function settleFakeGlass(layer: LayerState): Promise<void> {
    await tick();
    const cam = layer.camera.target;
    const world = viewport?.querySelector<HTMLElement>(`[data-layer="${layer.key}"] .world`);
    world?.style.setProperty('--cam-k', String(cam.k));
    for (const [id, el] of layer.elements) {
      const p = layer.positions.get(id);
      const r = layer.radii.get(id) ?? 40;
      if (!p) continue;
      const s = toScreen(layer, { x: p.x - r, y: p.y - r }, cam);
      el.style.setProperty('--fg-x', `${(s.x / cam.k).toFixed(1)}px`);
      el.style.setProperty('--fg-y', `${(s.y / cam.k).toFixed(1)}px`);
    }
  }

  function signatureOf(scene: SceneLevel): string {
    const core = scene.core ? `${scene.core.id}:${scene.core.radius}|` : '';
    return core + scene.nodes.map((n) => `${n.id}:${n.radius}`).join(',');
  }

  /** Posizioni di un livello interno: nucleo al centro, satelliti ad anelli. */
  function ringPositions(scene: SceneLevel): Map<string, Point> {
    // Mappe volutamente non reattive: le posizioni sono applicate a mano come transform.
    // eslint-disable-next-line svelte/prefer-svelte-reactivity
    const out = new Map<string, Point>();
    const coreR = scene.core?.radius ?? 0;
    if (scene.core) {
      out.set(scene.core.id, { x: 0, y: 0 });
    }
    const ring = ringLayout(
      coreR,
      scene.nodes.map((n) => n.radius + 10),
      26,
    );
    scene.nodes.forEach((n, i) => out.set(n.id, ring[i] ?? { x: 0, y: 0 }));
    return out;
  }

  function radiiOf(scene: SceneLevel): Map<string, number> {
    // eslint-disable-next-line svelte/prefer-svelte-reactivity
    const out = new Map<string, number>();
    if (scene.core) out.set(scene.core.id, scene.core.radius);
    for (const n of scene.nodes) out.set(n.id, n.radius);
    return out;
  }

  function createLayer(level: Level): LayerState | null {
    const scene = buildLevel(tree, level);
    if (!scene) {
      return null;
    }
    const layer: LayerState = {
      key: levelKey(level),
      level,
      positions: new Map(),
      radii: radiiOf(scene),
      elements: new Map(),
      camera: new Spring<Cam>(
        { x: 0, y: 0, k: 1, cx: width / 2, cy: height / 2 },
        { stiffness: 0.08, damping: 0.85, precision: 0.001 },
      ),
      place: (node, id) => {
        let current = id;
        layer.elements.set(current, node);
        placeOne(layer, current, node);
        return {
          update(next: string) {
            layer.elements.delete(current);
            current = next;
            layer.elements.set(current, node);
            placeOne(layer, current, node);
          },
          destroy() {
            if (layer.elements.get(current) === node) {
              layer.elements.delete(current);
            }
          },
        };
      },
      signature: signatureOf(scene),
    };
    if (level.kind === 'root') {
      rootLayer = layer;
      layer.positions = sim.positions;
      startRootSimulation(scene);
    } else {
      layer.positions = ringPositions(scene);
    }
    void settle(layer.camera.set(cameraTarget(layer), { instant: true }));
    return layer;
  }

  function startRootSimulation(scene: SceneLevel): void {
    simMessages = 0;
    sim.start(
      scene.nodes.map((n) => ({ id: n.id, r: n.radius })),
      width || 1200,
      height || 800,
      reduced,
    );
    rootLayer!.positions = sim.positions;
    pendingRootApply = true;
    frameLoop.wake(applyTask);
  }

  // --------------------------------------------------------------- cambio di livello

  function anchorOf(layer: LayerState, id: string): { S: Point; r: number } | null {
    const p = layer.positions.get(id);
    const r = layer.radii.get(id);
    if (!p || r === undefined) {
      return null;
    }
    const cam = layer.camera.current;
    return { S: toScreen(layer, p, cam), r: r * cam.k };
  }

  function coreOf(layer: LayerState): { C: Point; Rc: number } {
    const cam = layer.camera.target;
    const core = scenes.get(layer.key)?.core ?? buildLevel(tree, layer.level)?.core;
    const r = core ? (layer.radii.get(core.id) ?? 60) : 60;
    return { C: toScreen(layer, { x: 0, y: 0 }, cam), Rc: r * cam.k };
  }

  async function goToLevel(level: Level, move: typeof nav.lastMove): Promise<void> {
    const key = levelKey(level);
    if (key === activeKey && layers.length > 0) {
      return;
    }
    const hadFocus = viewport?.contains(document.activeElement) ?? false;
    const previous = layers.find((l) => l.key === activeKey) ?? null;
    const next = key === 'root' && rootLayer ? rootLayer : (createLayer(level) ?? null);
    if (!next) {
      return;
    }
    if (next === rootLayer && previous !== rootLayer) {
      // La radice torna con le posizioni di prima; la camera si riadatta alla vista.
      void settle(next.camera.set(cameraTarget(next), { instant: true }));
    }
    const token = ++transitionToken;
    activeKey = key;
    focusId = null;

    if (!previous || reduced || width === 0) {
      transition = null;
      layers = [next];
      void settle(morph.set(1, { instant: true }));
      await afterArrival(next, move, hadFocus);
      return;
    }

    if (move.kind === 'enter') {
      const anchor = anchorOf(previous, move.fromId);
      if (anchor) {
        const { C, Rc } = coreOf(next);
        transition = {
          kind: 'zoom',
          parentKey: previous.key,
          childKey: next.key,
          ...anchor,
          Rc,
          C,
        };
        layers = [previous, next];
        await settle(morph.set(0, { instant: true }));
        const done = settle(morph.set(1));
        void afterArrival(next, move, hadFocus);
        await done;
        if (token === transitionToken) {
          layers = [next];
          transition = null;
        }
        return;
      }
    }
    if (move.kind === 'exit') {
      const anchor = anchorOf(next, move.toId);
      if (anchor) {
        const { C, Rc } = coreOf(previous);
        transition = {
          kind: 'zoom',
          parentKey: next.key,
          childKey: previous.key,
          ...anchor,
          Rc,
          C,
        };
        layers = [next, previous];
        await settle(morph.set(1, { instant: true }));
        const done = settle(morph.set(0));
        void afterArrival(next, move, hadFocus);
        await done;
        if (token === transitionToken) {
          layers = [next];
          transition = null;
          void settle(morph.set(1, { instant: true }));
        }
        return;
      }
    }
    transition = { kind: 'fade', fromKey: previous.key, toKey: next.key };
    layers = [previous, next];
    await settle(morph.set(0, { instant: true }));
    const done = settle(morph.set(1));
    void afterArrival(next, move, hadFocus);
    await done;
    if (token === transitionToken) {
      layers = [next];
      transition = null;
    }
  }

  async function afterArrival(layer: LayerState, move: typeof nav.lastMove, hadFocus: boolean) {
    await tick();
    placeAll(layer);
    void settleFakeGlass(layer);
    const scene = scenes.get(layer.key);
    if (!scene) {
      return;
    }
    const target =
      move.kind === 'exit' && layer.positions.has(move.toId)
        ? move.toId
        : (scene.core?.id ?? scene.nodes[0]?.id ?? null);
    focusId = target;
    if (scene.core) {
      ui.announce(
        t('canvas.entered', {
          name: scene.core.name,
          content:
            scene.level.kind === 'group'
              ? tn('count.projects', scene.nodes.length)
              : tn('count.services', scene.nodes.length),
        }),
      );
    } else {
      ui.announce(t('canvas.atRoot', { content: tn('count.bubbles', scene.nodes.length) }));
    }
    if (hadFocus && target) {
      focusBubble(target);
    }
  }

  function focusBubble(id: string): void {
    const el = viewport?.querySelector<HTMLElement>(
      `[data-layer="${activeKey}"] button[data-node-id="${CSS.escape(id)}"]`,
    );
    el?.focus({ preventScroll: true });
  }

  // ------------------------------------------------------------- trasformazioni layer

  function layerTransform(key: string): string {
    const tr = transition;
    if (!tr) {
      return 'none';
    }
    const m = morph.current;
    if (tr.kind === 'fade') {
      const s = key === tr.toKey ? lerp(1.04, 1, m) : lerp(1, 0.96, m);
      const cx = width / 2;
      const cy = height / 2;
      return `translate(${cx * (1 - s)}px, ${cy * (1 - s)}px) scale(${s})`;
    }
    if (key === tr.parentKey) {
      const s = lerp(1, tr.Rc / Math.max(tr.r, 1), m);
      return `translate(${tr.S.x * (1 - s)}px, ${tr.S.y * (1 - s)}px) scale(${s})`;
    }
    if (key === tr.childKey) {
      const s = lerp(tr.r / Math.max(tr.Rc, 1), 1, m);
      const px = lerp(tr.S.x, tr.C.x, m);
      const py = lerp(tr.S.y, tr.C.y, m);
      return `translate(${px - s * tr.C.x}px, ${py - s * tr.C.y}px) scale(${s})`;
    }
    return 'none';
  }

  function layerOpacity(key: string): number {
    const tr = transition;
    if (!tr) {
      return 1;
    }
    const m = morph.current;
    const clamp = (v: number): number => Math.max(0, Math.min(1, v));
    if (tr.kind === 'fade') {
      return key === tr.toKey ? clamp(m) : clamp(1 - m);
    }
    return key === tr.parentKey ? clamp(1 - m * 1.35) : clamp(m * 1.5);
  }

  function worldTransform(layer: LayerState): string {
    const c = layer.camera.current;
    return `translate(${c.cx}px, ${c.cy}px) scale(${c.k}) translate(${-c.x}px, ${-c.y}px)`;
  }

  // ------------------------------------------------------------------------ effetti

  // Cambio di livello dalla navigazione (clic, tastiera, breadcrumb, palette).
  $effect(() => {
    const level = nav.current;
    const move = nav.lastMove;
    if (width === 0) {
      return;
    }
    untrack(() => void goToLevel(level, move));
  });

  // L'albero è cambiato (scansione, watcher, override): rifà il layout se servono.
  $effect(() => {
    const current = scenes;
    untrack(() => {
      for (const layer of layers) {
        const scene = current.get(layer.key);
        if (!scene) continue;
        const sig = signatureOf(scene);
        if (sig === layer.signature) continue;
        layer.signature = sig;
        layer.radii = radiiOf(scene);
        if (layer.level.kind === 'root') {
          startRootSimulation(scene);
        } else {
          layer.positions = ringPositions(scene);
          void tick().then(() => {
            placeAll(layer);
            fit(layer, false);
          });
        }
      }
    });
  });

  // Finestra ridimensionata o pannelli aperti/chiusi: la camera inquadra di nuovo.
  $effect(() => {
    void [width, height, insets.top, insets.right, insets.bottom, insets.left];
    untrack(() => {
      const layer = layers.find((l) => l.key === activeKey);
      if (layer) {
        fit(layer, false);
      }
    });
  });

  $effect(() => {
    onstats?.({
      bubbles: activeScene ? activeScene.nodes.length + (activeScene.core ? 1 : 0) : 0,
      simulating,
    });
  });

  onMount(() => {
    const remove = frameLoop.add(applyTask);
    return () => {
      remove();
      sim.dispose();
    };
  });

  // ------------------------------------------------------------------------ input

  function sceneNode(id: string): { node: SceneNode; core: boolean } | null {
    const scene = activeScene;
    if (!scene) return null;
    if (scene.core?.id === id) return { node: scene.core, core: true };
    const node = scene.nodes.find((n) => n.id === id);
    return node ? { node, core: false } : null;
  }

  function activate(id: string): void {
    const found = sceneNode(id);
    if (!found) return;
    focusId = id;
    if (found.core || !found.node.enterable) {
      nav.select(id);
      ui.inspectorOpen = true;
    } else {
      nav.enter(found.node.kind as 'group' | 'project', id);
    }
  }

  function bubbleFrom(target: EventTarget | null): HTMLElement | null {
    const el = (target as HTMLElement | null)?.closest<HTMLElement>('button[data-node-id]');
    return el && viewport?.contains(el) ? el : null;
  }

  function onclick(event: MouseEvent): void {
    const el = bubbleFrom(event.target);
    if (el?.dataset.nodeId) {
      activate(el.dataset.nodeId);
    } else {
      // Clic sullo sfondo: si torna a selezionare il nodo del livello (o nulla).
      const core = activeScene?.core;
      nav.select(core ? core.id : null);
    }
  }

  let lastKeyboardMenu = 0;

  function openMenu(el: HTMLElement, x?: number, y?: number): void {
    const id = el.dataset.nodeId;
    if (!id) return;
    const rect = el.getBoundingClientRect();
    focusId = id;
    nav.select(id);
    ui.menu = {
      nodeId: id,
      x: x ?? rect.left + rect.width * 0.75,
      y: y ?? rect.top + rect.height * 0.75,
      returnFocus: el,
    };
  }

  function oncontextmenu(event: MouseEvent): void {
    const el = bubbleFrom(event.target);
    if (!el) return;
    event.preventDefault();
    if (Date.now() - lastKeyboardMenu < 400) return;
    const keyboard = event.button !== 2 || (event.clientX === 0 && event.clientY === 0);
    openMenu(el, keyboard ? undefined : event.clientX, keyboard ? undefined : event.clientY);
  }

  const ARROWS: Readonly<Record<string, Direction>> = {
    ArrowLeft: 'left',
    ArrowRight: 'right',
    ArrowUp: 'up',
    ArrowDown: 'down',
  };

  function onkeydown(event: KeyboardEvent): void {
    const el = bubbleFrom(event.target);
    const id = el?.dataset.nodeId;
    if (!el || !id) return;
    const layer = layers.find((l) => l.key === activeKey);
    const dir = ARROWS[event.key];
    if (dir && layer) {
      const from = layer.positions.get(id);
      if (from) {
        const candidates = [...layer.positions]
          .filter(([other]) => other !== id && layer.elements.has(other))
          .map(([other, p]) => ({ id: other, p }));
        const next = neighbor(from, candidates, dir);
        if (next) {
          focusId = next;
          focusBubble(next);
        }
      }
      event.preventDefault();
      return;
    }
    if (event.key === 'ContextMenu' || (event.key === 'F10' && event.shiftKey)) {
      event.preventDefault();
      lastKeyboardMenu = Date.now();
      openMenu(el);
      return;
    }
    if (event.key === 'F2') {
      event.preventDefault();
      ui.dialog = { action: 'rename', nodeId: id, returnFocus: el };
      return;
    }
    if (event.key === 'Home' || event.key === 'End') {
      const scene = activeScene;
      const ids = scene
        ? [...(scene.core ? [scene.core.id] : []), ...scene.nodes.map((n) => n.id)]
        : [];
      const target = event.key === 'Home' ? ids[0] : ids[ids.length - 1];
      if (target) {
        focusId = target;
        focusBubble(target);
      }
      event.preventDefault();
    }
  }

  function tabbableId(scene: SceneLevel): string | null {
    if (focusId && (scene.core?.id === focusId || scene.nodes.some((n) => n.id === focusId))) {
      return focusId;
    }
    return scene.core?.id ?? scene.nodes[0]?.id ?? null;
  }

  const ariaLabel = $derived.by(() => {
    const scene = activeScene;
    if (!scene) return t('canvas.label');
    return scene.core ? t('canvas.labelInside', { name: scene.core.name }) : t('canvas.label');
  });
</script>

<!-- Gli eventi delle bolle sono delegati al contenitore (una sola serie di listener). -->
<!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
<div
  bind:this={viewport}
  bind:clientWidth={width}
  bind:clientHeight={height}
  class="viewport"
  role="group"
  aria-roledescription={t('canvas.roledescription')}
  aria-label={ariaLabel}
  {onclick}
  {oncontextmenu}
  {onkeydown}
>
  {#each layers as layer (layer.key)}
    {@const scene = scenes.get(layer.key)}
    {@const tabId = scene ? tabbableId(scene) : null}
    <div
      class="layer"
      data-layer={layer.key}
      inert={layer.key !== activeKey}
      style:transform={layerTransform(layer.key)}
      style:opacity={layerOpacity(layer.key)}
      class:moving={transition !== null}
    >
      <div class="world" style:transform={worldTransform(layer)}>
        {#if scene}
          {#if scene.core}
            <Bubble
              node={scene.core}
              core
              selected={nav.selectedId === scene.core.id}
              tabbable={tabId === scene.core.id}
              place={layer.place}
            />
          {/if}
          {#each scene.nodes as node, i (node.id)}
            <Bubble
              {node}
              index={i}
              ci={node.kind === 'service' ? ciBadge(github.forKey(node.id)) : null}
              selected={nav.selectedId === node.id}
              tabbable={tabId === node.id}
              place={layer.place}
            />
          {/each}
        {/if}
      </div>
    </div>
  {/each}
</div>

<style>
  .viewport {
    position: absolute;
    inset: 0;
    overflow: hidden;
    outline: none;
  }

  .layer {
    position: absolute;
    inset: 0;
    transform-origin: 0 0;
    pointer-events: none;
  }

  .layer.moving {
    will-change: transform, opacity;
  }

  .layer:not([inert]) {
    pointer-events: auto;
  }

  .world {
    position: absolute;
    left: 0;
    top: 0;
    width: 0;
    height: 0;
    transform-origin: 0 0;
  }
</style>
