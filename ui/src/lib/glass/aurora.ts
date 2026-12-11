/**
 * Sfondo "aurora" (§12.1) e texture del finto vetro (§12.3, tier Bilanciato).
 *
 * L'aurora è descritta da pochi fuochi di colore. Da questa descrizione si generano:
 * - il gradiente CSS dello sfondo (`--aurora`), statico;
 * - una texture sfocata e saturata a bassa risoluzione (`--aurora-blur-img`), renderizzata
 *   **una sola volta** per tema e dimensione: pannelli e bolle la mostrano allineata alla
 *   loro posizione, così il vetro sembra sfocare lo sfondo senza alcun blur live;
 * - una grana finissima (`--noise-img`) che evita il banding dei gradienti.
 */

export type ThemeName = 'dark' | 'light';

/** Un fuoco di colore: centro e raggi in frazioni della finestra, colore sRGB. */
export interface AuroraBlob {
  x: number;
  y: number;
  rx: number;
  ry: number;
  rgb: readonly [number, number, number];
  alpha: number;
  /** Fine della sfumatura (0–1 del raggio). */
  fade: number;
}

export interface AuroraSpec {
  base: readonly [number, number, number];
  blobs: readonly AuroraBlob[];
}

export const AURORA: Readonly<Record<ThemeName, AuroraSpec>> = {
  dark: {
    base: [20, 19, 36],
    blobs: [
      { x: 0.12, y: 0.08, rx: 0.62, ry: 0.62, rgb: [92, 64, 196], alpha: 0.55, fade: 0.72 },
      { x: 0.88, y: 0.9, rx: 0.58, ry: 0.6, rgb: [24, 132, 160], alpha: 0.48, fade: 0.72 },
      { x: 0.72, y: 0.12, rx: 0.42, ry: 0.4, rgb: [38, 88, 190], alpha: 0.36, fade: 0.7 },
      { x: 0.24, y: 0.95, rx: 0.4, ry: 0.36, rgb: [170, 60, 150], alpha: 0.24, fade: 0.7 },
    ],
  },
  light: {
    base: [238, 240, 248],
    blobs: [
      { x: 0.1, y: 0.06, rx: 0.6, ry: 0.6, rgb: [188, 176, 255], alpha: 0.7, fade: 0.72 },
      { x: 0.9, y: 0.92, rx: 0.58, ry: 0.6, rgb: [150, 220, 230], alpha: 0.65, fade: 0.72 },
      { x: 0.74, y: 0.1, rx: 0.42, ry: 0.4, rgb: [176, 200, 255], alpha: 0.55, fade: 0.7 },
      { x: 0.22, y: 0.96, rx: 0.4, ry: 0.36, rgb: [255, 196, 228], alpha: 0.5, fade: 0.7 },
    ],
  },
};

function rgba(rgb: readonly [number, number, number], alpha: number): string {
  return `rgb(${rgb[0]} ${rgb[1]} ${rgb[2]} / ${alpha})`;
}

/**
 * Gradiente CSS dell'aurora. Le sfumature finiscono sullo stesso colore a opacità zero
 * (non su `transparent`) per evitare aloni grigi, come nella versione su canvas.
 */
export function auroraCss(spec: AuroraSpec, baseAlpha = 1): string {
  const layers = spec.blobs.map(
    (b) =>
      `radial-gradient(${pct(b.rx)} ${pct(b.ry)} at ${pct(b.x)} ${pct(b.y)}, ` +
      `${rgba(b.rgb, b.alpha)}, ${rgba(b.rgb, 0)} ${pct(b.fade)})`,
  );
  layers.push(`linear-gradient(${rgba(spec.base, baseAlpha)}, ${rgba(spec.base, baseAlpha)})`);
  return layers.join(', ');
}

function pct(v: number): string {
  return `${Math.round(v * 1000) / 10}%`;
}

/** Disegna l'aurora su un contesto 2D di dimensioni `w`×`h`. */
export function paintAurora(ctx: CanvasRenderingContext2D, spec: AuroraSpec, w: number, h: number) {
  ctx.fillStyle = rgba(spec.base, 1);
  ctx.fillRect(0, 0, w, h);
  for (const b of spec.blobs) {
    ctx.save();
    ctx.translate(b.x * w, b.y * h);
    ctx.scale(b.rx * w, b.ry * h);
    const g = ctx.createRadialGradient(0, 0, 0, 0, 0, 1);
    g.addColorStop(0, rgba(b.rgb, b.alpha));
    g.addColorStop(b.fade, rgba(b.rgb, 0));
    ctx.fillStyle = g;
    ctx.fillRect(-1, -1, 2, 2);
    ctx.restore();
  }
}

/** Sfocatura a box in tre passate (≈ gaussiana) su un buffer RGBA, sul posto. */
export function boxBlur(data: Uint8ClampedArray, w: number, h: number, radius: number): void {
  if (radius < 1) {
    return;
  }
  const tmp = new Float32Array(data.length);
  for (let pass = 0; pass < 3; pass++) {
    blurAxis(data, tmp, w, h, radius, true);
    blurAxis(data, tmp, w, h, radius, false);
  }
}

