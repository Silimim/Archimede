/** Geometria del canvas: anelli di satelliti, adattamento alla vista, navigazione con le frecce. */

export interface Point {
  x: number;
  y: number;
}

export interface Circle extends Point {
  r: number;
}

/**
 * Dispone le bolle satellite su anelli concentrici attorno a un nucleo di raggio `coreR`
 * (coordinate relative al centro). Ogni anello si riempie finché la circonferenza basta,
 * poi si passa al successivo; gli elementi di un anello sono distribuiti in modo uniforme,
 * a partire dall'alto.
 */
export function ringLayout(coreR: number, radii: readonly number[], gap = 22): Point[] {
  const out: Point[] = [];
  let index = 0;
  let inner = coreR;
  let ring = 0;
  while (index < radii.length) {
    const maxR = Math.max(...radii.slice(index, index + 64));
    const R = inner + gap + maxR;
    const circumference = 2 * Math.PI * R;
    let used = 0;
    const members: number[] = [];
    while (index < radii.length) {
      const need = 2 * (radii[index] ?? 0) + gap;
      if (members.length > 0 && used + need > circumference) {
        break;
      }
      used += need;
      members.push(index);
      index++;
    }
    // Anelli alterni sfalsati di mezzo passo: l'insieme sembra meno "griglia".
    const offset = ring % 2 === 1 ? Math.PI / Math.max(members.length, 1) : 0;
    members.forEach((_, i) => {
      const angle = -Math.PI / 2 + offset + (2 * Math.PI * i) / members.length;
      out.push({ x: R * Math.cos(angle), y: R * Math.sin(angle) });
    });
    inner = R + maxR;
    ring++;
  }
  return out;
}

export interface Bounds {
  minX: number;
  minY: number;
  maxX: number;
  maxY: number;
}

export function bounds(circles: readonly Circle[]): Bounds {
  if (circles.length === 0) {
    return { minX: 0, minY: 0, maxX: 0, maxY: 0 };
  }
  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;
  for (const c of circles) {
    minX = Math.min(minX, c.x - c.r);
    minY = Math.min(minY, c.y - c.r);
    maxX = Math.max(maxX, c.x + c.r);
    maxY = Math.max(maxY, c.y + c.r);
  }
  return { minX, minY, maxX, maxY };
}

/** Camera che fa entrare tutto nella vista: scala `k` e punto del mondo da centrare. */
export interface Camera {
  k: number;
  x: number;
  y: number;
}

export function fitCamera(
  b: Bounds,
  width: number,
  height: number,
  padding = 48,
  maxScale = 1,
  minScale = 0.2,
): Camera {
  const w = Math.max(1, b.maxX - b.minX);
  const h = Math.max(1, b.maxY - b.minY);
  const availW = Math.max(1, width - 2 * padding);
  const availH = Math.max(1, height - 2 * padding);
  const k = Math.max(minScale, Math.min(maxScale, availW / w, availH / h));
  return { k, x: (b.minX + b.maxX) / 2, y: (b.minY + b.maxY) / 2 };
}

/** Da coordinate del mondo a coordinate della vista. */
export function toScreen(p: Point, cam: Camera, width: number, height: number): Point {
  return { x: width / 2 + (p.x - cam.x) * cam.k, y: height / 2 + (p.y - cam.y) * cam.k };
}

export type Direction = 'left' | 'right' | 'up' | 'down';

const VECTORS: Readonly<Record<Direction, Point>> = {
  left: { x: -1, y: 0 },
  right: { x: 1, y: 0 },
  up: { x: 0, y: -1 },
  down: { x: 0, y: 1 },
};

/**
 * La bolla più vicina nella direzione indicata: si scartano quelle "dietro", poi si
 * preferisce la distanza lungo la direzione penalizzando lo scarto laterale.
 */
export function neighbor(
  from: Point,
  candidates: readonly { id: string; p: Point }[],
  direction: Direction,
): string | null {
  const v = VECTORS[direction];
  let best: string | null = null;
  let bestScore = Infinity;
  for (const c of candidates) {
    const dx = c.p.x - from.x;
    const dy = c.p.y - from.y;
    const along = dx * v.x + dy * v.y;
    if (along <= 1) {
      continue;
    }
    const across = Math.abs(dx * v.y - dy * v.x);
    if (across > along * 3) {
      continue;
    }
    const score = along + across * 2;
    if (score < bestScore) {
      bestScore = score;
      best = c.id;
    }
  }
  return best;
}

/** Interpolazione lineare. */
export function lerp(a: number, b: number, t: number): number {
  return a + (b - a) * t;
}
