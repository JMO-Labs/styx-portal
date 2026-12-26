"""Run the load-retry shim in node: a page that lost a file loads again, a running one never does."""
import shutil
import subprocess
from pathlib import Path

import pytest

SHIM = Path(__file__).resolve().parents[1] / "shim_loadretry.js"
pytestmark = pytest.mark.skipif(shutil.which("node") is None, reason="node missing")

HARNESS = r"""
const assert = require('assert'), vm = require('vm');
const html = require('fs').readFileSync(process.argv[process.argv.length - 1], 'utf8');
let t = 1e6; const kept = {};
function boot({storage = true, online = true} = {}) {
  const on = {}, p = {reloads: 0, waits: []};
  const win = {addEventListener: (k, f) => (on[k] ??= []).push(f), location: {origin: 'https://g.example', reload() { p.reloads++ }}, URL,
    navigator: {onLine: online}, Date: {now: () => t}, JSON, setTimeout: (f, ms) => { p.waits.push(ms); f() },
    sessionStorage: {getItem: k => { if (!storage) throw 1; return kept[k] ?? null }, setItem: (k, v) => { kept[k] = v }}};
  win.window = win; vm.createContext(win);
  vm.runInContext(html.slice(html.indexOf('>') + 1, html.lastIndexOf('</script>')), win);
  p.fire = (k, e) => (on[k] || []).forEach(f => f(e)); p.lose = (tagName, rel, src = 'https://g.example/assets/main.js') => p.fire('error', {target: {tagName, rel, src}});
  return p;
}
let p = boot(); p.lose('LINK', 'icon'); p.lose('IMG'); p.fire('error', {target: null});
for (const u of ['https://static.cloudflareinsights.com/beacon.min.js', 'https://g.example/cdn-cgi/challenge-platform/scripts/jsd/main.js', 'chrome-extension://x/a.js', ''])
  p.lose('SCRIPT', undefined, u);                                           // not the page's own
assert.equal(p.reloads, 0);  // the page does without
p.lose('SCRIPT'); p.lose('LINK', 'stylesheet'); assert.deepEqual([p.reloads, p.waits], [1, [500]]);  // one for all it lost
p = boot(); p.lose('LINK', 'stylesheet'); assert.deepEqual(p.waits, [1000]);
p = boot(); p.lose('SCRIPT'); assert.deepEqual(p.waits, [2000]);
p = boot(); p.lose('SCRIPT'); assert.equal(p.reloads, 0);                       // enough in a minute
t += 61000; p = boot(); p.fire('load'); p.lose('SCRIPT'); assert.equal(p.reloads, 0);  // loaded: left alone
p = boot({storage: false}); p.lose('SCRIPT'); assert.equal(p.reloads, 0);
p = boot({online: false}); p.lose('SCRIPT'); assert.equal(p.reloads, 0); p.fire('online'); assert.equal(p.reloads, 1);
"""


def test_a_page_that_lost_a_file_loads_again():
    r = subprocess.run(["node", "-e", HARNESS, "--", str(SHIM)], capture_output=True, text=True, timeout=30)
    assert r.returncode == 0, r.stderr
