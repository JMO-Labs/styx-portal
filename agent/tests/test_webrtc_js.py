"""Run the injected WebRTC shim in node with fake WebSocket/RTCPeerConnection."""
import shutil
import subprocess
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parent.parent))
import gateway_html  # noqa: E402

pytestmark = pytest.mark.skipif(shutil.which("node") is None, reason="node missing")

HARNESS = r"""
const assert = require('assert'), vm = require('vm');
const html = process.argv[process.argv.length - 1];
const body = html.slice(html.indexOf('>') + 1, html.lastIndexOf('</script>'));
const posts = [], socks = [], listeners = {}, docOn = {};
class FakeWS { constructor(u) { this.url = String(u); this.on = {}; socks.push(this) } addEventListener(e, f) { this.on[e] = f } }
class FakePC { getStats() {
  const m = new Map([
    ['t', {id: 't', type: 'transport', selectedCandidatePairId: 'p1'}],
    ['p1', {id: 'p1', type: 'candidate-pair', localCandidateId: 'l', remoteCandidateId: 'r', bytesReceived: this.rx}],
    ['l', {id: 'l', type: 'local-candidate', candidateType: 'host'}],
    ['r', {id: 'r', type: 'remote-candidate', candidateType: this.remote}]]);
  return Promise.resolve(m) } }
const win = {
  WebSocket: FakeWS, RTCPeerConnection: FakePC, crypto: {randomUUID: () => 'sid-1'},
  document: {visibilityState: 'visible', hidden: false, addEventListener(e, f) { docOn[e] = f }}, navigator: {getGamepads: () => []},
  innerWidth: 1280, innerHeight: 647, devicePixelRatio: 2, encodeURIComponent, console, Date, Math, JSON,
  addEventListener: (e, f) => { (listeners[e] = listeners[e] || []).push(f) },
  fetch: (u, o) => { posts.push([u, JSON.parse(o.body)]); return Promise.resolve() },
  setTimeout, clearTimeout, setInterval: () => 0, String, Promise,
};
win.window = win; win.self = win;
win.performance = {now: () => 412.6, getEntriesByType: () => [{responseEnd: 66.2}]};
vm.createContext(win);
vm.runInContext(body, win);
new win.WebSocket('wss://h/w/x/api/webrtc/signaling/?a=1');
new win.WebSocket('wss://h/other');
assert.strictEqual(socks[0].url, 'wss://h/w/x/api/webrtc/signaling/?a=1&styx_vid=sid-1');
assert.strictEqual(socks[1].url, 'wss://h/other');
const pc = new win.RTCPeerConnection(); pc.rx = 1000; pc.remote = 'relay';
listeners.keydown[0]({});                       // WebSockets session: shim stays inert
assert.strictEqual(posts.length, 0);
socks[0].on.open();                             // a WebRTC signaling socket opened
listeners.keydown[0]({});
listeners.selkiesStreamShown[0]({});
docOn.visibilitychange();                       // hidden meanwhile: the time would say nothing
listeners.selkiesStreamShown[0]({});
setTimeout(() => {
  assert.deepStrictEqual(posts.filter(p => p[0] === 'styx/opened'),
    [['styx/opened', {ms: 413, page_ms: 66, webrtc: true, relayed: true, signal_ms: 413}]]);
  const act = posts.filter(p => p[0] === 'styx/activity');
  assert.deepStrictEqual(act[0], ['styx/activity', {sid: 'sid-1', relay_bytes: 1000, active: true}]);
  pc.rx = 400; // counter went backwards (pair swap): total never decreases
  listeners.pointerdown[0]({});   // within 15 s: trailing, not immediate
  setTimeout(() => { assert.strictEqual(posts.filter(p => p[0] === 'styx/activity').length, 1); console.log('ok'); process.exit(0) }, 20);
}, 30);
"""


def test_webrtc_shim_tags_signaling_and_beacons():
    html = gateway_html.inject_webrtc("<head></head>", True)
    assert "styx-webrtc" in html and gateway_html.inject_webrtc("<head></head>", False) == "<head></head>"
    script = html[html.index("<script"):html.index("</head>")]
    r = subprocess.run(["node", "-e", HARNESS, script], capture_output=True, text=True, timeout=20)
    assert r.returncode == 0 and "ok" in r.stdout, r.stderr


