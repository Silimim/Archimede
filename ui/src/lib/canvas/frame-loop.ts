/**
 * L'unico loop `requestAnimationFrame` dell'interfaccia (§12.4, regola 2).
 *
 * Chi ha bisogno di lavorare a ogni frame registra un task; il task restituisce `true` se
 * vuole un altro frame. Il loop si ferma da solo quando nessun task ne chiede un altro e
 * resta fermo mentre la finestra è nascosta: a riposo non consuma CPU.
 */

export type FrameTask = (now: number, dt: number) => boolean;

interface Scheduler {
  request(cb: (now: number) => void): number;
  cancel(handle: number): void;
  hidden(): boolean;
}

const browserScheduler: Scheduler = {
  request: (cb) => requestAnimationFrame(cb),
  cancel: (h) => cancelAnimationFrame(h),
  hidden: () => typeof document !== 'undefined' && document.hidden,
};

export class FrameLoop {
  #tasks = new Set<FrameTask>();
  #wanting = new Set<FrameTask>();
  #handle: number | null = null;
  #last = 0;
  #frames = 0;
  #scheduler: Scheduler;
  #listeners = new Set<(running: boolean) => void>();

  constructor(scheduler: Scheduler = browserScheduler) {
    this.#scheduler = scheduler;
  }

  /** Il loop ha un frame in programma. */
  get running(): boolean {
    return this.#handle !== null;
  }

  /** Frame eseguiti dall'avvio (per l'overlay di debug). */
  get frames(): number {
    return this.#frames;
  }

  /** Registra un task e chiede un frame. Restituisce la funzione per rimuoverlo. */
  add(task: FrameTask): () => void {
    this.#tasks.add(task);
    this.#wanting.add(task);
    this.#schedule();
    return () => {
      this.#tasks.delete(task);
      this.#wanting.delete(task);
    };
  }

  /** Chiede un altro frame per un task già registrato (es. arrivo di nuovi dati). */
  wake(task: FrameTask): void {
    if (this.#tasks.has(task)) {
      this.#wanting.add(task);
      this.#schedule();
    }
  }

  /** Riprende dopo che la finestra torna visibile. */
  resume(): void {
    if (this.#wanting.size > 0) {
      this.#schedule();
    }
  }

  /** Sospende il frame in programma (finestra nascosta). I task restano in attesa. */
  suspend(): void {
    if (this.#handle !== null) {
      this.#scheduler.cancel(this.#handle);
      this.#handle = null;
      this.#emit();
    }
  }

  onStateChange(listener: (running: boolean) => void): () => void {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }

  #schedule(): void {
    if (this.#handle !== null || this.#scheduler.hidden()) {
      return;
    }
    this.#handle = this.#scheduler.request(this.#tick);
    this.#emit();
  }

  #tick = (now: number): void => {
    this.#handle = null;
    const dt = this.#last === 0 ? 16.7 : Math.min(now - this.#last, 100);
    this.#last = now;
    this.#frames++;
    const current = [...this.#wanting];
    this.#wanting.clear();
    for (const task of current) {
      if (!this.#tasks.has(task)) {
        continue;
      }
      let again = false;
      try {
        again = task(now, dt);
      } catch (error) {
        console.error('task di frame fallito', error);
      }
      if (again) {
        this.#wanting.add(task);
      }
    }
    if (this.#wanting.size > 0) {
      this.#schedule();
    } else {
      this.#last = 0;
      this.#emit();
    }
  };

  #emit(): void {
    for (const l of this.#listeners) {
      l(this.running);
    }
  }
}

export const frameLoop = new FrameLoop();

if (typeof document !== 'undefined') {
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) {
      frameLoop.suspend();
    } else {
      frameLoop.resume();
    }
  });
}
