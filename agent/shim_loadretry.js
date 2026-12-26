<script id="styx-loadretry">(function(){
// A page whose script or stylesheet never came stays blank: Chrome drops every download when the
// network changes (another Wi-Fi, a VPN, a container's interface). While the page is still loading,
// load it again, a little later each time and MAX times in SPAN; without storage to count in, never.
var KEY='styx_loadretry',MAX=3,SPAN=60000,W=window,done=false;
function again(){if(navigator.onLine===false)W.addEventListener('online',function(){location.reload()},{once:true});else location.reload()}
W.addEventListener('error',function(e){var t=e.target,now=Date.now(),past;
if(done||!t||!(t.tagName==='SCRIPT'||(t.tagName==='LINK'&&t.rel==='stylesheet')))return;
// Only the page's own files: a proxy's or an extension's script that a blocker stops fails on every load.
var u;try{u=new URL(t.src||t.href)}catch(_){return}
if(u.origin!==location.origin||u.pathname.indexOf('/cdn-cgi/')===0)return;
try{past=JSON.parse(sessionStorage.getItem(KEY)||'[]').filter(function(x){return now-x<SPAN});
if(past.length>=MAX)return;
sessionStorage.setItem(KEY,JSON.stringify(past.concat(now)))}catch(_){return}
done=true;setTimeout(again,500<<past.length)},true);
W.addEventListener('load',function(){done=true});
})();</script>