DPI_HARNESS = r"""
const assert = require('assert'), vm = require('vm');
const html = process.argv[process.argv.length - 1];
const body = html.slice(html.indexOf('>') + 1, html.lastIndexOf('</script>'));
const posts = [], sent = [], socks = [];
class FakeWS { constructor(u) { this.on = {}; socks.push(this) } addEventListener(e, f) { this.on[e] = f } }
class FakeDC { send(m) { sent.push(m) } }
const win = {
  WebSocket: FakeWS, RTCDataChannel: FakeDC, crypto: {randomUUID: () => 'sid-1'},
  document: {visibilityState: 'visible', addEventListener() {}}, navigator: {getGamepads: () => []},
  innerWidth: 1100, innerHeight: 603, devicePixelRatio: 2, encodeURIComponent, console, Date, Math, JSON,
  addEventListener() {}, fetch: (u, o) => { posts.push([u, JSON.parse(o.body)]); return Promise.resolve() },
  setTimeout, clearTimeout, setInterval: () => 0, String, Promise, parseFloat,
};
win.window = win; win.self = win;
vm.createContext(win);
vm.runInContext(body, win);
new win.WebSocket('wss://h/w/x/api/webrtc/signaling/');
socks[0].on.open();
const dc = new win.RTCDataChannel();
const refits = () => posts.filter(p => p[0] === 'styx/refit');
setTimeout(() => {
  assert.strictEqual(refits()[0][1].dpi, undefined);       // nothing sniffed yet
  dc.send('r,1,1'); dc.send('SETTINGS,{not json'); dc.send(new Uint8Array(1));
  dc.send('SETTINGS,' + JSON.stringify({scaling_dpi: 96}));
  assert.strictEqual(sent.length, 4);                      // always forwarded
  setTimeout(() => {
    assert.strictEqual(refits().length, 2);
    assert.strictEqual(refits()[1][1].dpi, 96);
    dc.send('s,192');
    setTimeout(() => {
      assert.strictEqual(refits()[2][1].dpi, 192);
      dc.send('s,192');                                    // unchanged: no new beacon
      setTimeout(() => {
        assert.strictEqual(refits().length, 3);
        assert.deepStrictEqual([refits()[2][1].w, refits()[2][1].dpr], [1100, 2]);
        dc.send('r,1920x1080');                            // the size the page asks for is the one told
        setTimeout(() => {
          const {w, h, dpr} = refits()[3][1];
          assert.deepStrictEqual([w, h, dpr], [1920, 1080, 1]);
          dc.send('r,2446x1450');                          // 2x: any size will do
          dc.send('s,264'); dc.send('r,2446x1450,primary');  // 3x: one the seat can run it at
          dc.send('s,120'); dc.send('r,1025x770');
          assert.deepStrictEqual(sent.filter(m => m[0] === 'r').slice(-3), ['r,2446x1450', 'r,2442x1446,primary', 'r,1020x768']);
          console.log('ok'); process.exit(0);
        }, 350);
      }, 350);
    }, 350);
  }, 350);
}, 350);
"""


def test_webrtc_shim_reports_dpi_from_data_channel():
    html = gateway_html.inject_webrtc("<head></head>", True)
    script = html[html.index("<script"):html.index("</head>")]
    r = subprocess.run(["node", "-e", DPI_HARNESS, script], capture_output=True, text=True, timeout=20)
    assert r.returncode == 0 and "ok" in r.stdout, r.stderr


