"""Run the injected take-over shim in node: watching is one role on every transport."""
import shutil
import subprocess
from pathlib import Path

import pytest

SHIM = Path(__file__).resolve().parents[1] / "shim_takeover.js"
pytestmark = pytest.mark.skipif(shutil.which("node") is None, reason="node missing")

HARNESS = r"""
const assert = require('assert'), vm = require('vm'), src = require('fs').readFileSync(process.argv[process.argv.length - 1], 'utf8');
function boot(url) {
  const loc = new URL(url), socks = [], kids = []; let reloads = 0;
  const el = () => ({style: {}, children: [], setAttribute() {}, addEventListener() {}, focus() {},
    appendChild(c) { this.children.push(c); this.firstChild = this.children[0] }});
  class WS { constructor(u) { this.url = u; this.on = {}; socks.push(this) } addEventListener(e, f) { this.on[e] = f } }
  class Wk { postMessage() {} }
  const win = {WebSocket: WS, Worker: Wk, navigator: {userAgent: 'Linux'}, URLSearchParams, encodeURIComponent, EventTarget, Date, Object, String, Array,
    location: {get search() { return loc.search }, get hash() { return loc.hash }, pathname: loc.pathname, reload() { reloads++ }},
    history: {replaceState(a, b, u) { loc.href = new URL(u, loc).href }},
    document: {createElement: el, body: {appendChild(c) { kids.push(c) }}}, addEventListener(e, f) { if (e === 'DOMContentLoaded') f() }};
  win.window = win; vm.createContext(win); vm.runInContext(src, win);
  return {win, loc, socks, kids, reloads: () => reloads, open(p) { new win.WebSocket('wss://h' + p); return socks[socks.length - 1].url }};
}
const RTC = '/api/webrtc/signaling/', WSS = '/api/websockets?role=viewer';
let p = boot('https://h/s/');
assert(!p.open(RTC).includes('role=')); assert.strictEqual(p.kids.length, 0);
// refused: "Watch" reloads as a watcher
p.socks[0].on.close({code: 4003, reason: 'busy:Mac', stopImmediatePropagation() {}});
const btns = p.kids[0].children[0].children[2].children;
assert.deepStrictEqual(btns.map(b => b.textContent), ['Take over', 'Watch']);
btns[1].onclick(); assert.strictEqual(p.loc.search + p.loc.hash, '?role=viewer#shared'); assert.strictEqual(p.reloads(), 1);
// a watcher, a player link included, says so to the gateway once and to the page by its hash
for (const h of ['', '#shared', '#player2']) {
  p = boot('https://h/s/?role=viewer' + h); assert.strictEqual(p.loc.hash, '#shared');
  assert(/[?&]role=viewer/.test(p.open(RTC))); assert.strictEqual(p.open(WSS).split('role=viewer').length, 2);
}
p.socks[p.socks.length - 1].on.close({code: 4004, reason: 'moved:iPad', stopImmediatePropagation() {}});
assert.strictEqual(p.kids[1].children[0].children[2].children[0].textContent, 'Watch here');
const had = p.socks.length; new p.win.WebSocket('wss://h' + RTC); assert.strictEqual(p.socks.length, had);  // and stays quiet
// and can take control: neither the role nor the hash stays behind
p.kids[0].onclick(); assert.strictEqual(p.loc.search + p.loc.hash, '?styx_takeover=1');
"""


def test_watch_and_take_control():
    r = subprocess.run(["node", "-e", HARNESS, "--", str(SHIM)], capture_output=True, text=True, timeout=30)
    assert r.returncode == 0, r.stderr
