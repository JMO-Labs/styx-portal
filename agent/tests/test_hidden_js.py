"""Run the hidden-tab shim in node: no new density while hidden, a real change soon after."""
import shutil
import subprocess
from pathlib import Path

import pytest

SHIM = Path(__file__).resolve().parents[1] / "shim_hidden.js"
pytestmark = pytest.mark.skipif(shutil.which("node") is None, reason="node missing")

HARNESS = r"""
const assert = require('assert'), vm = require('vm');
const html = require('fs').readFileSync(process.argv[process.argv.length - 1], 'utf8');
function boot(hidden) {
  let t = 1000; const live = {dpr: 1, w: 2560, h: 1440}, on = [];
  const doc = {hidden, addEventListener(e, f) { on.push(f) }};
  class Scr { get width() { return live.w } get height() { return live.h } }
  const win = {document: doc, screen: new Scr(), Date: {now: () => t}, String, Object};
  win.window = win; vm.createContext(win);
  vm.runInContext('Object.defineProperty(this,"devicePixelRatio",{configurable:true,get:__dpr})', Object.assign(win, {__dpr: () => live.dpr}));
  vm.runInContext(html.slice(html.indexOf('>') + 1, html.lastIndexOf('</script>')), win);
  return {live, tick(ms) { t += ms }, hide(h) { doc.hidden = h; on.forEach(f => f()) },
    get() { return [vm.runInContext('devicePixelRatio', win), win.screen.width, win.screen.height].join() }};
}
const A = '1,2560,1440', B = '2,1728,1117';
let p = boot(false); const laptop = () => Object.assign(p.live, {dpr: 2, w: 1728, h: 1117}), monitor = () => Object.assign(p.live, {dpr: 1, w: 2560, h: 1440});
assert.strictEqual(p.get(), A);
p.hide(true); laptop(); p.tick(60000); assert.strictEqual(p.get(), A);            // hidden: held
p.hide(false); assert.strictEqual(p.get(), A); p.tick(400); monitor(); assert.strictEqual(p.get(), A);   // back, late to settle
p.tick(5000); assert.strictEqual(p.get(), A);
p.hide(true); laptop(); p.hide(false); p.tick(1600); assert.strictEqual(p.get(), B);  // moved for real meanwhile
monitor(); assert.strictEqual(p.get(), A);                                        // visible: follows at once
p = boot(true); assert.strictEqual(p.get(), A); laptop(); assert.strictEqual(p.get(), B);  // opened hidden: nothing to hold
p.hide(false); assert.strictEqual(p.get(), B);
"""


def test_a_hidden_tab_keeps_its_density():
    r = subprocess.run(["node", "-e", HARNESS, "--", str(SHIM)], capture_output=True, text=True, timeout=30)
    assert r.returncode == 0, r.stderr