SUB_HARNESS = r"""
const assert = require('assert'), vm = require('vm');
const html = process.argv[process.argv.length - 1];
const [hash, ownerInit, localInit] = process.argv.slice(1, 4);
const LK = 'styx_owner:/p', ls = {};
if (localInit) ls[LK] = localInit;
const body = html.slice(html.indexOf('>') + 1, html.lastIndexOf('</script>'));
const posts = [], socks = [], listeners = {}, ss = {};
if (ownerInit) ss.styx_owner = ownerInit;
class FakeWS { constructor(u) { this.url = String(u); this.on = {}; socks.push(this) } addEventListener(e, f) { this.on[e] = f } }
const win = {
  WebSocket: FakeWS, crypto: {randomUUID: () => 'sid-1'}, location: {hash, pathname: '/p'},
  localStorage: {getItem: k => ls[k] ?? null, setItem: (k, v) => { ls[k] = v }},
  sessionStorage: {getItem: k => ss[k] ?? null, setItem: (k, v) => { ss[k] = v }},
  document: {visibilityState: 'visible', addEventListener() {}}, navigator: {getGamepads: () => []},
  innerWidth: 1100, innerHeight: 603, devicePixelRatio: 1, encodeURIComponent, console, Date, Math, JSON,
  addEventListener: (e, f) => { (listeners[e] = listeners[e] || []).push(f) },
  fetch: (u, o) => { posts.push([u, JSON.parse(o.body)]); return Promise.resolve() },
  setTimeout, clearTimeout, setInterval: () => 0, String, Promise, parseFloat,
};
win.window = win; win.self = win;
vm.createContext(win);
vm.runInContext(body, win);
new win.WebSocket('wss://h/w/x/api/webrtc/signaling/?a=1');
assert.strictEqual(ls[LK], localInit || undefined);      // no claim before the stream connects
assert.strictEqual(ss.styx_owner, ownerInit || undefined);
socks[0].on.open();
listeners.keydown[0]({});
const ownerId = localInit || ownerInit;   // the latest claim wins: the owner reconnects with a new id
const sub = /^#display\d/.test(hash) && !!ownerId;
setTimeout(() => {
  if (sub) {
    assert.strictEqual(socks[0].url, 'wss://h/w/x/api/webrtc/signaling/?a=1&styx_vid=sid-1&styx_sub=' + encodeURIComponent(ownerId));
    assert.strictEqual(ss.styx_owner, ownerInit || undefined);
    assert.strictEqual(ls[LK], localInit || undefined);   // a sub page writes neither key          // a sub page never claims ownership
    assert.strictEqual(posts.filter(p => p[0] === 'styx/refit').length, 0);
    assert.deepStrictEqual(posts.filter(p => p[0] === 'styx/activity')[0],
      ['styx/activity', {sid: ownerId, sub: 'sid-1', relay_bytes: 0, active: true}]);
    ls[LK] = 'NEW';                                        // the owner reconnected (agent restart)
    new win.WebSocket('wss://h/w/x/api/webrtc/signaling/');
    assert(socks[1].url.endsWith('&styx_sub=NEW'), socks[1].url);
  } else {
    assert(!socks[0].url.includes('styx_sub'));
    assert.strictEqual(ss.styx_owner, 'sid-1');
    assert.strictEqual(ls[LK], 'sid-1');                   // path-scoped copy for a window with no sessionStorage
    assert.strictEqual(posts.filter(p => p[0] === 'styx/refit').length, 1);
    assert.deepStrictEqual(posts.filter(p => p[0] === 'styx/activity')[0],
      ['styx/activity', {sid: 'sid-1', relay_bytes: 0, active: true}]);
  }
  console.log('ok'); process.exit(0);
}, 400);
"""


@pytest.mark.parametrize("hash_,owner,local", [("#display2-top", "OWN", ""), ("#display2", "O W", ""),
                                               ("#display2-top", "", ""), ("", "", ""), ("#other", "OWN", ""),
                                               ("#display2-top", "", "LOC"), ("#display2", "OWN", "LOC")])
def test_shim_tags_display_pages(hash_, owner, local):
    html = gateway_html.inject_webrtc("<head></head>", True)
    script = html[html.index("<script"):html.index("</head>")]
    r = subprocess.run(["node", "-e", SUB_HARNESS, hash_, owner, local, script], capture_output=True, text=True, timeout=20)
    assert r.returncode == 0 and "ok" in r.stdout, r.stderr


