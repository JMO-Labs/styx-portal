<script id="styx-touchcursor">(function(){
// A touch-only page (phone, tablet) has no hover cursor, so it asks the server to draw the
// pointer into the video; trackpad mode draws it from the pointer echo instead, so it asks for
// none there. ponytail: resent every 2 s rather than tracked across every reset (reconnect, the
// gaming-mode exit's ",0"); the server ignores a repeat of the value it holds.
try{if(!matchMedia('(pointer: coarse)').matches||matchMedia('(any-pointer: fine)').matches)return}catch(e){return}
setInterval(function(){try{var i=window.webrtcInput;if(!i||!i.inputAttached||typeof i.send!=='function')return;
i.send('SET_NATIVE_CURSOR_RENDERING,'+(i._trackpadMode?'0':'1'))}catch(e){}},2000);
})();</script>
