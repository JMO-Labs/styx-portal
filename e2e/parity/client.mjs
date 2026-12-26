// Parity client: one case against the harness's gateway.
//   node client.mjs <url> <case> <out.json>
// env: PARITY_CTL = JSON argv prefix for the harness control channel (see harness.py ctl),
//      PARITY_CHROME = chrome binary (default /usr/bin/google-chrome if present).
// Cases: connect resize busy viewer idle files kill rtc clip
import { chromium } from 'playwright';
import { execFileSync } from 'node:child_process';
import { existsSync, writeFileSync } from 'node:fs';
import { createHash, randomBytes } from 'node:crypto';

const [url, caseName, outFile] = process.argv.slice(2);
const PW = process.env.PARITY_PW;   // per-run gateway password (env, never argv)
if (!PW) { console.error('PARITY_PW not set'); process.exit(2); }
const sleep = ms => new Promise(r => setTimeout(r, ms));
const t0 = Date.now();
const log = (...a) => console.log(`[cli ${((Date.now() - t0) / 1000).toFixed(2)}]`, ...a);
const SIZES = [[2556, 1290], [1272, 1278], [1914, 948]];   // resize ladder
const ROUNDS = 7, GAP_MS = 2000, FRAME_LIMIT_S = 3;

function ctl(op, args = {}) {
  const pre = JSON.parse(process.env.PARITY_CTL);
  const b64 = Buffer.from(JSON.stringify(args)).toString('base64');
  return JSON.parse(execFileSync(pre[0], [...pre.slice(1), op, b64], { encoding: 'utf8', timeout: 60000 }));
}

const chromePath = process.env.PARITY_CHROME || (existsSync('/usr/bin/google-chrome') ? '/usr/bin/google-chrome' : undefined);
const browser = await chromium.launch({
  executablePath: chromePath,
  args: ['--autoplay-policy=no-user-gesture-required', '--disable-features=WebRtcHideLocalIpsWithMdns'],
});

// Page-side probes: stream-socket log (open/close codes, clipboard frames), decoded-frame clock,
// RTC peers. selkies opens its socket inside a blob worker, so the WebSocket probe is also
// prepended to every blob worker and reports back over a BroadcastChannel.
function wsProbe(emit, listen) {
  const Native = self.WebSocket;
  let seq = 0, last = null;
  self.WebSocket = function (u, p) {
    const w = p === undefined ? new Native(u) : new Native(u, p);
    if (String(u).includes('/api/websockets')) {
      const id = ++seq + Math.random();
      last = w;
      emit({ t: 'open', id, url: String(u), at: Date.now() });
      w.addEventListener('close', e => emit({ t: 'close', id, code: e.code, at: Date.now() }));
      w.addEventListener('message', e => {
        if (typeof e.data === 'string' && e.data.startsWith('clipboard,')) {
          try { emit({ t: 'clip', text: atob(e.data.slice(10)) }); } catch { /* binary */ }
        }
      });
    }
    return w;
  };
  Object.assign(self.WebSocket, Native);
  self.WebSocket.prototype = Native.prototype;
  listen(m => { if (m.t === 'send' && last) last.send(m.data); });
}
function pageProbe(wsProbeFn, workerPrefix) {
  self.__ws = []; self.__clip = []; self.__pcs = []; self.__last = 0; self.__n = 0;
  const bc = new BroadcastChannel('parity');
  const ingest = m => {
    if (m.t === 'open') self.__ws.push({ id: m.id, url: m.url, open: m.at, code: null, closed: 0 });
    else if (m.t === 'close') { const r = self.__ws.find(x => x.id === m.id); if (r) { r.code = m.code; r.closed = m.at; } }
    else if (m.t === 'clip') self.__clip.push(m.text);
  };
  bc.onmessage = e => ingest(e.data);
  self.__send = data => bc.postMessage({ t: 'send', data });
  wsProbeFn(ingest, () => {});
  const NW = self.Worker;
  self.Worker = function (u, o) {
    let url = u;
    try {
      if (String(u).startsWith('blob:')) {
        const x = new XMLHttpRequest(); x.open('GET', String(u), false); x.send();
        url = URL.createObjectURL(new Blob([workerPrefix + x.responseText], { type: 'text/javascript' }));
      }
    } catch { /* fall back to the original worker */ }
    return new NW(url, o);
  };
  const W = self.WritableStreamDefaultWriter;
  if (W && self.VideoFrame) {
    const write = W.prototype.write;
    W.prototype.write = function (c) {
      if (c instanceof VideoFrame && c.timestamp !== self.__ts) { self.__ts = c.timestamp; self.__n++; self.__last = Date.now(); self.__size = [c.displayWidth, c.displayHeight]; }
      return write.apply(this, arguments);
    };
  }
  const NativePC = self.RTCPeerConnection;
  if (NativePC) {
    self.RTCPeerConnection = function (...a) { const pc = new NativePC(...a); self.__pcs.push(pc); return pc; };
    self.RTCPeerConnection.prototype = NativePC.prototype;
  }
}
const WORKER_PREFIX = `(${wsProbe})((m)=>{const b=new BroadcastChannel('parity');b.postMessage(m)},(h)=>{const b=new BroadcastChannel('parity');b.onmessage=e=>h(e.data)});\n`;
const PROBE = `(${pageProbe})(${wsProbe}, ${JSON.stringify(WORKER_PREFIX)});`;

