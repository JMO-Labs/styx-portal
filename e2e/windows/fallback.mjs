// WebRTC that cannot connect ends on WebSockets, and Auto picks a codec this browser decodes well.
//   STYX_URL=http://host:8443/ STYX_AUTH=<file user:pass> node windows/fallback.mjs [case]
// Leaves the workstation in the transport it found it in.
import { chromium } from '@playwright/test';
import { readFileSync } from 'node:fs';

const URL_ = process.env.STYX_URL;
const [username, password] = readFileSync(process.env.STYX_AUTH, 'utf8').trim().split(/[:\n]/);
const auth = 'Basic ' + Buffer.from(`${username}:${password}`).toString('base64');
const origin = new URL(URL_).origin;
const status = async () => (await (await fetch(new URL('api/status', URL_), { headers: { authorization: auth } })).json()).current_mode;
const set = async (mode) => {
  if (await status() === mode) return;
  const r = await fetch(new URL('api/switch', URL_), { method: 'POST', headers: { authorization: auth, 'content-type': 'application/json' }, body: JSON.stringify({ mode, auto: true }) });
  if (!r.ok) throw new Error(`switch to ${mode}: ${r.status}`);
};

async function page({ args = [], init } = {}) {
  const b = await chromium.launch({ executablePath: '/usr/bin/google-chrome', headless: true, args: [`--unsafely-treat-insecure-origin-as-secure=${origin}`, '--no-sandbox', ...args] });
  const c = await b.newContext({ httpCredentials: { username, password }, viewport: { width: 1280, height: 800 } });
  if (init) await c.addInitScript(init);
  const p = await c.newPage(); const log = [];
  p.on('console', (m) => log.push(m.text()));
  return { b, p, log };
}
const note = (p) => p.locator('#styx-rtc-note');
const drawn = (p) => p.waitForFunction(() => { const c = [...document.querySelectorAll('canvas')].find((x) => x.width > 600); return c && window.webrtcInput?.inputAttached; }, null, { timeout: 30000 });

/** The page says why, streams over WebSockets, and offers the way back. */
async function falls(opts) {
  await set('webrtc');
  const { b, p } = await page(opts);
  try {
    const t = Date.now(); await p.goto(URL_);
    await note(p).filter({ hasText: 'Streaming over WebSockets' }).waitFor({ timeout: 40000 });
    await drawn(p); const ms = Date.now() - t, mode = await status();
    if (mode !== 'websockets') throw new Error(`mode is ${mode}`);
    if (!await p.getByRole('button', { name: 'Try WebRTC again' }).isVisible()) throw new Error('no way back offered');
    return { ms };
  } finally { await b.close(); }
}

const cases = {
  /** No WebRTC in the browser at all (a policy or an extension took it away). */
  blocked: () => falls({ init: () => { delete window.RTCPeerConnection; delete window.webkitRTCPeerConnection; } }),
  /** The network passes no media: only proxied UDP allowed, and there is no proxy. */
  'no-path': () => falls({ args: ['--force-webrtc-ip-handling-policy=disable_non_proxied_udp', '--webrtc-ip-handling-policy=disable_non_proxied_udp'] }),
  /** No connectivity check is ever answered: the connection keeps trying, neither up nor failed. */
  hang: () => falls({ init: () => {
    const P = RTCPeerConnection.prototype, set = P.setRemoteDescription;
    P.setRemoteDescription = function (d) { return set.call(this, { type: d.type, sdp: d.sdp.replace(/^a=ice-pwd:.*$/gm, 'a=ice-pwd:' + 'x'.repeat(32)) }); };
  } }),
  /** "Try WebRTC again" really goes back, and a network that works by then stays on WebRTC. */
  async 'way-back'() {
    await set('websockets');
    const { b, p } = await page({ init: () => { if (!sessionStorage.getItem('seeded')) { sessionStorage.setItem('seeded', '1'); sessionStorage.setItem('styx_rtc_fell', 'stuck'); } } });
    try {
      await p.goto(URL_); await p.getByRole('button', { name: 'Try WebRTC again' }).click({ timeout: 30000 });
      await p.waitForFunction(() => { const v = document.querySelector('video'); return v && v.videoWidth > 0 && v.currentTime > 0; }, null, { timeout: 40000 });
      await p.waitForTimeout(14000);
      if (await status() !== 'webrtc') throw new Error('left WebRTC though it works');
      return { note: await note(p).count() };
    } finally { await b.close(); }
  },
  /** A working WebRTC page is never moved. */
  async healthy() {
    await set('webrtc'); const { b, p } = await page();
    try { await p.goto(URL_); await p.waitForTimeout(25000); const mode = await status(), notes = await note(p).count();
      if (mode !== 'webrtc' || notes) throw new Error(`mode ${mode}, ${notes} notices`); return { mode }; } finally { await b.close(); }
  },
  /** A browser that opens on AV1, remembered as its best, and has no hardware for it moves to H.264
   *  on the live stream, and opens on H.264 the next time. Needs an engine that offers both. */
  async 'auto-codec'() {
    await set('websockets');
    const { b, p, log } = await page({ init: () => { if (!localStorage.getItem('styx_codec_best')) localStorage.setItem('styx_codec_best', 'av1enc'); } });
    const moves = () => log.filter((l) => l.includes('[styx] auto codec')).join('; ');
    const stored = () => p.evaluate(() => localStorage.getItem((location.origin + location.pathname).replace(/[^a-zA-Z0-9._-]/g, '_') + '_encoder'));
    try {
      await p.goto(URL_); await drawn(p); await p.waitForTimeout(8000);
      const first = moves(), live = await stored();
      if (first !== '[styx] auto codec: av1enc -> h264enc' || live !== 'h264enc') throw new Error(`moves "${first}", now ${live}`);
      const shot = (await p.screenshot()).length;
      await p.reload(); await drawn(p); await p.waitForTimeout(6000);
      if (moves() !== first || await stored() !== 'h264enc') throw new Error(`after a reload: moves "${moves()}", now ${await stored()}`);
      return { move: first, shot };
    } finally { await b.close(); }
  },
};

const before = await status(); let failed = 0;
for (const [name, run] of Object.entries(cases)) {
  if (process.argv[2] && process.argv[2] !== name) continue;
  try { console.log('PASS', name, JSON.stringify(await run())); } catch (e) { failed++; console.log('FAIL', name, String(e.message || e).split('\n')[0]); }
}
await set(before);
process.exit(failed ? 1 : 0);
