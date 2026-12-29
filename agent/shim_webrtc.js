<script id="styx-webrtc">(function(){
var sid;try{sid=crypto.randomUUID()}catch(e){sid=Math.random().toString(36).slice(2)+Date.now().toString(36)}
var rtc=false,pcs=[],RP=window.RTCPeerConnection,sub=false,owner='';
function own(){var o='';try{o=localStorage.getItem('styx_owner:'+location.pathname)||''}catch(e){}if(!o)try{o=sessionStorage.getItem('styx_owner')||''}catch(e){}return o}
try{if(/^#display\d/.test(location.hash)){owner=own();sub=!!owner}}catch(e){}
function claim(){if(sub)return;try{sessionStorage.setItem('styx_owner',sid)}catch(e){}try{localStorage.setItem('styx_owner:'+location.pathname,sid)}catch(e){}}
// WebRTC blocked, failing (the core's transportAdvice) or stuck connecting: say so and move to WebSockets.
var FELL='styx_rtc_fell',gone=false,ever=false,stuck=0,sigs=0,HANG=12000,view=false;try{view=/[?&]role=viewer/.test(location.search)}catch(e){}
function note(title,text,btns){var o=document.getElementById('styx-rtc-note');if(o)o.remove();o=document.createElement('div');o.id='styx-rtc-note';o.setAttribute('role','status');
o.style.cssText='position:fixed;top:16px;left:50%;transform:translateX(-50%);z-index:2147483646;max-width:min(92vw,460px);padding:14px 18px;border-radius:12px;background:#1b2130;color:#e6e9ef;font:400 14px system-ui,sans-serif;box-shadow:0 8px 32px rgba(0,0,0,.5)';
var h=document.createElement('div');h.textContent=title;h.style.fontWeight='600';var p=document.createElement('div');p.textContent=text;p.style.cssText='margin-top:4px;color:#aab2c5';o.appendChild(h);o.appendChild(p);
var r=document.createElement('div');r.style.cssText='margin-top:10px;display:flex;gap:10px';(btns||[]).forEach(function(b){var x=document.createElement('button');x.type='button';x.textContent=b[0];
x.style.cssText='min-height:36px;padding:6px 14px;border:0;border-radius:8px;color:#fff;background:'+(b[2]?'#3b5bdb':'#2b3650')+';font:inherit;cursor:pointer';x.onclick=b[1];r.appendChild(x)});
if(btns)o.appendChild(r);(document.body||document.documentElement).appendChild(o)}
function shut(){var o=document.getElementById('styx-rtc-note');if(o)o.remove()}
function mode(m){window.__selkiesModeSwitching=true;
return fetch('api/switch',{method:'POST',headers:{'Content-Type':'application/json'},credentials:'same-origin',body:JSON.stringify({mode:m,auto:true})})
.then(function(r){if(!r.ok)throw new Error('switch '+r.status);location.reload()}).catch(function(e){window.__selkiesModeSwitching=false;throw e})}
function fall(why){if(gone||sub||view)return;gone=true;console.warn('[styx] WebRTC '+why+'; switching to WebSockets');
note('WebRTC could not connect',why==='blocked'?'This browser or network does not allow it. Switching to WebSockets.':'It is blocked or unreachable from this network. Switching to WebSockets.');
try{sessionStorage.setItem(FELL,why)}catch(e){}
mode('websockets').catch(function(){try{sessionStorage.removeItem(FELL)}catch(e){}
note('WebRTC could not connect','Switching to WebSockets did not work either. Reload to try again, or ask your administrator.',[['Reload',function(){location.reload()},true],['Dismiss',shut]])})}
function retry(){mode('webrtc').catch(function(){note('Could not switch back to WebRTC','The stream stays on WebSockets.',[['Dismiss',shut]])})}
// When a WebRTC open reached each step, first time only: says where a slow open's time went.
var steps={};function step(k){try{if(!(k in steps))steps[k]=Math.round(performance.now())}catch(e){}}
function watch(pc){var t=null;if(!pc.addEventListener)return;
pc.addEventListener('signalingstatechange',function(){if(pc.remoteDescription)step('offer_ms')});
pc.addEventListener('iceconnectionstatechange',function(){if(/^(connected|completed)$/.test(pc.iceConnectionState))step('ice_ms')});
pc.addEventListener('signalingstatechange',function(){if(t||!pc.remoteDescription||pc.connectionState==='connected')return;
t=setTimeout(function(){if(pc.connectionState==='connected'||pc.connectionState==='closed'||!sigs)return;stuck++;if(stuck>=(ever?2:1))fall('stuck')},HANG)});
pc.addEventListener('connectionstatechange',function(){if(pc.connectionState==='connected'){step('link_ms');ever=true;stuck=0;clearTimeout(t)}})}
addEventListener('message',function(e){var m=e.data;if(!m||m.type!=='transportAdvice'||m.offer!=='websockets'||e.origin!==location.origin||sub||view)return;e.stopImmediatePropagation();fall('failed')});
var tries=0,probe=setInterval(function(){var m=window.__SELKIES_STREAMING_MODE__;if(!m&&++tries<60)return;clearInterval(probe);
var f=null;try{f=sessionStorage.getItem(FELL);sessionStorage.removeItem(FELL)}catch(e){}
if(m==='webrtc'&&!RP)fall('blocked');
if(f&&m==='websockets')note('Streaming over WebSockets','WebRTC could not connect from this network, so the stream was switched for you.',[['OK',shut,true],['Try WebRTC again',retry]])},500);
if(RP){window.RTCPeerConnection=class extends RP{constructor(){try{super(...arguments)}catch(e){fall('blocked');throw e}pcs.push(this);watch(this)}}}
// A browser refuses sound, and the picture with it, on a page not clicked yet (a bookmark, a direct link):
// show the picture without sound at once, and let the first click or key bring the sound.
var MP=window.HTMLMediaElement,play=MP&&MP.prototype.play;if(play)MP.prototype.play=function(){var e=this,p=play.apply(e,arguments);
if(e.id!=='stream'||e.muted||!p||!p.catch)return p;
return p.catch(function(x){if(x.name!=='NotAllowedError')throw x;var on=['pointerup','mousedown','keydown','touchend'];
function loud(){var a=navigator.userActivation;if(a&&!a.isActive)return;on.forEach(function(n){removeEventListener(n,loud,true)});e.muted=false;if(e.paused)play.call(e).catch(function(){})}
e.muted=true;on.forEach(function(n){addEventListener(n,loud,true)});return play.call(e)})};
function post(path,body){try{fetch(path,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body),keepalive:true}).catch(function(){})}catch(e){}}
// How long this open took, for the agent's log. A tab that was hidden meanwhile draws late, so it says nothing.
var seen=!document.hidden;document.addEventListener('visibilitychange',function(){seen=false});
addEventListener('selkiesStreamShown',function(){if(!seen||sub)return;var n=performance.getEntriesByType('navigation')[0],d={ms:Math.round(performance.now()),page_ms:Math.round(n?n.responseEnd:0),webrtc:rtc};
if(!rtc)return post('styx/opened',d);relay().then(function(b){d.relayed=b>0;for(var k in steps)d[k]=steps[k];post('styx/opened',d)})},{once:true});
// The size the page asked the engine for (manual, or scaled to its limits), where it said one; else the window's.
var dpi,ask;function refit(){if(rtc&&!sub)post('styx/refit',{sid:sid,w:ask?ask[0]:innerWidth,h:ask?ask[1]:innerHeight,dpr:ask?1:devicePixelRatio||1,dpi:dpi})}
function asked(w,h){w=+w;h=+h;if(w>0&&h>0&&!(ask&&ask[0]===w&&ask[1]===h)){ask=[w,h];refitSoon()}}
// refit.grid_for: a seat at 1.5x or 3x (seat_scale.scale_for_dpi) takes multiples of 6 only, and is rebuilt at any other size.
function grid(){return dpi>=240||dpi>=120&&dpi<168?6:1}
var rt;function refitSoon(){clearTimeout(rt);rt=setTimeout(refit,300)}
var DC=window.RTCDataChannel;if(DC){var ds=DC.prototype.send;DC.prototype.send=function(m){try{if(typeof m==='string'){var z=/^r,(\d+)x(\d+)/.exec(m),o=m.indexOf('SETTINGS,')===0?JSON.parse(m.slice(9)):{};if(z){var g=grid(),w=z[1]-z[1]%g,h=z[2]-z[2]%g;m='r,'+w+'x'+h+m.slice(z[0].length);asked(w,h)}else asked(o.manual_width,o.manual_height);var v=m.indexOf('s,')===0?parseFloat(m.slice(2)):parseFloat(o.scaling_dpi);if(v>0&&v!==dpi){dpi=v;refitSoon()}}}catch(e){}return ds.call(this,m)}}
addEventListener('resize',refitSoon);document.addEventListener('fullscreenchange',refitSoon);
var W=window.WebSocket;
function SW(u,p){var s=String(u),sig=s.indexOf('/api/webrtc/signaling')>=0;
if(sig&&sub)owner=own()||owner;
if(sig)s+=(s.indexOf('?')<0?'?':'&')+'styx_vid='+encodeURIComponent(sid)+(sub?'&styx_sub='+encodeURIComponent(owner):'');
var w=p===undefined?new W(s):new W(s,p);if(sig){w.addEventListener('open',function(){step('signal_ms');sigs++;rtc=true;claim();refitSoon()});w.addEventListener('close',function(){sigs=Math.max(0,sigs-1)})}return w}
SW.prototype=W.prototype;SW.CONNECTING=0;SW.OPEN=1;SW.CLOSING=2;SW.CLOSED=3;window.WebSocket=SW;
async function relay(){var tot=0;
for(var pc of pcs){var sel=pc.__styxSel||(pc.__styxSel={});
try{var st=await pc.getStats(),by={},cur=null;st.forEach(function(r){by[r.id]=r;if(r.type==='transport'&&r.selectedCandidatePairId)cur=r.selectedCandidatePairId});
st.forEach(function(r){if(r.type!=='candidate-pair')return;
if(!(r.id===cur||r.selected||(cur===null&&r.nominated&&r.state==='succeeded')))return;
var l=by[r.localCandidateId],m=by[r.remoteCandidateId];
if((l&&l.candidateType==='relay')||(m&&m.candidateType==='relay'))sel[r.id]=Math.max(sel[r.id]||0,r.bytesReceived||0)})}catch(e){}
for(var k in sel)tot+=sel[k]}
return tot}
var T=15000,sent=0,rs=0,dirty=false,tm=null;
function send(active){if(!rtc)return;if(active){sent=Date.now();dirty=false}else rs=Date.now();
relay().then(function(rb){post('styx/activity',sub?{sid:owner,sub:sid,relay_bytes:rb,active:active}:{sid:sid,relay_bytes:rb,active:active})})}
function act(){if(document.visibilityState!=='visible')return;dirty=true;
var wait=sent+T-Date.now();if(wait<=0)send(true);
else if(!tm)tm=setTimeout(function(){tm=null;if(dirty)send(true)},wait)}
['keydown','pointerdown','pointermove','wheel','touchstart'].forEach(function(e){addEventListener(e,act,{capture:true,passive:true})});
setInterval(function(){try{for(var g of navigator.getGamepads()){if(!g)continue;
if(g.buttons.some(function(b){return b.pressed})||g.axes.some(function(a){return Math.abs(a)>.2})){act();window.styxReset&&window.styxReset();return}}}catch(e){}},1000);
setInterval(function(){if(!dirty&&Date.now()-Math.max(sent,rs)>=30000)send(false)},10000);
})();</script>