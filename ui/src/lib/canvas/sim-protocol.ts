/** Messaggi tra la UI e il worker della simulazione. */

export interface SimNodeIn {
  id: string;
  r: number;
  /** Posizione nota (da una simulazione precedente), per non rimescolare la costellazione. */
  x?: number;
  y?: number;
}

export type SimIn =
  | {
      type: 'start';
      generation: number;
      nodes: SimNodeIn[];
      width: number;
      height: number;
      /** Calcola subito il risultato finale (movimento ridotto). */
      instant: boolean;
    }
  | { type: 'stop' };

export type SimOut = {
  type: 'tick' | 'end';
  generation: number;
  /** x, y alternati, nell'ordine dei nodi inviati. */
  positions: Float32Array;
};