FALL_HARNESS = r"""
const assert = require('assert'), vm = require('vm');
const html = process.argv[process.argv.length - 1];
const body = html.slice(html.indexOf('>') + 1, html.lastIndexOf('</script>'));
const wait = (ms) => new Promise((ok) => setTimeout(ok, ms));
function boot({rtc = true, ok = true, search = '', hash = '', mode = 'webrtc', fell} = {}) {
  const posts = [], notes = [], on = {}, ss = fell ? {styx_rtc_fell: fell} : {}, socks = [], ticks = [], pcs = []; let reloads = 0;
  class WS { constructor() { this.on = {}; socks.push(this) } addEventListener(e, f) { this.on[e] = f } }
  class PC { constructor() { if (rtc === 'throws') throw new Error('policy'); this.on = {}; this.connectionState = 'new'; pcs.push(this) }
    addEventListener(e, f) { this.on[e] = f }
    offer() { this.remoteDescription = {}; this.on.signalingstatechange() }
    to(s) { this.connectionState = s; this.on.connectionstatechange() } }
  const el = () => ({style: {}, kids: [], setAttribute() {}, remove() {}, appendChild(k) { this.kids.push(k) }});
  const win = {
    WebSocket: WS, RTCPeerConnection: rtc ? PC : undefined, crypto: {randomUUID: () => 's'}, location: {origin: 'o', pathname: '/p', search, hash, reload: () => { reloads++ }},
    localStorage: {getItem: () => 'own', setItem() {}}, sessionStorage: {getItem: (k) => ss[k] ?? null, setItem: (k, v) => { ss[k] = v }, removeItem: (k) => delete ss[k]},
    document: {visibilityState: 'visible', addEventListener() {}, getElementById: () => null, createElement: el, body: {appendChild: (o) => notes.push(o)}},
    navigator: {getGamepads: () => []}, innerWidth: 1, innerHeight: 1, devicePixelRatio: 1, encodeURIComponent, console: {warn() {}}, Date, Math, JSON, Error,
    addEventListener: (e, f) => { on[e] = f }, fetch: (u, o) => { if (u === 'api/switch') posts.push(JSON.parse(o.body)); return Promise.resolve({ok, status: ok ? 200 : 403}) },
    setTimeout: (f, ms) => setTimeout(f, ms / 200), clearTimeout, setInterval: (f, ms) => { if (ms === 500) ticks.push(f); return 1 }, clearInterval() {}, String, Promise, __SELKIES_STREAMING_MODE__: mode,
  };
  win.window = win; vm.createContext(win); vm.runInContext(body, win);
  new win.WebSocket('/api/webrtc/signaling/'); socks[0].on.open();
  const advice = () => { let stopped = false; on.message({origin: 'o', data: {type: 'transportAdvice', offer: 'websockets'}, stopImmediatePropagation() { stopped = true }}); return stopped };
  return {win, posts, notes, ss, socks, pcs, advice, tick: () => ticks.forEach((f) => f()), reloads: () => reloads};
}
const WS_AUTO = [{mode: 'websockets', auto: true}];
(async () => {
  let p = boot(); new p.win.RTCPeerConnection(); p.pcs[0].offer(); await wait(120);   // never connects
  assert.deepStrictEqual(p.posts, WS_AUTO); assert.strictEqual(p.notes.length, 1); assert.strictEqual(p.reloads(), 1); assert.strictEqual(p.ss.styx_rtc_fell, 'stuck');
  p = boot(); new p.win.RTCPeerConnection(); p.pcs[0].offer(); p.pcs[0].to('connected'); await wait(120);
  assert.deepStrictEqual(p.posts, []);                                                 // connected: left alone
  new p.win.RTCPeerConnection(); p.pcs[1].offer(); await wait(120); assert.deepStrictEqual(p.posts, []);   // it worked before: one stall is no verdict
  new p.win.RTCPeerConnection(); p.pcs[2].offer(); await wait(120); assert.deepStrictEqual(p.posts, WS_AUTO);
  p = boot(); new p.win.RTCPeerConnection(); p.pcs[0].offer(); p.socks[0].on.close(); await wait(120);
  assert.deepStrictEqual(p.posts, []);                                                 // the server is gone or another device took over
  p = boot(); assert.strictEqual(p.advice(), true); assert.strictEqual(p.advice(), true); await wait(20); assert.deepStrictEqual(p.posts, WS_AUTO); // the core's verdict, once
  p = boot({rtc: false}); p.tick(); await wait(20); assert.deepStrictEqual(p.posts, WS_AUTO); assert.strictEqual(p.ss.styx_rtc_fell, 'blocked');              // no WebRTC in this browser
  p = boot({rtc: 'throws'}); assert.throws(() => new p.win.RTCPeerConnection()); await wait(20); assert.deepStrictEqual(p.posts, WS_AUTO);
  p = boot({ok: false}); p.advice(); await wait(20); assert.strictEqual(p.reloads(), 0); assert.strictEqual(p.notes.length, 2);  // refused: says so, no reload loop
  assert.strictEqual(p.win.__selkiesModeSwitching, false); assert.strictEqual(p.ss.styx_rtc_fell, undefined);
  p = boot({search: '?role=viewer'}); assert.strictEqual(p.advice(), false); assert.deepStrictEqual(p.posts, []);  // a watcher never switches the stream
  p = boot({hash: '#display2'}); assert.strictEqual(p.advice(), false);
  p = boot({mode: 'websockets', fell: 'stuck'}); p.tick(); assert.strictEqual(p.notes.length, 1);          // after the switch: why, and the way back
  const retry = p.notes[0].kids[2].kids[1]; retry.onclick(); await wait(20); assert.deepStrictEqual(p.posts, [{mode: 'webrtc', auto: true}]);
  console.log('ok'); process.exit(0);
})().catch((e) => { console.error(e); process.exit(1) });
"""


