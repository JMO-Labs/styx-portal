<script id="styx-cursor">(function(){
// Keeps the server drawing the pointer into the video wherever the page cannot show its own:
// while any pointer lock is held (game mode locks an input element, so the client takes the
// lock for its own and sends p,0) and on a touch-only page (phone, tablet), except in trackpad
// mode, which draws the pointer from the echo. Sent only when that changes, the input reattaches,
// or another message (p,N) resets the server's setting.
var touch=false;try{touch=matchMedia('(pointer: coarse)').matches&&!matchMedia('(any-pointer: fine)').matches}catch(e){}
var lastI=null,sent=null,raw=null;
function tick(){try{var i=window.webrtcInput;if(!i||!i.inputAttached||typeof i.send!=='function'){lastI=null;return}
if(i!==lastI){lastI=i;sent=touch?null:'0';raw=i.send;i.send=function(m){if(typeof m==='string'&&/^(p,|SET_NATIVE_CURSOR_RENDERING,)/.test(m))sent=null;return raw.apply(this,arguments)}}
var w=document.pointerLockElement||(touch&&!i._trackpadMode)?'1':'0';if(w===sent)return;sent=w;
if(w==='1'||touch)raw.call(i,'SET_NATIVE_CURSOR_RENDERING,'+w)}catch(e){}}
setInterval(tick,1000);document.addEventListener('pointerlockchange',function(){setTimeout(tick,0)});
})();</script>