async function newViewer(viewport, hash = '') {
  const ctx = await browser.newContext({ httpCredentials: { username: 't', password: PW }, viewport: { width: viewport[0], height: viewport[1] }, deviceScaleFactor: 1 });
  await ctx.addInitScript({ content: PROBE });
  const page = await ctx.newPage();
  await page.goto(url + hash);
  return { ctx, page };
}
const ev = (page, fn, arg) => page.evaluate(fn, arg).catch(() => null);
const lastFrame = page => ev(page, () => self.__last);
const wsLog = async page => (await ev(page, () => self.__ws)) || [];

// seconds from `since` (epoch ms) to the first decoded frame at/after it, or null
async function frameAfter(page, since, limitS = 40) {
  const end = Date.now() + limitS * 1000;
  while (Date.now() < end) {
    const l = await lastFrame(page);
    if (l && l >= since) return (l - since) / 1000;
    await sleep(50);
  }
  return null;
}
// epoch ms of the first stream-socket open after `since` (waits up to waitS), else `since`
async function reconnectAfter(page, since, waitS = 4) {
  const end = Date.now() + waitS * 1000;
  while (Date.now() < end) {
    const o = (await wsLog(page)).find(w => w.open > since);
    if (o) return o.open;
    await sleep(50);
  }
  return since;
}
// seconds until a decoded frame has the size asked for, resized in place or over a new socket, or
// null. The canvas's size will not do: the page sets it before a picture comes.
async function sizeAfter(page, since, w, h, limitS = 12) {
  const end = Date.now() + limitS * 1000;
  while (Date.now() < end) {
    const s = await ev(page, () => self.__size);
    if (s && s[0] === w && s[1] === h) return (await lastFrame(page) - since) / 1000;
    await sleep(20);
  }
  return null;
}
const r2 = x => (x == null ? null : +x.toFixed(2));

async function rtcStats(page) {
  return ev(page, async () => {
    for (const pc of self.__pcs) {
      const st = await pc.getStats();
      let frames = 0, pair = null;
      st.forEach(s => {
        if (s.type === 'inbound-rtp' && s.kind === 'video') frames = s.framesDecoded || 0;
        if (s.type === 'candidate-pair' && s.nominated && s.state === 'succeeded') pair = s.remoteCandidateId;
      });
      if (pair) st.forEach(s => { if (s.type === 'remote-candidate' && s.id === pair) pair = s.candidateType; });
      if (frames || pc.connectionState === 'connected') return { state: pc.connectionState, frames, pair };
    }
    return { state: 'none', frames: 0, pair: null };
  });
}

