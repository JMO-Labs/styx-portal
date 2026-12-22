// The streaming page posts a small picture of itself for the portal: soon after it starts, and as it closes.
//   STYX_URL=http://host:8443/ STYX_AUTH=<file user:pass> node windows/preview.mjs
// Point it at a test machine: it takes the stream over.
import { chromium } from '@playwright/test';
import { readFileSync } from 'node:fs';

const URL_ = process.env.STYX_URL;
const [username, password] = readFileSync(process.env.STYX_AUTH, 'utf8').trim().split(/[:\n]/);
const headers = { authorization: 'Basic ' + Buffer.from(`${username}:${password}`).toString('base64'), 'content-type': 'application/json' };
const mode = async () => (await (await fetch(new URL('api/status', URL_), { headers })).json()).current_mode;
const set = async (m) => { if (await mode() !== m) await fetch(new URL('api/switch', URL_), { method: 'POST', headers, body: JSON.stringify({ mode: m, auto: true }) }); };

const b = await chromium.launch({ executablePath: '/usr/bin/google-chrome', headless: true, args: [`--unsafely-treat-insecure-origin-as-secure=${new URL(URL_).origin}`, '--no-sandbox'] });
const before = await mode(); let failed = 0;
const check = (name, ok, note) => { if (!ok) failed++; console.log(ok ? 'PASS' : 'FAIL', name, JSON.stringify(note)); };

for (const m of ['websockets', 'webrtc']) {
  await set(m);
  for (const watcher of [false, true]) {
    const c = await b.newContext({ httpCredentials: { username, password }, viewport: { width: 1280, height: 800 } });
    // Recorded inside the page: the one sent as it closes is not reported to Playwright.
    await c.addInitScript(() => {
      const real = window.fetch, note = (x) => localStorage.setItem('posts', JSON.stringify([...JSON.parse(localStorage.getItem('posts') || '[]'), x]));
      window.fetch = (u, o) => {
        if (/^styx\/thumb\?/.test(u)) note({ bytes: o.body.length, jpeg: o.body[0] === 0xff && o.body[1] === 0xd8, keepalive: o.keepalive });
        const r = real(u, o);
        if (/^styx\/thumb\?/.test(u)) r.then((x) => localStorage.setItem('status', x.status), () => {});
        return r;
      };
    });
    const posts = () => p.evaluate(() => ({ posts: JSON.parse(localStorage.getItem('posts') || '[]'), status: localStorage.getItem('status') }));
    const p = await c.newPage();
    await p.goto(URL_ + (watcher ? '?role=viewer' : '')); await p.waitForTimeout(20000);
    const live = (await posts()).posts.length;
    // Another page of the same origin, which streams nothing.
    await p.goto(new URL('api/status', URL_).href); await p.waitForTimeout(1000);
    const end = await posts();
    const good = end.status === '204' && end.posts.every((x) => x.jpeg) && end.posts.at(-1).keepalive;
    if (watcher) check(`${m} watcher posts nothing`, end.posts.length === 0, end);
    else check(`${m} posts at the start and at the end`, live === 1 && end.posts.length === 2 && good, { live, ...end });
    await c.close();
  }
}
await set(before); await b.close();
process.exit(failed ? 1 : 0);
