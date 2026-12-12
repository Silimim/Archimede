import { describe, expect, it, vi } from 'vitest';
import { FrameLoop } from './frame-loop';

function fakeScheduler() {
  let next = 1;
  const pending = new Map<number, (now: number) => void>();
  let now = 0;
  const s = {
    hiddenFlag: false,
    request: (cb: (now: number) => void) => {
      const h = next++;
      pending.set(h, cb);
      return h;
    },
    cancel: (h: number) => void pending.delete(h),
    hidden: () => s.hiddenFlag,
    pending: () => pending.size,
    /** Esegue il frame in programma. */
    frame(step = 16) {
      now += step;
      const [entry] = [...pending];
      if (!entry) return false;
      pending.delete(entry[0]);
      entry[1](now);
      return true;
    },
  };
  return s;
}

describe('loop dei frame', () => {
  it('un unico frame in programma per più task', () => {
    const s = fakeScheduler();
    const loop = new FrameLoop(s);
    loop.add(() => true);
    loop.add(() => true);
    expect(s.pending()).toBe(1);
    expect(loop.running).toBe(true);
  });

  it('si ferma da solo quando nessun task chiede altri frame', () => {
    const s = fakeScheduler();
    const loop = new FrameLoop(s);
    let left = 3;
    const task = vi.fn(() => --left > 0);
    loop.add(task);
    while (s.frame()) {
      /* esegue finché c'è un frame */
    }
    expect(task).toHaveBeenCalledTimes(3);
    expect(loop.running).toBe(false);
    expect(loop.frames).toBe(3);
  });

  it('wake riattiva un task registrato e passa il tempo trascorso', () => {
    const s = fakeScheduler();
    const loop = new FrameLoop(s);
    const dts: number[] = [];
    const task = (_now: number, dt: number) => {
      dts.push(dt);
      return false;
    };
    const remove = loop.add(task);
    s.frame();
    loop.wake(task);
    s.frame(20);
    expect(dts[0]).toBeCloseTo(16.7);
    // Dopo una pausa il dt riparte dal valore nominale.
    expect(dts[1]).toBeCloseTo(16.7);
    remove();
    loop.wake(task);
    expect(loop.running).toBe(false);
  });

  it('resta fermo con la finestra nascosta e riprende dopo', () => {
    const s = fakeScheduler();
    const loop = new FrameLoop(s);
    const states: boolean[] = [];
    loop.onStateChange((r) => states.push(r));
    loop.add(() => true);
    loop.suspend();
    expect(s.pending()).toBe(0);
    s.hiddenFlag = true;
    loop.resume();
    expect(loop.running).toBe(false);
    s.hiddenFlag = false;
    loop.resume();
    expect(loop.running).toBe(true);
    expect(states).toEqual([true, false, true]);
  });

  it('un task che fallisce non ferma gli altri', () => {
    const s = fakeScheduler();
    const loop = new FrameLoop(s);
    const error = vi.spyOn(console, 'error').mockImplementation(() => {});
    const ok = vi.fn(() => false);
    loop.add(() => {
      throw new Error('boom');
    });
    loop.add(ok);
    s.frame();
    expect(ok).toHaveBeenCalledOnce();
    expect(loop.running).toBe(false);
    error.mockRestore();
  });
});
