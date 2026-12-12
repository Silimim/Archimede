import { describe, expect, it } from 'vitest';
import { bounds, fitCamera, neighbor, ringLayout, toScreen } from './layout';

const dist = (a: { x: number; y: number }, b: { x: number; y: number }) =>
  Math.hypot(a.x - b.x, a.y - b.y);

describe('layout', () => {
  it('i satelliti non si sovrappongono né toccano il nucleo', () => {
    const radii = Array.from({ length: 40 }, (_, i) => 30 + (i % 3) * 10);
    const pts = ringLayout(100, radii);
    expect(pts).toHaveLength(40);
    pts.forEach((p, i) => {
      expect(Math.hypot(p.x, p.y)).toBeGreaterThan(100 + (radii[i] ?? 0));
      for (let j = i + 1; j < pts.length; j++) {
        expect(dist(p, pts[j] ?? p)).toBeGreaterThan((radii[i] ?? 0) + (radii[j] ?? 0) - 0.01);
      }
    });
  });

  it('il primo satellite parte dall’alto', () => {
    const [first] = ringLayout(50, [20, 20, 20]);
    expect(first?.x).toBeCloseTo(0);
    expect(first?.y).toBeLessThan(0);
    expect(ringLayout(50, [])).toEqual([]);
  });

  it('la camera fa entrare tutto nella vista', () => {
    const b = bounds([
      { x: -500, y: 0, r: 50 },
      { x: 500, y: 0, r: 50 },
    ]);
    expect(b).toEqual({ minX: -550, minY: -50, maxX: 550, maxY: 50 });
    const cam = fitCamera(b, 800, 600, 50);
    expect(cam.k).toBeCloseTo(700 / 1100);
    expect(toScreen({ x: -550, y: 0 }, cam, 800, 600).x).toBeCloseTo(50);
    expect(fitCamera(bounds([{ x: 0, y: 0, r: 10 }]), 800, 600).k).toBe(1);
    expect(bounds([])).toEqual({ minX: 0, minY: 0, maxX: 0, maxY: 0 });
  });

  it('le frecce scelgono la bolla più vicina nella direzione', () => {
    const c = [
      { id: 'destra', p: { x: 100, y: 10 } },
      { id: 'lontana', p: { x: 300, y: 0 } },
      { id: 'sopra', p: { x: 0, y: -100 } },
      { id: 'diagonale', p: { x: 60, y: 200 } },
    ];
    const origin = { x: 0, y: 0 };
    expect(neighbor(origin, c, 'right')).toBe('destra');
    expect(neighbor(origin, c, 'up')).toBe('sopra');
    expect(neighbor(origin, c, 'down')).toBe('diagonale');
    expect(neighbor(origin, c, 'left')).toBeNull();
  });
});
