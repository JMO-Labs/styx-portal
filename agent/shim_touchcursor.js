<script id="styx-touchcursor">(function(){
// A touch-only page (phone, tablet) has no hover cursor, so it asks the server to draw the
// pointer into the video; trackpad mode draws it from the pointer echo instead, so it asks for
// none there. Sent again only when the input reattaches, the mode flips, or another message
// (game mode's p,0 on exit) resets the server's setting.
try{if(!matchMedia('(pointer: coarse)').matches||matchMedia('(any-pointer: fine)').matches)return}catch(e){return}
var lastI=null,sent=null,raw=null;
setInterval(function(){try{var i=window.webrtcInput;if(!i||!i.inputAttached||typeof i.send!=='function'){lastI=null;return}
if(i!==lastI){lastI=i;sent=null;raw=i.send;i.send=function(m){if(typeof m==='string'&&/^(p,|SET_NATIVE_CURSOR_RENDERING,)/.test(m))sent=null;return raw.apply(this,arguments)}}
var w=i._trackpadMode?'0':'1';if(w!==sent){sent=w;raw.call(i,'SET_NATIVE_CURSOR_RENDERING,'+w)}}catch(e){}},1000);
})();</script>
