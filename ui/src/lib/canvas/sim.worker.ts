/// <reference lib="webworker" />
/**
 * Simulazione d3-force della costellazione, in un Web Worker (§12.4, regola 3): il thread
 * della UI riceve solo le posizioni e le applica come `transform`.
 *
 * Il timer interno di d3 è fermato: i tick sono guidati da qui, a passo fisso, e si
 * smette di inviare posizioni appena la simulazione si assesta.
 */
import { forceCollide, forceManyBody, forceSimulation, forceX, forceY } from 'd3-force';
import type { Simulation, SimulationNodeDatum } from 'd3-force';
import type { SimIn, SimOut } from './sim-protocol';

interface Node extends SimulationNodeDatum {
  id: string;
  r: number;
}

let sim: Simulation<Node, undefined> | null = null;
let nodes: Node[] = [];
let timer: ReturnType<typeof setTimeout> | null = null;
let generation = 0;

const STEP_MS = 16;
const ALPHA_MIN = 0.004;

function post(message: SimOut, transfer: Transferable[] = []): void {
  (self as unknown as DedicatedWorkerGlobalScope).postMessage(message, transfer);
}

function positions(): Float32Array {
  const out = new Float32Array(nodes.length * 2);
  nodes.forEach((n, i) => {
    out[i * 2] = n.x ?? 0;
    out[i * 2 + 1] = n.y ?? 0;
  });
  return out;
}

function stop(): void {
  if (timer !== null) {
    clearTimeout(timer);
    timer = null;
  }
}

function run(gen: number): void {
  if (!sim || gen !== generation) {
    return;
  }
  sim.tick(1);
  const done = sim.alpha() < ALPHA_MIN;
  const buffer = positions();
  post({ type: done ? 'end' : 'tick', generation: gen, positions: buffer }, [buffer.buffer]);
  timer = done ? null : setTimeout(() => run(gen), STEP_MS);
}

self.onmessage = (event: MessageEvent<SimIn>) => {
  const msg = event.data;
  if (msg.type === 'stop') {
    stop();
    return;
  }
  stop();
  generation = msg.generation;
  nodes = msg.nodes.map((n) => ({
    id: n.id,
    r: n.r,
    ...(n.x !== undefined && n.y !== undefined ? { x: n.x, y: n.y } : {}),
  }));
  const aspect = Math.max(0.5, Math.min(2.5, msg.width / Math.max(1, msg.height)));
  const known = msg.nodes.filter((n) => n.x !== undefined).length;
  // Se quasi tutte le posizioni sono note (albero aggiornato) basta un assestamento breve.
  const alpha = known >= nodes.length - 1 && nodes.length > 0 ? 0.25 : 1;
  sim = forceSimulation<Node>(nodes)
    .stop()
    .alpha(alpha)
    .alphaMin(ALPHA_MIN)
    .alphaDecay(0.035)
    .velocityDecay(0.42)
    .force(
      'charge',
      forceManyBody<Node>()
        .strength((n) => -2.2 * n.r)
        .distanceMax(600),
    )
    .force(
      'collide',
      // Spazio anche per la didascalia (nome e conteggio) sotto la bolla.
      forceCollide<Node>((n) => n.r + 30)
        .strength(0.95)
        .iterations(2),
    )
    // Più debole in orizzontale: la costellazione si allarga come la finestra.
    .force('x', forceX<Node>(0).strength(0.045 / aspect))
    .force('y', forceY<Node>(0).strength(0.045 * Math.min(aspect, 1.8)));

  if (msg.instant) {
    // Movimento ridotto: si calcola il risultato finale e lo si invia una volta.
    const ticks = Math.ceil(Math.log(ALPHA_MIN / alpha) / Math.log(1 - 0.035));
    sim.tick(ticks);
    const buffer = positions();
    post({ type: 'end', generation, positions: buffer }, [buffer.buffer]);
    return;
  }
  run(generation);
};
