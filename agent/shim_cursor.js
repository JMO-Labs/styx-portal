<script id="styx-cursor">(function(){
// Keeps the server drawing the pointer into the video wherever the page cannot show its own:
// while any pointer lock is held (game mode locks an input element, so the client takes the
// lock for its own and sends p,0) and while the last input was a finger, except in trackpad
// mode, which draws the pointer from the echo. Sent only when that changes, the input
// reattaches, or another message (p,N) resets the server's setting.
// A finger never takes pointer lock: locked, the page sends a tap as a relative move of zero,
// which clicks where the pointer already is instead of where the finger landed.
var touch=false;try{touch=matchMedia('(pointer: coarse)').matches&&!matchMedia('(any-pointer: fine)').matches}catch(e){}
function seen(e){var t=e.pointerType==='touch';if(t!==touch){touch=t;setTimeout(tick,0)}}addEventListener('pointerdown',seen,true);addEventListener('pointermove',seen,true);
var rpl=Element.prototype.requestPointerLock;
if(rpl)Element.prototype.requestPointerLock=function(){if(touch)return Promise.resolve();return rpl.apply(this,arguments)};
var lastI=null,sent=null,raw=null;
function tick(){try{var i=window.webrtcInput;if(!i||!i.inputAttached||typeof i.send!=='function'){lastI=null;return}
if(i!==lastI){lastI=i;sent=null;raw=i.send;i.send=function(m){if(typeof m==='string'&&/^(p,|SET_NATIVE_CURSOR_RENDERING,)/.test(m))sent=null;return raw.apply(this,arguments)}}
var w=document.pointerLockElement||(touch&&!i._trackpadMode)?'1':'0';if(w===sent)return;
if(sent===null&&w==='0'&&!touch){sent=w;return}sent=w;raw.call(i,'SET_NATIVE_CURSOR_RENDERING,'+w)}catch(e){}}
setInterval(tick,1000);document.addEventListener('pointerlockchange',function(){setTimeout(tick,0)});
})();</script>
