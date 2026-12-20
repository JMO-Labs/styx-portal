// Windows agent stream checks: the pointer the server draws, touch input, and game mode.
// usage: STYX_URL=http://host:8443/ STYX_AUTH=/path/to/file(user:pass) node e2e/windows/checks.mjs [case...]
// Cases: first-picture, touch-cursor, touch-game, desktop-game, live-cursor, takeover, resize, rotate (default: all). Exits non-zero
// on a failure. first-picture checks a cold start: run it when no viewer has been connected for the
// privacy hold (2 min by default), so the connect switches the console to the virtual display.
// Point it at a test machine: each case connects as the controller and moves the remote pointer.
import { chromium } from '@playwright/test';
import { readFileSync } from 'fs';

const URL = process.env.STYX_URL;
const [USER, PASS] = readFileSync(process.env.STYX_AUTH, 'utf8').trim().split(/[:\n]/);
const CHROME = process.env.CHROME || '/usr/bin/google-chrome';

async function open(phone) {
  const b = await chromium.launch({ executablePath: CHROME, headless: true,
    args: [`--unsafely-treat-insecure-origin-as-secure=${new globalThis.URL(URL).origin}`, '--no-sandbox'] });
  const size = phone ? { width: 900, height: 600 } : { width: 1500, height: 860 };
  const c = await b.newContext({ httpCredentials: { username: USER, password: PASS }, viewport: size,
    hasTouch: phone, isMobile: phone });
  const p = await c.newPage();
  await p.goto(URL);
  await p.waitForFunction(() => window.webrtcInput && window.webrtcInput.inputAttached, null, { timeout: 40000 });
  // Record what the page sends, over either transport, and hide the page's own cursor so a
  // pointer in the picture can only be the server's.
  await p.evaluate(() => {
    self.__sent = [];
    const keep = (d) => { if (typeof d === 'string' && /^(SET_NATIVE_CURSOR_RENDERING|p,|m2?,)/.test(d)) self.__sent.push(d); };
    const ws = WebSocket.prototype.send; WebSocket.prototype.send = function (d) { keep(d); return ws.apply(this, arguments); };
    const wk = Worker.prototype.postMessage; Worker.prototype.postMessage = function (m) { keep(m && m.data); return wk.apply(this, arguments); };
    const dc = self.RTCDataChannel && RTCDataChannel.prototype.send;
    if (dc) RTCDataChannel.prototype.send = function (d) { keep(d); return dc.apply(this, arguments); };
    const d = window.webrtcInput.cursorDiv; d.style.setProperty('display', 'none', 'important');
  });
  await p.waitForTimeout(4000);
  return { b, p, size };
}

/** Mean absolute difference (0-255) of two screenshots of one region, decoded by the browser. */
async function diff(p, a, b) {
  return p.evaluate(async ([x, y]) => {
    const px = async (s) => { const bm = await createImageBitmap(await (await fetch('data:image/png;base64,' + s)).blob());
      const c = new OffscreenCanvas(bm.width, bm.height); const g = c.getContext('2d'); g.drawImage(bm, 0, 0);
      return g.getImageData(0, 0, bm.width, bm.height).data; };
    const [u, v] = [await px(x), await px(y)]; let t = 0;
    for (let i = 0; i < u.length; i += 4) t += Math.abs(u[i] - v[i]) + Math.abs(u[i + 1] - v[i + 1]) + Math.abs(u[i + 2] - v[i + 2]);
    return t / (u.length / 4) / 3;
  }, [a.toString('base64'), b.toString('base64')]);
}

/** True when moving the pointer away from `at` changes the picture there: the server drew it. */
async function pointerDrawn(p, at, away, move) {
  const clip = { x: at.x - 2, y: at.y - 2, width: 16, height: 22 };
  await move(away); await p.waitForTimeout(800);
  await move(at); await p.waitForTimeout(1200);
  const here = await p.screenshot({ clip });
  await move(away); await p.waitForTimeout(1200);
  const gone = await p.screenshot({ clip });
  const d = await diff(p, here, gone);
  return { drawn: d > 6, diff: +d.toFixed(1) };
}

