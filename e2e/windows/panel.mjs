// Windows agent side panel check: operate every control and report what the page sent and
// whether the stream survived it.
// usage: STYX_URL=http://host:8443/ STYX_AUTH=/path/to/file(user:pass) node e2e/windows/panel.mjs
// Point it at a test machine: it connects as the controller and changes its settings, in a
// browser profile of its own. Exits non-zero when a control throws or loses the picture; one the
// server hides or locks is listed as SKIP, to be compared with the agent's settings. What the engine did with each message is read from its log, not here.
import { chromium } from '@playwright/test';
import { readFileSync } from 'fs';

const URL = process.env.STYX_URL;
const [USER, PASS] = readFileSync(process.env.STYX_AUTH, 'utf8').trim().split(/[:\n]/);
const b = await chromium.launch({ executablePath: process.env.CHROME || '/usr/bin/google-chrome', headless: true,
  args: [`--unsafely-treat-insecure-origin-as-secure=${new globalThis.URL(URL).origin}`, '--no-sandbox',
    '--use-fake-device-for-media-stream', '--use-fake-ui-for-media-stream'] });
const c = await b.newContext({ httpCredentials: { username: USER, password: PASS }, viewport: { width: 1500, height: 1000 },
  permissions: ['microphone', 'camera', 'clipboard-read', 'clipboard-write'] });
const p = await c.newPage();
let errors = [];
p.on('pageerror', (e) => errors.push(e.message.slice(0, 160)));
await p.addInitScript(() => {
  self.__sent = [];
  const keep = (d) => { if (typeof d === 'string' && !/^(m2?,|p,|_|CLIENT_|cfe|cr$|START|kr)/.test(d)) self.__sent.push(d.slice(0, 220)); };
  const ws = WebSocket.prototype.send; WebSocket.prototype.send = function (d) { keep(d); return ws.apply(this, arguments); };
  const wk = Worker.prototype.postMessage; Worker.prototype.postMessage = function (m) { keep(m && m.data); return wk.apply(this, arguments); };
  if (self.RTCDataChannel) { const dc = RTCDataChannel.prototype.send; RTCDataChannel.prototype.send = function (d) { keep(d); return dc.apply(this, arguments); }; }
});
const ready = () => p.waitForFunction(() => window.webrtcInput && window.webrtcInput.inputAttached, null, { timeout: 40000 });
await p.goto(URL); await ready(); await p.waitForTimeout(4000);
p.on('websocket', () => { drop(); });

// The picture right of the panel: a blank stream compresses to almost nothing.
const picture = async () => (await p.screenshot({ clip: { x: 500, y: 0, width: 1000, height: 1000 } })).length;
/** The picture's own size: the playing video's, else the largest canvas's. */
const frameSize = () => p.evaluate(() => { const v = document.querySelector('video'); if (v && v.videoWidth && v.currentTime > 0) return `${v.videoWidth}x${v.videoHeight}`;
  const c = [...document.querySelectorAll('canvas')].sort((a, z) => z.width * z.height - a.width * a.height)[0]; return `${c.width}x${c.height}`; });
/** Run `act`, then wait for the picture to be `want`. */
const sized = (act, want) => async () => {
  const note = await act(); if (note.startsWith('MISSING') || note.startsWith('DISABLED')) return note;
  const t0 = Date.now(); while (Date.now() - t0 < 8000 && await frameSize() !== want) await p.waitForTimeout(100);
  const got = await frameSize(); return got === want ? `${want} in ${Date.now() - t0} ms` : `THREW picture is ${got}, not ${want}`;
};
// A connection the page opens after the first is a dropped stream.
let dropped = 0; const drop = () => { dropped++; };
const rows = [];
async function step(name, act, settle = 2500) {
  errors = []; dropped = 0; await p.evaluate(() => { self.__sent = []; });
  let note = '';
  try { note = (await act()) || ''; } catch (e) { note = 'THREW ' + e.message.split('\n')[0].slice(0, 140); }
  await p.waitForTimeout(settle);
  const sent = await p.evaluate(() => [...new Set(self.__sent)]).catch(() => []);
  const bytes = await picture();
  const ok = !note.startsWith('THREW') && bytes > 15000 && !errors.length && !dropped;
  const skip = ok && /^(MISSING|DISABLED)/.test(note);
  if (!skip) rows.push(ok);
  console.log(`${skip ? 'SKIP' : ok ? 'PASS' : 'FAIL'} ${name} ${JSON.stringify({ note, bytes, sent: sent.slice(0, 4).map((m) => m.replace(/^SETTINGS,.*/, 'SETTINGS')), errors, dropped })}`);
}
/** Open one section of the panel; `id` is a control it holds once open. */
const section = async (t, id) => {
  if (await p.locator(id).count()) return;
  await p.evaluate((t) => { [...document.querySelectorAll('.sidebar-section-header')].find((h) => h.innerText.trim().toLowerCase() === t.toLowerCase()).click(); }, t);
  await p.locator(id).first().waitFor({ timeout: 5000 });
};
const usable = async (sel) => { const l = p.locator(sel).first(); if (!await l.count()) return 'MISSING'; return await l.isDisabled() || await l.getAttribute('aria-disabled') === 'true' ? 'DISABLED' : ''; };
p.setDefaultTimeout(8000);
const toggle = (id) => async () => { const u = await usable(id); if (u) return u; const l = p.locator(id); const a = await l.getAttribute('aria-checked'); await l.click(); await p.waitForTimeout(300); return `${a}->${await l.getAttribute('aria-checked')}`; };
const pick = (id, v) => async () => { const u = await usable(id); if (u) return u; const l = p.locator(id); const a = await l.inputValue(); await l.selectOption(v); return `${a}->${await l.inputValue()}`; };
const slide = (id, v) => async () => { const u = await usable(id); if (u) return u; const l = p.locator(id); const a = await l.inputValue(); await l.fill(String(v)); return `${a}->${await l.inputValue()}`; };
const button = (re) => async () => { const l = p.getByRole('button', { name: re }).first(); if (!await l.count()) return 'MISSING'; if (await l.isDisabled()) return 'DISABLED'; await l.click(); return ''; };
const twice = async (name, act, settle = 2500) => { await step(`${name} (1)`, act, settle); await step(`${name} (2)`, act, settle); };

