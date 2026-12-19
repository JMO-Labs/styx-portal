<script id="styx-webrtc">(function(){
var sid;try{sid=crypto.randomUUID()}catch(e){sid=Math.random().toString(36).slice(2)+Date.now().toString(36)}
var rtc=false,pcs=[],RP=window.RTCPeerConnection,sub=false,owner='';
function own(){var o='';try{o=localStorage.getItem('styx_owner:'+location.pathname)||''}catch(e){}if(!o)try{o=sessionStorage.getItem('styx_owner')||''}catch(e){}return o}
try{if(/^#display\d/.test(location.hash)){owner=own();sub=!!owner}}catch(e){}
function claim(){if(sub)return;try{sessionStorage.setItem('styx_owner',sid)}catch(e){}try{localStorage.setItem('styx_owner:'+location.pathname,sid)}catch(e){}}
if(RP){window.RTCPeerConnection=class extends RP{constructor(){super(...arguments);pcs.push(this)}}}
function post(path,body){try{fetch(path,{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(body),keepalive:true}).catch(function(){})}catch(e){}}
var dpi;function refit(){if(rtc&&!sub)post('styx/refit',{sid:sid,w:innerWidth,h:innerHeight,dpr:devicePixelRatio||1,dpi:dpi})}
var rt;function refitSoon(){clearTimeout(rt);rt=setTimeout(refit,300)}
var DC=window.RTCDataChannel;if(DC){var ds=DC.prototype.send;DC.prototype.send=function(m){try{if(typeof m==='string'){var v=m.indexOf('s,')===0?parseFloat(m.slice(2)):m.indexOf('SETTINGS,')===0?parseFloat(JSON.parse(m.slice(9)).scaling_dpi):0;if(v>0&&v!==dpi){dpi=v;refitSoon()}}}catch(e){}return ds.apply(this,arguments)}}
addEventListener('resize',refitSoon);document.addEventListener('fullscreenchange',refitSoon);
var W=window.WebSocket;
function SW(u,p){var s=String(u),sig=s.indexOf('/api/webrtc/signaling')>=0;
if(sig&&sub)owner=own()||owner;
if(sig)s+=(s.indexOf('?')<0?'?':'&')+'styx_vid='+encodeURIComponent(sid)+(sub?'&styx_sub='+encodeURIComponent(owner):'');
var w=p===undefined?new W(s):new W(s,p);if(sig)w.addEventListener('open',function(){rtc=true;claim();refitSoon()});return w}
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