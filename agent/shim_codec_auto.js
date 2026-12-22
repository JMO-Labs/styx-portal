<script id="styx-codec-auto">(function(){try{
var L=window.localStorage,K='styx_codec_manual',busy=false;
function manual(){return L.getItem(K)==='1'}
function clear(){for(var i=L.length-1;i>=0;i--){var k=L.key(i);
if(/(^|_)encoder(_pick)?(_display2)?$/.test(k)&&!/webcam_encoder/.test(k))L.removeItem(k)}}
// Auto over WebSockets: the first codec, in the server's order, this browser decodes in hardware; with
// none, H.264, the cheapest in software. The core keeps the rate each codec really decoded at, and a
// codec it measured slow is passed over whatever the browser claims.
var P=(location.origin+location.pathname).replace(/[^a-zA-Z0-9._-]/g,'_')+'_',BEST='styx_codec_best',SLOW=45,
C={av1enc:['av1','av01.0.13M.08'],h265enc:['h265','hvc1.1.6.L153.B0'],h264enc:['h264','avc1.640033']},memo={},allowed=[],cur='',asking=false,
second=/^#display\d/.test(location.hash);
if(!manual()){clear();if(!second&&C[L.getItem(BEST)])L.setItem(P+'encoder',L.getItem(BEST))}
function dim(){var r=window.devicePixelRatio||1;return [Math.max(2,Math.round(innerWidth*r)),Math.max(2,Math.round(innerHeight*r))]}
function late(p){return Promise.race([p.catch(function(){return false}),new Promise(function(ok){setTimeout(function(){ok(false)},800)})])}
function hw(e){var d=dim(),k=e+d,MC=navigator.mediaCapabilities,VD=window.VideoDecoder;if(k in memo)return memo[k];
if(!MC||!MC.decodingInfo)return memo[k]=Promise.resolve(false);
return memo[k]=late(Promise.all([MC.decodingInfo({type:'file',video:{contentType:'video/mp4; codecs="'+C[e][1]+'"',width:d[0],height:d[1],bitrate:2e7,framerate:60}}),
VD&&VD.isConfigSupported?VD.isConfigSupported({codec:C[e][1],codedWidth:d[0],codedHeight:d[1],hardwareAcceleration:'prefer-hardware'}):{supported:true}])
.then(function(r){return !!(r[0].supported&&r[0].powerEfficient&&r[1].supported)}))}
function pace(e){var m,best=0,d=dim();try{m=JSON.parse(L.getItem(P+'decode_pace')||'{}')||{}}catch(x){return 0}
for(var k in m){var v=m[k],q=/^([a-z0-9]+)_(\d+)x(\d+)_/.exec(k);
if(q&&q[1]===C[e][0]&&v&&v.fps>0&&v.ua===navigator.userAgent&&Date.now()-v.at<6048e5&&q[2]*q[3]<=1.2*d[0]*d[1])best=best?Math.min(best,v.fps):v.fps}
return best}
function pick(){var l=allowed.filter(function(e){return C[e]});
return Promise.all(l.map(hw)).then(function(h){var ok=l.filter(function(e){var r=pace(e);return !r||r>=SLOW});
var fast=ok.filter(function(e){return h[l.indexOf(e)]});
if(fast.length)return fast[0];if(ok.indexOf('h264enc')>=0)return 'h264enc';if(ok.length)return ok[0];
return l.reduce(function(a,b){return pace(b)>1.3*pace(a)?b:a},l.indexOf(cur)>=0?cur:l[0])})}
function tune(){if(asking||manual()||allowed.length<2||window.__SELKIES_STREAMING_MODE__!=='websockets'||/[?&]role=viewer/.test(location.search))return;
asking=true;pick().then(function(b){asking=false;if(!b||manual())return;L.setItem(BEST,b);if(b===cur)return;
console.info('[styx] auto codec: '+cur+' -> '+b);cur=b;window.postMessage({type:'settings',settings:{encoder:b}},location.origin)},function(){asking=false})}
window.addEventListener('message',function(e){var m=e.data,s;if(e.origin!==location.origin||!m||m.type!=='serverSettings'||!m.payload)return;
s=m.payload.encoder;if(!s||s.locked||!Array.isArray(s.allowed))return;allowed=s.allowed;if(!cur)cur=L.getItem(P+'encoder')||String(s.value||'');tune()});
setInterval(tune,3000);
document.addEventListener('change',function(e){var s=e.target;
if(busy||!s||s.id!=='encoderSelect')return;
if(s.value!=='auto'){L.setItem(K,'1');return}
e.stopPropagation();L.removeItem(K);
var top=[].filter.call(s.options,function(o){return o.value!=='auto'&&!o.disabled})[0];
if(top){busy=true;s.value=top.value;s.dispatchEvent(new window.Event('change',{bubbles:true}));busy=false}
setTimeout(function(){clear();window.location.reload()},800);
},true);
setInterval(function(){var s=document.getElementById('encoderSelect');if(!s)return;
if(!s.querySelector('option[value=auto]')){var o=document.createElement('option');
o.value='auto';o.textContent='Auto';s.insertBefore(o,s.options[0])}
if(!manual()&&s.value!=='auto')s.value='auto';
},500);
}catch(e){}})();</script>