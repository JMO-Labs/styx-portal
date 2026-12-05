// Login backdrop: a perspective sea under a Bayer-dithered sky (soft sun + drifting clouds).
// Every wave line is one depth slice of the same surface; focal length comes from the height, so a
// wider page shows more sea, never a stretched one. Colours: --sea-line, --sea-dot, --sea-sun, --background.
const BAYER = [0,32,8,40,2,34,10,42,48,16,56,24,50,18,58,26,12,44,4,36,14,46,6,38,60,28,52,20,62,30,54,22,
  3,35,11,43,1,33,9,41,51,19,59,27,49,17,57,25,15,47,7,39,13,45,5,37,63,31,55,23,61,29,53,21];

const hash = (x: number, y: number) => {
  let h = (x * 374761393 + y * 668265263) ^ 0x5bd1e995;
  h = Math.imul(h ^ (h >>> 13), 1274126177);
  return ((h ^ (h >>> 16)) >>> 0) / 4294967296;
};
const vn = (x: number, y: number) => { // smooth value noise
  const xi = Math.floor(x), yi = Math.floor(y), fx = x - xi, fy = y - yi;
  const sx = fx * fx * (3 - 2 * fx), sy = fy * fy * (3 - 2 * fy);
  const a = hash(xi, yi), b = hash(xi + 1, yi), c = hash(xi, yi + 1), d = hash(xi + 1, yi + 1);
  return a + (b - a) * sx + (c - a) * sy + (a - b - c + d) * sx * sy;
};
const fbm = (x: number, y: number) => .55 * vn(x, y) + .3 * vn(x * 2.1 + 5.2, y * 2.1 + 1.3) + .15 * vn(x * 4.3 + 9.1, y * 4.3 + 7.7);

// Height field in world metres: directional swells at slowed deep-water speeds. [wavelength, angle, amplitude]
const SWELL = ([[9, -.25, .16], [6.3, .35, .1], [4.4, -.6, .06], [3.1, .15, .04], [2.2, .8, .025], [1.5, -.35, .015]] as const)
  .map(([L, a, A], i) => { const k = 6.283 / L; return { kx: k * Math.sin(a), kz: k * Math.cos(a), A, w: Math.sqrt(9.81 * k) * .25, p: i * 1.7 }; });
export const sea = (X: number, Z: number, t: number) => {
  let h = 0;
  for (const s of SWELL) h += s.A * Math.sin(s.kx * X + s.kz * Z - s.w * t + s.p);
  return h;
};

const LINES = 110, HORIZON = .5, CELL = 5, AMP = .95, SUN = { x: .16, y: .2, r: .3 };
const css = (v: string) => getComputedStyle(document.documentElement).getPropertyValue(v).trim();

