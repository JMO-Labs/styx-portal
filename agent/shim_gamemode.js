<script id="styx-gamemode">(function(){var on=false;
function note(){var t=document.createElement('div');t.id='styx-kb-notice';t.textContent='Keyboard lock is not available in this browser, so Esc leaves game mode instead of reaching the game.';
t.style.cssText='position:fixed;top:12px;left:50%;transform:translateX(-50%);max-width:640px;padding:10px 14px;background:#111d;color:#fff;font:14px sans-serif;border-radius:8px;z-index:2147483647;pointer-events:none';
document.body.appendChild(t);setTimeout(function(){t.remove()},9000)}
function kb(){try{if(!on)return;var K=navigator.keyboard,r={api:!!(K&&K.lock),fs:!!document.fullscreenElement,pl:!!document.pointerLockElement,
ua:(navigator.userAgent.match(/(Chrome|Edg|Firefox|Version)\/\d+/g)||[]).join(' ')};
var done=function(){post({diag:r});if(r.lock!=='ok')note()};
(navigator.permissions?navigator.permissions.query({name:'keyboard-lock'}).then(function(x){r.perm=x.state},function(e){r.perm='err '+e.name}):Promise.resolve())
.then(function(){if(!r.api){r.lock='noapi';return}return K.lock().then(function(){r.lock='ok'},function(e){r.lock=e.name+' '+e.message})}).then(done,done)}catch(x){}}
function post(b){try{fetch('styx/gamemode',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify(b),keepalive:true}).catch(function(){})}catch(e){}}
addEventListener('message',function(e){try{if(e.source!==window||!e.data||e.data.type!=='gamingModeUpdate')return;
on=!!e.data.active;var d=devicePixelRatio||1;if(on){T0=performance.now();esc=[];setTimeout(kb,2500)}
post(on?{active:true,w:screen.width,h:screen.height,dpr:d}:{active:false,w:innerWidth,h:innerHeight,dpr:d})}catch(x){}});
var lastR='',pend='',D2=/^#display2/.test(location.hash),vbody=function(w,h){return JSON.stringify(D2?{w:w,h:h,display:'display2'}:{w:w,h:h})};var VK='styx-last-r',vw=function(){return innerWidth+'x'+innerHeight+'@'+(window.devicePixelRatio||1)};(function(){try{if(/[?&]role=viewer/.test(location.search))return;var w,h,s=JSON.parse(localStorage.getItem(VK)||'null'),q=s&&s.win===vw()&&/^r,(\d+)x(\d+)/.exec(s.r);if(q){w=+q[1];h=+q[2]}else{var p=window.devicePixelRatio||1;w=Math.round(innerWidth*p)&~1;h=Math.round(innerHeight*p)&~1}if(w>0&&h>0)fetch('styx/viewport',{method:'POST',headers:{'Content-Type':'application/json'},body:D2||document.prerendering?vbody(w,h):JSON.stringify({w:w,h:h,opening:true}),keepalive:true}).catch(function(){})}catch(e){}})();function gateR(d,go){var run=function(){try{go()}catch(e){}};if(typeof d!=='string'||d.slice(0,2)!=='r,')return go();var m=/^r,(\d+)x(\d+)/.exec(d);if(!m)return go();if(m[0]===lastR)return pend===lastR?void 0:go();var k=lastR=pend=m[0],done=false,fin=function(){if(done)return;done=true;if(pend===k)pend='';if(lastR===k)run()};try{localStorage.setItem(VK,JSON.stringify({win:vw(),r:k}))}catch(e){}setTimeout(fin,4000);try{fetch('styx/viewport',{method:'POST',headers:{'Content-Type':'application/json'},body:vbody(+m[1],+m[2])}).then(fin,fin)}catch(e){fin()}}
function tap(P,get){var f=P.send;P.send=function(d){var t=this,a=arguments;return gateR(get?get(d):d,function(){return f.apply(t,a)})}}
if(self.RTCDataChannel)tap(RTCDataChannel.prototype);tap(WebSocket.prototype);
var WP=Worker.prototype.postMessage;Worker.prototype.postMessage=function(m){var t=this,a=arguments;if(m&&m.type==='send')return gateR(m.data,function(){return WP.apply(t,a)});return WP.apply(this,arguments)};
var esc=[],T0=0;function rel(){return Math.round(performance.now()-T0)}
addEventListener('keydown',function(e){if(on&&e.key==='Escape'&&!e.repeat){esc.push('d'+rel());esc=esc.slice(-6)}},true);
addEventListener('keyup',function(e){if(on&&e.key==='Escape'){esc.push('u'+rel());esc=esc.slice(-6)}},true);
document.addEventListener('pointerlockchange',function(){if(on)post({diag:{ev:'pointerlock '+(document.pointerLockElement?'on':'off'),t:rel(),esc:esc}})});
document.addEventListener('fullscreenchange',function(){if(T0)post({diag:{ev:'fullscreen '+(document.fullscreenElement?'on':'off'),t:rel(),esc:esc}})});
addEventListener('pointerdown',function(e){try{if(on&&e.button===0&&rel()>1000&&!document.fullscreenElement)document.documentElement.requestFullscreen({navigationUI:'hide'}).catch(function(){})}catch(x){}},true);
if(D2)setInterval(function(){var m=/^r,(\d+)x(\d+)/.exec(lastR);if(m)fetch('styx/viewport',{method:'POST',headers:{'Content-Type':'application/json'},body:vbody(+m[1],+m[2])}).catch(function(){})},10000);
if(D2)addEventListener('pagehide',function(){try{fetch('styx/viewport',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({display:'display2',closed:true}),keepalive:true}).catch(function(){})}catch(e){}});
})();</script>