function blurAxis(
  data: Uint8ClampedArray,
  tmp: Float32Array,
  w: number,
  h: number,
  r: number,
  horizontal: boolean,
): void {
  const lines = horizontal ? h : w;
  const len = horizontal ? w : h;
  const step = horizontal ? 4 : w * 4;
  const span = 2 * r + 1;
  for (let line = 0; line < lines; line++) {
    const start = horizontal ? line * w * 4 : line * 4;
    for (let c = 0; c < 4; c++) {
      let acc = 0;
      for (let i = -r; i <= r; i++) {
        const idx = Math.min(len - 1, Math.max(0, i));
        acc += data[start + idx * step + c] ?? 0;
      }
      for (let i = 0; i < len; i++) {
        tmp[start + i * step + c] = acc / span;
        const out = Math.max(0, i - r);
        const inn = Math.min(len - 1, i + r + 1);
        acc += (data[start + inn * step + c] ?? 0) - (data[start + out * step + c] ?? 0);
      }
    }
    for (let i = 0; i < len; i++) {
      const p = start + i * step;
      for (let c = 0; c < 4; c++) {
        data[p + c] = tmp[p + c] ?? 0;
      }
    }
  }
}

/** Satura i colori di un buffer RGBA (1 = invariato), come `saturate()` di CSS. */
export function saturate(data: Uint8ClampedArray, amount: number): void {
  for (let i = 0; i < data.length; i += 4) {
    const r = data[i] ?? 0;
    const g = data[i + 1] ?? 0;
    const b = data[i + 2] ?? 0;
    const l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    data[i] = l + (r - l) * amount;
    data[i + 1] = l + (g - l) * amount;
    data[i + 2] = l + (b - l) * amount;
  }
}

/** Lato lungo della texture sfocata: basso, perché una texture sfocata non ha dettagli. */
const BLUR_TEXTURE_LONG_SIDE = 256;

function canvas(w: number, h: number): HTMLCanvasElement {
  const c = document.createElement('canvas');
  c.width = w;
  c.height = h;
  return c;
}

/**
 * Texture sfocata dell'aurora per il finto vetro, come URL `data:` (consentito dalla CSP,
 * a differenza di `blob:`). Emula `blur(24px) saturate(160%)` dei pannelli in tier Alto.
 */
export function renderBlurTexture(spec: AuroraSpec, viewW: number, viewH: number): string {
  const scale = BLUR_TEXTURE_LONG_SIDE / Math.max(viewW, viewH, 1);
  const w = Math.max(16, Math.round(viewW * scale));
  const h = Math.max(16, Math.round(viewH * scale));
  const c = canvas(w, h);
  const ctx = c.getContext('2d');
  if (!ctx) {
    return 'none';
  }
  paintAurora(ctx, spec, w, h);
  const image = ctx.getImageData(0, 0, w, h);
  boxBlur(image.data, w, h, Math.max(1, Math.round(24 * scale)));
  saturate(image.data, 1.6);
  ctx.putImageData(image, 0, 0);
  return `url("${c.toDataURL('image/png')}")`;
}

/** Grana finissima, generata una volta (deterministica). */
export function renderNoise(size = 128): string {
  const c = canvas(size, size);
  const ctx = c.getContext('2d');
  if (!ctx) {
    return 'none';
  }
  const image = ctx.createImageData(size, size);
  let seed = 1337;
  for (let i = 0; i < image.data.length; i += 4) {
    seed = (seed * 1664525 + 1013904223) >>> 0;
    const v = seed >>> 24;
    image.data[i] = v;
    image.data[i + 1] = v;
    image.data[i + 2] = v;
    image.data[i + 3] = 255;
  }
  ctx.putImageData(image, 0, 0);
  return `url("${c.toDataURL('image/png')}")`;
}

let noiseCache: string | null = null;
const blurCache = new Map<string, string>();

/**
 * Applica l'aurora del tema al documento: gradiente CSS, texture sfocata e grana. La
 * texture viene rigenerata solo se tema o proporzioni della finestra cambiano molto
 * (la dimensione esatta non conta: è stirata con `background-size`).
 */
export function applyAurora(root: HTMLElement, theme: ThemeName, viewW: number, viewH: number) {
  const spec = AURORA[theme];
  root.style.setProperty('--aurora', auroraCss(spec));
  root.style.setProperty('--aurora-translucent', auroraCss(spec, 0.55));
  root.style.setProperty('--vw', `${viewW}px`);
  root.style.setProperty('--vh', `${viewH}px`);
  const aspect = Math.round((viewW / Math.max(viewH, 1)) * 4) / 4;
  const key = `${theme}:${aspect}`;
  let blur = blurCache.get(key);
  if (!blur) {
    blur = renderBlurTexture(spec, viewW, viewH);
    blurCache.set(key, blur);
  }
  root.style.setProperty('--aurora-blur-img', blur);
  noiseCache ??= renderNoise();
  root.style.setProperty('--noise-img', noiseCache);
}
