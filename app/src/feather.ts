// The hero feather from the mockup: a shaft with barbs, drawn in once.

const NS = 'http://www.w3.org/2000/svg';

type Point = [number, number];

export function createFeather(): SVGSVGElement {
  const svg = document.createElementNS(NS, 'svg');
  svg.setAttribute('class', 'feather');
  svg.setAttribute('viewBox', '0 0 400 330');
  svg.setAttribute('aria-hidden', 'true');

  // quadratic shaft
  const P0: Point = [70, 320];
  const P1: Point = [170, 200];
  const P2: Point = [360, 22];
  const at = (t: number, i: 0 | 1) => (1 - t) * (1 - t) * P0[i] + 2 * (1 - t) * t * P1[i] + t * t * P2[i];
  const slope = (t: number, i: 0 | 1) => 2 * (1 - t) * (P1[i] - P0[i]) + 2 * t * (P2[i] - P1[i]);

  let lastDelay = 0;
  const add = (d: string, cls: string, length: number, delay: number) => {
    const path = document.createElementNS(NS, 'path');
    path.setAttribute('d', d);
    path.setAttribute('class', `${cls} draw`);
    path.style.setProperty('--len', String(length));
    path.style.setProperty('--d', `${delay}s`);
    svg.appendChild(path);
    lastDelay = Math.max(lastDelay, delay);
  };

  add(`M${P0.join(',')} Q${P1.join(',')} ${P2.join(',')}`, 'shaft', 420, 0);

  const N = 34;
  for (let i = 0; i < N; i++) {
    const t = 0.24 + (0.74 * i) / (N - 1);
    const x = at(t, 0);
    const y = at(t, 1);
    const tx = slope(t, 0);
    const ty = slope(t, 1);
    const m = Math.hypot(tx, ty);
    const ux = tx / m;
    const uy = ty / m;
    const nx = -uy;
    const ny = ux;
    const env = Math.sin((Math.PI * (i + 1.5)) / (N + 2)); // vane outline
    for (const side of [1, -1]) {
      const len = (side === 1 ? 78 : 58) * env + 6;
      const ex = x + side * nx * len + ux * len * 0.75;
      const ey = y + side * ny * len + uy * len * 0.75;
      const cx = x + side * nx * len * 0.55 + ux * len * 0.15;
      const cy = y + side * ny * len * 0.55 + uy * len * 0.15;
      add(
        `M${x.toFixed(1)} ${y.toFixed(1)} Q${cx.toFixed(1)} ${cy.toFixed(1)} ${ex.toFixed(1)} ${ey.toFixed(1)}`,
        'barb',
        Math.ceil(len * 1.3),
        0.25 + i * 0.018,
      );
    }
  }

  // Once it has been drawn, pin it. Otherwise the draw-in would replay every
  // time the Play page is shown again.
  window.setTimeout(() => svg.classList.add('drawn'), (lastDelay + 0.9) * 1000 + 200);

  return svg;
}
