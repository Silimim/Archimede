/**
 * Lato UI della simulazione: invia i nodi al worker e conserva le ultime posizioni.
 * Dove i Worker non esistono (test in jsdom) le bolle vengono disposte ad anelli.
 */
import { ringLayout, type Point } from './layout';
import type { SimIn, SimNodeIn, SimOut } from './sim-protocol';

export interface SimUpdate {
  positions: Map<string, Point>;
  settled: boolean;
}

/** Posizioni iniziali a fillotassi (come d3), con raggio proporzionato alle bolle. */
export function seedPositions(nodes: readonly { id: string; r: number }[]): Map<string, Point> {
  const out = new Map<string, Point>();
  const meanR = nodes.reduce((s, n) => s + n.r, 0) / Math.max(1, nodes.length);
  const golden = Math.PI * (3 - Math.sqrt(5));
  nodes.forEach((n, i) => {
    const radius = meanR * 0.9 * Math.sqrt(0.5 + i);
    const angle = i * golden;
    out.set(n.id, { x: radius * Math.cos(angle), y: radius * Math.sin(angle) });
  });
  return out;
}

export class SimulationClient {
  #worker: Worker | null = null;
  #generation = 0;
  #ids: string[] = [];
  #listener: (update: SimUpdate) => void;
  positions = new Map<string, Point>();
  settled = true;

  constructor(listener: (update: SimUpdate) => void) {
    this.#listener = listener;
    if (typeof Worker !== 'undefined') {
      this.#worker = new Worker(new URL('./sim.worker.ts', import.meta.url), { type: 'module' });
      this.#worker.onmessage = (event: MessageEvent<SimOut>) => this.#receive(event.data);
    }
  }

  /**
   * Avvia (o riavvia) la simulazione. I nodi con una posizione nota la mantengono come
   * punto di partenza; gli altri partono a spirale dal centro.
   */
  start(
    nodes: readonly { id: string; r: number }[],
    width: number,
    height: number,
    instant: boolean,
  ) {
    this.#generation++;
    this.#ids = nodes.map((n) => n.id);
    const seeds = seedPositions(nodes);
    const input: SimNodeIn[] = nodes.map((n) => {
      const p = this.positions.get(n.id) ?? seeds.get(n.id);
      return { id: n.id, r: n.r, ...(p ? { x: p.x, y: p.y } : {}) };
    });
    const next = new Map<string, Point>();
    for (const n of input) {
      next.set(n.id, { x: n.x ?? 0, y: n.y ?? 0 });
    }
    this.positions = next;
    if (!this.#worker) {
      const ring = ringLayout(
        0,
        nodes.map((n) => n.r),
      );
      nodes.forEach((n, i) => this.positions.set(n.id, ring[i] ?? { x: 0, y: 0 }));
      this.settled = true;
      this.#listener({ positions: this.positions, settled: true });
      return;
    }
    this.settled = false;
    const message: SimIn = {
      type: 'start',
      generation: this.#generation,
      nodes: input,
      width,
      height,
      instant,
    };
    this.#worker.postMessage(message);
  }

  stop(): void {
    this.#worker?.postMessage({ type: 'stop' } satisfies SimIn);
    this.settled = true;
  }

  dispose(): void {
    this.#worker?.terminate();
    this.#worker = null;
  }

  #receive(msg: SimOut): void {
    if (msg.generation !== this.#generation) {
      return;
    }
    const p = msg.positions;
    this.#ids.forEach((id, i) => {
      this.positions.set(id, { x: p[i * 2] ?? 0, y: p[i * 2 + 1] ?? 0 });
    });
    this.settled = msg.type === 'end';
    this.#listener({ positions: this.positions, settled: this.settled });
  }
}