const CASES = {
  async 'first-picture'() {
    const { b, p } = await open(false);
    try {
      // A still desktop: a picture only arrives if the capture gets one without anything moving.
      const t0 = Date.now();
      while (Date.now() - t0 < 10000) {
        const shot = await p.screenshot({ type: 'png' });
        if (shot.length > 40000) return { pass: Date.now() - t0 < 5000, ms: Date.now() - t0 };
        await p.waitForTimeout(150);
      }
      return { pass: false, ms: null };
    } finally { await b.close(); }
  },
  async 'touch-cursor'() {
    const { b, p } = await open(true);
    try {
      const tap = (q) => p.touchscreen.tap(q.x, q.y);
      const r = await pointerDrawn(p, { x: 450, y: 300 }, { x: 150, y: 450 }, tap);
      const asks = (await p.evaluate(() => self.__sent)).filter((m) => m.startsWith('SET_NATIVE')).length;
      // A touch-only page asks at connect; taps must not ask again.
      return { pass: r.drawn && asks <= 1, ...r, asks };
    } finally { await b.close(); }
  },
  async 'touch-game'() {
    const { b, p } = await open(true);
    try {
      await p.evaluate(() => window.webrtcInput.enterGamingMode()); await p.waitForTimeout(1500);
      await p.evaluate(() => { self.__sent = []; });
      await p.touchscreen.tap(300, 200); await p.waitForTimeout(600); await p.touchscreen.tap(600, 400); await p.waitForTimeout(800);
      const sent = await p.evaluate(() => self.__sent);
      const locked = await p.evaluate(() => !!document.pointerLockElement);
      const abs = new Set(sent.filter((m) => m.startsWith('m,')).map((m) => m.split(',').slice(1, 3).join(',')));
      return { pass: !locked && abs.size >= 2 && !sent.some((m) => m.startsWith('m2,')), locked, positions: [...abs] };
    } finally { await b.close(); }
  },
  async 'desktop-game'() {
    const { b, p } = await open(false);
    try {
      await p.mouse.click(700, 600); await p.waitForTimeout(1500);
      await p.evaluate(() => { self.__sent = []; window.webrtcInput.enterGamingMode(); });
      await p.mouse.click(710, 610); await p.waitForTimeout(2500);
      const sent = await p.evaluate(() => self.__sent);
      const last = sent.filter((m) => /^(p,|SET_NATIVE)/.test(m)).pop();
      const locked = await p.evaluate(() => !!document.pointerLockElement);
      return { pass: locked && /,1$/.test(last || ''), locked, last };
    } finally { await b.close(); }
  },
  async 'live-cursor'() {
    const { b, p } = await open(false);
    try {
      await p.mouse.click(700, 600); await p.waitForTimeout(1500);
      await p.evaluate(() => window.webrtcInput.send('SET_NATIVE_CURSOR_RENDERING,1'));
      const r = await pointerDrawn(p, { x: 400, y: 300 }, { x: 1100, y: 650 }, (q) => p.mouse.move(q.x, q.y));
      await p.evaluate(() => window.webrtcInput.send('SET_NATIVE_CURSOR_RENDERING,0'));
      return { pass: r.drawn, ...r };
    } finally { await b.close(); }
  },
  async takeover() {
    // A busy desktop; a phone asks, takes over, and the desktop takes it back.
    const a = await open(false);
    const b = await chromium.launch({ executablePath: CHROME, headless: true,
      args: [`--unsafely-treat-insecure-origin-as-secure=${new globalThis.URL(URL).origin}`, '--no-sandbox'] });
    try {
      // Input in the gateway's first 5 s on a socket is connect noise, not use: act after it.
      await a.p.waitForTimeout(5500);
      await a.p.mouse.click(700, 600);
      const c = await b.newContext({ httpCredentials: { username: USER, password: PASS },
        viewport: { width: 900, height: 600 }, hasTouch: true, isMobile: true });
      const p = await c.newPage();
      await p.goto(URL);
      const ask = p.locator('[aria-labelledby="styx-tk-h"]');
      await ask.waitFor({ timeout: 20000 });
      const asked = (await ask.textContent()) || '';
      const t0 = Date.now();
      await p.getByRole('button', { name: 'Take over' }).click();
      await a.p.locator('[aria-labelledby="styx-tk-h"]').waitFor({ timeout: 15000 });
      const moved = (await a.p.locator('[aria-labelledby="styx-tk-h"]').textContent()) || '';
      await p.waitForFunction(() => window.webrtcInput && window.webrtcInput.inputAttached, null, { timeout: 40000 });
      const tookMs = Date.now() - t0;
      await p.waitForTimeout(2000); // past the gateway's take-over guard
      await a.p.getByRole('button', { name: 'Take back' }).click();
      await p.locator('[aria-labelledby="styx-tk-h"]').waitFor({ timeout: 15000 });
      await a.p.waitForFunction(() => window.webrtcInput && window.webrtcInput.inputAttached, null, { timeout: 40000 });
      const pass = /^In use on /.test(asked) && /^Moved to /.test(moved);
      return { pass, asked: asked.slice(0, 40), moved: moved.slice(0, 40), tookMs };
    } finally { await b.close(); await a.b.close(); }
  },
  async resize() {
    // A size the display does not offer gets a new display at that exact size; the picture
    // keeps coming. The host's layout is checked from the agent log (`follows the page`).
    const { b, p } = await open(false);
    try {
      await p.setViewportSize({ width: 1300, height: 700 });
      const t0 = Date.now();
      let alive = false;
      await p.waitForTimeout(1500);
      while (Date.now() - t0 < 10000 && !alive) {
        alive = (await p.screenshot({ type: 'png' })).length > 40000;
        if (!alive) await p.waitForTimeout(250);
      }
      const ms = Date.now() - t0;
      await p.waitForTimeout(5000); // the size report and the display swap
      const after = (await p.screenshot({ type: 'png' })).length > 40000;
      return { pass: alive && after, ms };
    } finally { await b.close(); }
  },
  async rotate() {
    // A phone turned a quarter: the display offers the turned size, so it switches in place.
    const { b, p } = await open(true);
    try {
      await p.setViewportSize({ width: 600, height: 900 });
      await p.waitForTimeout(3000);
      const t0 = Date.now();
      let alive = false;
      while (Date.now() - t0 < 5000 && !alive) {
        alive = (await p.screenshot({ type: 'png' })).length > 20000;
        if (!alive) await p.waitForTimeout(250);
      }
      return { pass: alive, ms: Date.now() - t0 };
    } finally { await b.close(); }
  },
};

let failed = 0;
for (const name of process.argv.slice(2).length ? process.argv.slice(2) : Object.keys(CASES)) {
  if (!CASES[name]) { console.log(`unknown case ${name}`); failed++; continue; }
  const r = await CASES[name]().catch((e) => ({ pass: false, error: String(e).slice(0, 200) }));
  if (!r.pass) failed++;
  console.log(`${r.pass ? 'PASS' : 'FAIL'} ${name} ${JSON.stringify(r)}`);
}
process.exit(failed ? 1 : 0);