/** Mounts the animated sea on `canvas` (sized to its parent). Returns a cleanup. */
export function mountLoginSea(canvas: HTMLCanvasElement): () => void {
  const cx = canvas.getContext("2d"), host = canvas.parentElement;
  if (!cx || !host || typeof ResizeObserver === "undefined") return () => {};
  const reduce = window.matchMedia?.("(prefers-reduced-motion: reduce)");
  const sky = document.createElement("canvas");
  let W = 0, H = 0, dpr = 1, px = CELL, cols = 0, rows = 0, sunV = new Float32Array(0), lastSky = -1e9, raf = 0;
  let col = { line: "", dot: "", sun: "", bg: "" };

  function bake() { // sun intensity per dither cell: small solid core, soft halo
    px = Math.round(CELL * dpr);
    const hz = H * HORIZON - 14 * dpr, sx = W * SUN.x, sy = H * SUN.y, R = H * SUN.r;
    cols = Math.ceil(W / px); rows = Math.max(0, Math.ceil(hz / px)); sunV = new Float32Array(cols * rows);
    for (let r = 0; r < rows; r++) for (let k = 0; k < cols; k++) {
      const d = Math.hypot(k * px - sx, r * px - sy) / R;
      if (d < 1) sunV[r * cols + k] = d < .2 ? .8 : Math.pow((1 - d) / .8, 2) * .7;
    }
    sky.width = W; sky.height = H; lastSky = -1e9;
    col = { line: css("--sea-line"), dot: css("--sea-dot"), sun: css("--sea-sun"), bg: css("--background") };
  }

  // Clouds drift ~3 px/s, so the sky is redrawn ~8x/s, not every frame.
  function paintSky(t: number) {
    const x = sky.getContext("2d")!, hz = H * HORIZON - 14 * dpr, k0 = 1 / (260 * dpr), k1 = 1 / (95 * dpr);
    const sun = new Path2D(), cloud = new Path2D();
    const dot = (P: Path2D, X: number, Y: number, r: number) => { P.moveTo(X + r, Y); P.arc(X, Y, r, 0, 6.283); };
    x.clearRect(0, 0, W, H);
    for (let r = 0; r < rows; r++) {
      const Y = r * px, edge = Math.min(1, (hz - Y) / (40 * dpr)), low = Math.min(1, (hz - Y) / (H * .22));
      for (let k = 0; k < cols; k++) {
        const X = k * px, s = sunV[r * cols + k]! * edge, th = (BAYER[(r % 8) * 8 + (k % 8)]! + .5) / 64;
        if (s > th) { dot(sun, X + px / 2, Y + px / 2, 1.1 * dpr); continue; } // sun in front of the clouds
        if (s > .5) continue;
        const c = Math.max(0, Math.min(1, (fbm(X * k0 - t * .012, Y * k1 + t * .002) - .5) / .26)) * .85 * low * edge;
        if (c > th) dot(cloud, X + px / 2, Y + px / 2, dpr);
      }
    }
    x.fillStyle = col.dot; x.fill(cloud);
    x.fillStyle = col.sun; x.fill(sun);
  }

  function draw(ms: number) {
    const t = reduce?.matches ? 0 : ms / 1000;
    if (ms - lastSky > 120) { paintSky(t); lastSky = ms; }
    cx!.clearRect(0, 0, W, H);
    cx!.drawImage(sky, 0, 0);
    // Camera Hc m above the water; rows far to near, each filled below so nearer water hides farther water.
    // The nearest rows start below the screen, so lines run off the bottom edge.
    const top = H * HORIZON, Hc = 1.2, z0 = 2, zN = z0 * .45, zF = 70, f = (H - top) * z0 / Hc, step = 4 * dpr, mid = W / 2;
    cx!.strokeStyle = col.line; cx!.fillStyle = col.bg;
    for (let i = LINES - 1; i >= 0; i--) {
      const d = i / (LINES - 1), Z = zN + (zF - zN) * Math.pow(d, 2.4), near = 1 - d;
      cx!.beginPath();
      for (let X = -step; X <= W + step; X += step) {
        const y = top + f * (Hc - sea((X - mid) * Z / f, Z, t) * AMP) / Z;
        if (X < 0) cx!.moveTo(X, y); else cx!.lineTo(X, y);
      }
      cx!.globalAlpha = 1; cx!.lineTo(W + step, H + 4); cx!.lineTo(-step, H + 4); cx!.closePath(); cx!.fill();
      cx!.globalAlpha = .12 + .8 * Math.pow(near, 1.4); cx!.lineWidth = (.45 + .9 * near) * dpr; cx!.stroke();
    }
    cx!.globalAlpha = 1;
  }

  const loop = (ms: number) => { draw(ms); raf = reduce?.matches || document.hidden ? 0 : requestAnimationFrame(loop); };
  const kick = () => { cancelAnimationFrame(raf); raf = requestAnimationFrame(loop); };
  const resize = () => {
    const r = host.getBoundingClientRect(); dpr = window.devicePixelRatio || 1;
    canvas.width = W = Math.max(1, Math.round(r.width * dpr)); canvas.height = H = Math.max(1, Math.round(r.height * dpr));
    bake(); kick();
  };
  const ro = new ResizeObserver(resize); ro.observe(host);
  const mo = new MutationObserver(resize); mo.observe(document.documentElement, { attributes: true, attributeFilter: ["class"] });
  document.addEventListener("visibilitychange", kick);
  return () => { cancelAnimationFrame(raf); ro.disconnect(); mo.disconnect(); document.removeEventListener("visibilitychange", kick); };
}