await p.locator('.toggle-handle').first().click(); await p.waitForTimeout(800);
await section('Video Settings', '#streamModeSelect');
await step('baseline', async () => 'mode ' + await p.locator('#streamModeSelect').inputValue()); await p.waitForTimeout(500);
const encoders = await p.locator('#encoderSelect option:not([disabled])').evaluateAll((o) => o.map((x) => x.value));
const first = encoders.length ? await p.locator('#encoderSelect').inputValue() : '';
if (!encoders.length) await step('encoder', async () => 'MISSING');
for (const e of encoders.filter((e) => e !== first)) await step(`encoder ${e}`, pick('#encoderSelect', e), 5000);
if (encoders.length > 1) await step(`encoder back to ${first}`, pick('#encoderSelect', first), 5000);
const span = (id) => p.locator(id).evaluate((e) => [+e.min, +e.max, +e.value]);
for (const [name, id] of [['framerate', '#framerateSlider'], ['video bitrate', '#videoBitrateSlider'], ['paint-over crf', '#videoPaintoverCRFSlider'], ['paint-over burst', '#videoPaintoverBurstSlider']]) {
  const u = await usable(id); if (u) { await step(name, async () => u); continue; }
  const [lo, hi, was] = await span(id);
  await step(`${name} min`, slide(id, lo)); await step(`${name} max`, slide(id, hi)); await step(`${name} restore`, slide(id, was));
}
await step('rate control crf', pick('#rateControlSelect', 'crf'), 4000); await step('rate control cbr', pick('#rateControlSelect', 'cbr'), 4000);
for (const id of ['videoFullColorToggle', 'videoStreamingModeToggle', 'useCpuToggle', 'cpuEncodeThreadingToggle']) await twice(id, toggle('#' + id), 4000);


await section('Screen Settings', '#antiAliasingToggle'); await p.waitForTimeout(500);
for (const id of ['antiAliasingToggle', 'hideOnBlurToggle', 'useBrowserCursorsToggle', 'rawPointerMotionToggle', 'keyboardKeysOnlyToggle', 'hidpiToggle', 'forceAlignedResolutionToggle']) await twice(id, toggle('#' + id));
await step('ui scaling 150%', pick('#uiScalingSelect', '144'), 4000); await step('ui scaling 100%', pick('#uiScalingSelect', '96'), 4000);
await step('preset 1280x720', sized(pick('#resolutionPresetSelect', '1280x720'), '1280x720'));
await step('preset 1920x1080', sized(pick('#resolutionPresetSelect', '1920x1080'), '1920x1080'));
await step('manual 1366x768', sized(async () => { await p.locator('#manualWidthInput').fill('1366'); await p.locator('#manualHeightInput').fill('768'); return button(/Set Manual Resolution/)(); }, '1366x768'));
await twice('scale locally', button(/Scale Locally/)); await step('reset to window', sized(button(/Reset to Window/), '1500x1000'));


await section('Audio Settings', '#audioBitrateSlider'); await p.waitForTimeout(500);
{ const [lo, hi, was] = await span('#audioBitrateSlider'); for (const v of [lo, hi, was]) await step(`audio bitrate ${v}`, slide('#audioBitrateSlider', v)); }
for (const id of ['#audioInputSelect', '#audioOutputSelect']) await step(id, async () => { const u = await usable(id); return u || 'options ' + await p.locator(id + ' option').count(); });


await section('Stats', '#statsStripToggle'); await twice('stats over stream', toggle('#statsStripToggle'));
await section('Clipboard', '#clipboardUpToggle'); await p.waitForTimeout(500);
for (const id of ['clipboardUpToggle', 'clipboardDownToggle', 'clipboardSeamlessToggle', 'enableBinaryClipboardToggle']) await twice(id, toggle('#' + id));
await step('clipboard text', async () => { await p.locator('#dashboardClipboardTextarea').fill('styx panel check'); await p.locator('#dashboardClipboardTextarea').blur(); });

await section('Gamepads', '#touchGamepadToggle'); await p.waitForTimeout(500); await twice('touch gamepad', toggle('#touchGamepadToggle')); await twice('rumble', button(/Vibrate|Rumble/));
await section('Shortcuts', '#keyboardShortcutsToggle'); await twice('shortcuts active', toggle('#keyboardShortcutsToggle'));

for (const n of ['Audio Stream', 'Microphone', 'Webcam', 'Gamepad Input']) await twice(n, button(new RegExp(`(Enable|Disable) ${n}`)), 4000);
await step('video stream off', async () => { await button(/Disable Video Stream/)(); await p.waitForTimeout(3000); return button(/Enable Video Stream/)(); }, 5000);
console.log(`${rows.filter(Boolean).length}/${rows.length}`);
await b.close(); process.exit(rows.every(Boolean) ? 0 : 1);