def test_webrtc_falls_back_to_websockets():
    html = gateway_html.inject_webrtc("<head></head>", True)
    script = html[html.index("<script"):html.index("</head>")]
    r = subprocess.run(["node", "-e", FALL_HARNESS, script], capture_output=True, text=True, timeout=20)
    assert r.returncode == 0 and "ok" in r.stdout, r.stderr


AUTOPLAY = r"""
const assert = require('assert'), vm = require('vm');
const html = process.argv[process.argv.length - 1];
const body = html.slice(html.indexOf('>') + 1, html.lastIndexOf('</script>'));
const on = {};
const refusal = Object.assign(new Error('no gesture'), {name: 'NotAllowedError'});
class HTMLMediaElement { constructor(id) { this.id = id; this.muted = false; this.paused = true }
  play() { if (!this.muted && !win.navigator.userActivation.isActive) return Promise.reject(refusal);
    this.paused = false; return Promise.resolve() } }
const win = { HTMLMediaElement, WebSocket: class {}, navigator: {userActivation: {isActive: false}},
  document: {addEventListener() {}}, crypto: {randomUUID: () => 'x'}, console, Date, Math, JSON, String, Promise,
  addEventListener: (e, f) => { (on[e] = on[e] || new Set()).add(f) },
  removeEventListener: (e, f) => on[e] && on[e].delete(f),
  fetch: () => Promise.resolve(), setTimeout, clearTimeout, setInterval: () => 0 };
win.window = win; vm.createContext(win); vm.runInContext(body, win);
const fire = (e) => [...(on[e] || [])].forEach((f) => { try { f({}) } catch (x) { if (x.name) throw x } });
(async () => {
  const other = new HTMLMediaElement('cam');
  await assert.rejects(other.play(), /no gesture/);          // only the stream's element
  const v = new HTMLMediaElement('stream');
  await v.play();                                            // refused with sound: plays without
  assert.deepStrictEqual([v.paused, v.muted], [false, true]);
  fire('mousedown'); assert.strictEqual(v.muted, true);      // not a gesture the browser counts yet
  win.navigator.userActivation.isActive = true;
  fire('pointerup'); assert.deepStrictEqual([v.paused, v.muted], [false, false]);
  v.muted = true; fire('pointerup'); assert.strictEqual(v.muted, true);   // the user's own mute stands
})().catch((e) => { console.error(e); process.exit(1) });
"""


def test_a_refused_autoplay_shows_the_picture_and_brings_the_sound_with_a_click():
    r = subprocess.run(["node", "-e", AUTOPLAY, "--", gateway_html.WEBRTC_JS],
                       capture_output=True, text=True, timeout=20)
    assert r.returncode == 0, r.stderr