const cases = {
  async connect() {
    const t = Date.now();
    const { page } = await newViewer(SIZES[0]);
    const f = await frameAfter(page, t);
    const open = (await wsLog(page))[0]?.open;
    const sinceOpen = open ? await frameAfter(page, open) : null;
    return { pass: sinceOpen != null && sinceOpen < FRAME_LIMIT_S, metrics: { first_frame_s: r2(f), open_to_frame_s: r2(sinceOpen), sockets_seen: (await wsLog(page)).length, frames: await ev(page, () => self.__n) } };
  },

  async resize() {
    const { page } = await newViewer(SIZES[0]);
    await frameAfter(page, t0);
    const rec = [];
    for (let r = 0; r < ROUNDS; r++) {
      for (const [w, h] of SIZES.slice(1).concat([SIZES[0]])) {
        await sleep(GAP_MS);
        const t = Date.now();
        await page.setViewportSize({ width: w, height: h });
        const f = await sizeAfter(page, t, w, h);
        const reconnect = (await wsLog(page)).some(x => x.open > t);
        rec.push({ size: `${w}x${h}`, reconnect, to_frame_s: r2(f) });
        log('resize', w, h, JSON.stringify(rec.at(-1)));
      }
    }
    const worst = Math.max(...rec.map(x => x.to_frame_s ?? 99));
    const bad = rec.filter(x => x.to_frame_s == null || x.to_frame_s > FRAME_LIMIT_S).length;
    return { pass: bad === 0, metrics: { steps: rec.length, worst_s: worst, over_limit: bad, reconnects: rec.filter(x => x.reconnect).length, detail: rec.map(x => x.to_frame_s) } };
  },

  async busy() {
    const a = await newViewer(SIZES[0]);
    await frameAfter(a.page, t0);
    // the gateway only calls the seat busy while its owner is active (real input, not in the
    // first 5 s of a socket): give tab 1 a click and a key
    await sleep(6000);
    await a.page.mouse.click(300, 300);
    await a.page.keyboard.press('Shift');
    await sleep(1000);
    const b = await newViewer(SIZES[0]);
    await sleep(8000);
    const wb = await wsLog(b.page), wa = await wsLog(a.page);
    const codes = wb.map(w => w.code);
    const firstClosed = wa.some(w => w.closed > 0);
    return { pass: codes.includes(4003) && !firstClosed, metrics: { second_tab_close_codes: codes, first_tab_closed: firstClosed } };
  },

  async viewer() {
    const a = await newViewer(SIZES[0]);
    await frameAfter(a.page, t0);
    const before = ctl('state').size;
    const v = await newViewer([1000, 700], '#shared');
    const vf = await frameAfter(v.page, t0, 20);
    const vws = (await wsLog(v.page)).map(w => w.url);
    for (const [w, h] of [[800, 600], [1100, 800], [900, 900]]) { await sleep(1500); await v.page.setViewportSize({ width: w, height: h }); }
    await sleep(3000);
    const after = ctl('state').size;
    const stayed = !(await wsLog(a.page)).some(w => w.closed > 0);
    const same = JSON.stringify(before) === JSON.stringify(after);
    return { pass: vf != null && same && stayed, metrics: { viewer_first_frame_s: r2(vf), viewer_is_role_viewer: vws.some(u => u.includes('role=viewer')), size_before: before, size_after: after, controller_stayed: stayed } };
  },

  async idle() {   // harness started with --idle 20
    const { page } = await newViewer(SIZES[0]);
    await frameAfter(page, t0);
    const open = (await wsLog(page))[0].open;
    let w = null;
    for (let i = 0; i < 70 && !w; i++) { await sleep(500); w = (await wsLog(page)).find(x => x.closed); }
    await sleep(10000);   // no reconnect after a final 4001
    const all = await wsLog(page);
    return { pass: !!w && w.code === 4001 && all.length === 1, metrics: { close_code: w?.code ?? null, closed_after_s: w ? r2((w.closed - open) / 1000) : null, sockets: all.length } };
  },

  async files() {
    const { page } = await newViewer(SIZES[0]);
    await frameAfter(page, t0);
    const buf = randomBytes(5 * 1024 * 1024), want = createHash('sha256').update(buf).digest('hex');
    const name = `parity-${Date.now()}.bin`;
    const res = await page.evaluate(async ({ b64, name }) => {
      const bin = Uint8Array.from(atob(b64), c => c.charCodeAt(0));
      const up = await fetch('api/upload', { method: 'POST', credentials: 'include', headers: { 'Content-Type': 'application/octet-stream', 'X-Upload-Path': encodeURIComponent(name) }, body: bin });
      const dl = await fetch('api/files/' + encodeURIComponent(name), { credentials: 'include' });
      const got = new Uint8Array(await dl.arrayBuffer());
      const h = await crypto.subtle.digest('SHA-256', got);
      return { up: up.status, dl: dl.status, size: got.length, sha: [...new Uint8Array(h)].map(x => x.toString(16).padStart(2, '0')).join('') };
    }, { b64: buf.toString('base64'), name });
    return { pass: res.up < 300 && res.dl === 200 && res.sha === want && res.size === buf.length, metrics: { upload_status: res.up, download_status: res.dl, bytes: res.size, identical: res.sha === want } };
  },

  async kill() {
    const { page } = await newViewer(SIZES[0]);
    await frameAfter(page, t0);
    await sleep(2000);
    const t = Date.now();
    const k = ctl('kill');
    const o = await reconnectAfter(page, t, 25);
    const f = await frameAfter(page, Math.max(o, t), 25);
    const total = f == null ? null : (Math.max(o, t) + f * 1000 - t) / 1000;
    return { pass: total != null && total <= 20, metrics: { killed: k.killed ?? null, back_s: r2(total), reconnected: o !== t } };
  },

  async rtc() {
    const { page } = await newViewer(SIZES[0]);
    let s = { state: 'none', frames: 0 };
    const t = Date.now();
    while (Date.now() - t < 25000) {
      s = (await rtcStats(page)) || s;
      if (s.state === 'connected' && s.frames > 0) break;
      await sleep(500);
    }
    return { pass: s.state === 'connected' && s.frames > 0, metrics: { state: s.state, frames_decoded: s.frames, selected_remote: s.pair, connected_after_s: r2((Date.now() - t) / 1000) } };
  },

  async clip() {
    const st = ctl('state');
    const spawns = st.spawns.map(s => ({ port: s.port, DISPLAY: s.DISPLAY, XAUTHORITY: s.XAUTHORITY }));
    const xwl = st.engine_effective !== 'rs' || st.spawns.every(s => s.DISPLAY && s.XAUTHORITY);
    const { page } = await newViewer(SIZES[0]);
    await frameAfter(page, t0);
    await sleep(1500);
    const m = { engine: st.engine_effective, seat_x11: st.x11, selkies_got_display: xwl, spawns };
    // seat -> client: wl-copy first (Wayland apps), xclip second (X11 apps)
    const tok = 'seat-' + randomBytes(4).toString('hex');
    for (const [via, cmd] of [['wl-copy', `printf %s ${tok} | wl-copy`], ['xclip', `printf %s ${tok} | xclip -selection clipboard -i`]]) {
      const r = ctl('sh', { cmd });
      const end = Date.now() + 6000;
      while (Date.now() < end && !(await ev(page, () => self.__clip)).includes(tok)) await sleep(150);
      if ((await ev(page, () => self.__clip)).includes(tok)) { m.seat_to_client = via; break; }
      m[`${via}_rc`] = r.rc; m[`${via}_out`] = (r.out || '').slice(0, 160);
    }
    // client -> seat
    const tok2 = 'cli-' + randomBytes(4).toString('hex');
    await page.evaluate(t => self.__send('cw,' + btoa(t)), tok2);
    const end = Date.now() + 6000;
    let got = '';
    while (Date.now() < end && got !== tok2) {
      await sleep(300);
      got = (ctl('sh', { cmd: 'xclip -selection clipboard -o' }).out || '').trim();
      if (got !== tok2) { const w = (ctl('sh', { cmd: 'wl-paste -n' }).out || '').trim(); if (w === tok2) { got = w; m.client_to_seat = 'wl-paste'; } }
      else m.client_to_seat = 'xclip';
    }
    if (got !== tok2) { m.client_to_seat = null; m.client_to_seat_got = got.slice(0, 120); }
    return { pass: xwl && !!m.seat_to_client && !!m.client_to_seat, metrics: m };
  },
};

let out;
try {
  if (!cases[caseName]) throw new Error('unknown case ' + caseName);
  out = await cases[caseName]();
} catch (e) {
  out = { pass: false, metrics: { error: String(e).slice(0, 300) } };
}
const result = { case: caseName, ...out };
console.log('RESULT ' + JSON.stringify(result));
if (outFile) writeFileSync(outFile, JSON.stringify(result, null, 1));
await browser.close().catch(() => {});
process.exit(0);
