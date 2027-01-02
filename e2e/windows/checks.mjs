// Windows agent stream checks: the pointer the server draws, touch input, and game mode.
// usage: STYX_URL=http://host:8443/ STYX_AUTH=/path/to/file(user:pass) node e2e/windows/checks.mjs [case...]
// Cases: first-picture, autoplay, refresh, touch-cursor, touch-game, desktop-game, live-cursor, takeover, resize, resize-stock, rotate,
// second-screen (default: all). Exits non-zero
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
    const keep = (d) => { if (typeof d === 'string' && /^(SET_NATIVE_CURSOR_RENDERING|p,|m2?,|tc,)/.test(d)) self.__sent.push(d); };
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

/** A server that gives the session a touchscreen takes the fingers themselves, and draws no pointer for them. */
const contacts = (p) => p.evaluate(() => !!window.webrtcInput.touch);

/** What a finger does to the desktop: it opens a menu where it rests, or swipes the lock screen away. */
async function fingerLands(p) {
  const clip = { x: 250, y: 100, width: 400, height: 350 };
  const touch = await p.context().newCDPSession(p);
  const send = (type, ...touchPoints) => touch.send('Input.dispatchTouchEvent', { type, touchPoints });
  const before = await p.screenshot({ clip });
  await send('touchStart', { x: 450, y: 250 }); await p.waitForTimeout(1500);
  await send('touchEnd'); await p.waitForTimeout(1500);
  const menu = await diff(p, before, await p.screenshot({ clip }));
  if (menu > 3) { await p.touchscreen.tap(60, 500); return { landed: true, menu: +menu.toFixed(1) }; }
  await send('touchStart', { x: 450, y: 500 });
  for (let y = 480; y >= 60; y -= 20) { await send('touchMove', { x: 450, y }); await p.waitForTimeout(16); }
  await send('touchEnd'); await p.waitForTimeout(2000);
  const swiped = await diff(p, before, await p.screenshot({ clip }));
  return { landed: swiped > 6, menu: +menu.toFixed(1), swiped: +swiped.toFixed(1) };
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
  /** A page nobody clicked yet plays (Chrome refuses sound there): no button, and a click brings the sound. */
  async autoplay() {
    const b = await chromium.launch({ executablePath: CHROME, headless: true, args: ['--no-sandbox',
      `--unsafely-treat-insecure-origin-as-secure=${new globalThis.URL(URL).origin}`] });
    try {
      const c = await b.newContext({ httpCredentials: { username: USER, password: PASS }, viewport: { width: 1500, height: 860 } });
      const p = await c.newPage();
      // Noted inside the page: any evaluate counts as a click and would lift the refusal.
      await p.addInitScript(() => { self.__seen = []; setInterval(() => { const v = document.querySelector('video#stream');
        if (v && v.srcObject) self.__seen.push({ paused: v.paused, muted: v.muted, t: v.currentTime, button: document.body.innerText.includes('Play Stream') }); }, 250); });
      await p.goto(URL); await p.waitForTimeout(6000);
      await p.mouse.click(500, 300); await p.waitForTimeout(1000);
      const seen = await p.evaluate(() => self.__seen);
      if (!seen.length) return { pass: true, note: 'WebSockets: a canvas, which no policy holds' };
      const before = seen.at(-8), after = seen.at(-1);
      return { pass: before.muted && !before.paused && before.t > 0 && !before.button && !after.paused && !after.muted, before, after };
    } finally { await b.close(); }
  },
  /** A refresh joins the running capture on a still screen: the picture is back at once. */
  async refresh() {
    const { b, p } = await open(false);
    try {
      // A slow refresh says which step of the WebRTC connection it waited on.
      await p.addInitScript(() => {
        const steps = self.__steps = [], Peer = self.RTCPeerConnection;
        const note = (s) => steps.push(`${Math.round(performance.now())} ${s}`);
        self.RTCPeerConnection = class extends Peer {
          constructor(...a) {
            super(...a); note('peer');
            this.addEventListener('track', (e) => note(`track ${e.track.kind}`));
            this.addEventListener('iceconnectionstatechange', () => note(`ice ${this.iceConnectionState}`));
            this.addEventListener('connectionstatechange', () => note(`connection ${this.connectionState}`));
          }
        };
      });
      const t0 = Date.now(); p.reload({ waitUntil: 'commit' }).catch(() => {}); await p.waitForTimeout(100);
      while (Date.now() - t0 < 10000) {
        const lit = await p.evaluate(() => [...document.querySelectorAll('video,canvas')].some((e) => {
          if ((e.videoWidth || e.width) < 320 || !e.getBoundingClientRect().width) return false;
          const c = new OffscreenCanvas(64, 40), g = c.getContext('2d'); g.drawImage(e, 0, 0, 64, 40);
          const d = g.getImageData(0, 0, 64, 40).data; return d.some((v, i) => i % 4 < 3 && v > 20);
        })).catch(() => false);
        const ms = Date.now() - t0;
        if (lit) return ms < 2000 ? { pass: true, ms } : { pass: false, ms, steps: await p.evaluate(() => self.__steps) };
        await p.waitForTimeout(50);
      }
      return { pass: false, ms: null };
    } finally { await b.close(); }
  },
  async 'touch-cursor'() {
    const { b, p } = await open(true);
    try {
      if (await contacts(p)) { const r = await fingerLands(p); return { pass: r.landed, ...r }; }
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
      const at = (m) => m.split(',').slice(3, 5).join(',');
      if (await contacts(p)) {
        const down = new Set(sent.filter((m) => m.startsWith('tc,') && at(m)).map(at));
        return { pass: !locked && down.size >= 2 && !sent.some((m) => m.startsWith('m2,')), locked, contacts: [...down] };
      }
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
    // arrives at that size on the same connection.
    const { b, p } = await open(false);
    try { return await followed(p, 1300, 700, 10000); } finally { await b.close(); }
  },
  async 'resize-stock'() {
    // A size every display lists (a browser fullscreen on a 720p or 1080p screen) is followed
    // like any other.
    const { b, p } = await open(false);
    try {
      const small = await followed(p, 1280, 720, 10000);
      const large = await followed(p, 1920, 1080, 10000);
      return { pass: small.pass && large.pass, small, large };
    } finally { await b.close(); }
  },
  async rotate() {
    // A phone turned a quarter: a display made portrait (or the spare from before) takes over.
    const { b, p } = await open(true);
    try { return await followed(p, 600, 900, 6000); } finally { await b.close(); }
  },
  async 'second-screen'() {
    // The dashboard's second screen: a `#display2` page streams a display of its own size,
    // extended beside the stream's, while the first page keeps its own picture.
    const { b, p } = await open(false);
    try {
      // A blank canvas reads 300x150: wait for the stream's own picture first.
      let want1 = await frameSize(p);
      for (let i = 0; i < 60 && want1.join('x') === '300x150'; i++) { await p.waitForTimeout(250); want1 = await frameSize(p); }
      const q = await p.context().newPage();
      await q.setViewportSize({ width: 1280, height: 800 });
      // Over WebSockets the page sizes its canvas before a picture: only the event tells of one.
      await q.addInitScript(() => addEventListener('selkiesStreamShown', () => { self.__shown = true; }, { once: true }));
      const t0 = Date.now();
      await q.goto(`${URL}#display2`);
      const shown = await q.waitForFunction(() => self.__shown, null, { timeout: 30000 }).then(() => true, () => false);
      const ms = Date.now() - t0;
      await q.waitForTimeout(3000);
      const [first, second] = [await frameSize(p), await frameSize(q)];
      // Resizing the second window resizes its screen, on the same connection.
      const resized = await followed(q, 1000, 700, 10000);
      // A page that vanishes without a word (a crash, a lost network) has its screen closed 30 s
      // later, after the first was resized; the first keeps its size.
      await q.evaluate(() => { navigator.sendBeacon = () => true; self.fetch = () => Promise.reject(new Error('gone')); });
      await q.close();
      const main = await followed(p, 1280, 720, 10000);
      const strayed = [];
      for (let i = 0; i < 90; i++) {
        const now = (await frameSize(p)).join('x');
        if (now !== '1280x720') strayed.push(`${now} at ${i * 400} ms`);
        await p.waitForTimeout(400);
      }
      const pass = shown && second.join('x') === '1280x800' && first.join('x') === want1.join('x') && resized.pass && main.pass && !strayed.length;
      return { pass, shown, ms, strayed: strayed.length, stray: strayed[0], want1: want1.join('x'), first: first.join('x'), second: second.join('x'), resized: resized.got, resizeMs: resized.ms, reconnects: resized.reconnects };
    } finally { await b.close(); }
  },
};

/** The picture's own size: the playing video's, else the largest canvas's. */
function frameSize(p) {
  return p.evaluate(() => {
    const v = document.querySelector('video');
    if (v && v.videoWidth && v.currentTime > 0) return [v.videoWidth, v.videoHeight];
    const c = [...document.querySelectorAll('canvas')].sort((a, z) => z.width * z.height - a.width * a.height)[0];
    return c ? [c.width, c.height] : [0, 0];
  });
}

/** Resize the page and time until the picture is that size, without a reconnect. */
async function followed(p, width, height, limit) {
  const pcs = await p.evaluate(() => (self.__pcs = 0, 0));
  await p.evaluate(() => { const P = self.RTCPeerConnection; if (P) self.RTCPeerConnection = function (...a) { self.__pcs++; return new P(...a); }; });
  await p.setViewportSize({ width, height });
  const t0 = Date.now();
  await p.waitForTimeout(50);
  // What the page asks for: its inner size in device pixels, even.
  [width, height] = await p.evaluate(() => [innerWidth, innerHeight].map((v) => Math.round(v * devicePixelRatio) & ~1));
  let got = [0, 0];
  while (Date.now() - t0 < limit) {
    got = await frameSize(p);
    if (got[0] === width && got[1] === height) break;
    await p.waitForTimeout(20);
  }
  const ms = Date.now() - t0;
  await p.waitForTimeout(3000); // a late drop shows as a new connection or a lost size
  const after = await frameSize(p);
  const reconnects = (await p.evaluate(() => self.__pcs)) - pcs;
  const pass = after[0] === width && after[1] === height && reconnects === 0 && ms < limit;
  const asked = await p.evaluate(() => (JSON.parse(localStorage.getItem('styx-last-r') || '{}').r || ''));
  return { pass, ms, want: `${width}x${height}`, got: after.join('x'), asked, reconnects };
}

let failed = 0;
for (const name of process.argv.slice(2).length ? process.argv.slice(2) : Object.keys(CASES)) {
  if (!CASES[name]) { console.log(`unknown case ${name}`); failed++; continue; }
  const r = await CASES[name]().catch((e) => ({ pass: false, error: String(e).slice(0, 200) }));
  if (!r.pass) failed++;
  console.log(`${r.pass ? 'PASS' : 'FAIL'} ${name} ${JSON.stringify(r)}`);
}
process.exit(failed ? 1 : 0);
