<script id="styx-refit">(function(){try{var q=new URLSearchParams(location.search);if(q.get('socket_worker')==='false'){q.delete('socket_worker');history.replaceState(null,'',location.pathname+(q.toString()?'?'+q:'')+location.hash)}}catch(e){}
var vid,nav;try{nav=(performance.getEntriesByType('navigation')[0]||{}).type}catch(e){}
if(nav==='reload'||nav==='back_forward'){try{vid=sessionStorage.getItem('styx_vid')}catch(e){}}
if(!vid){try{vid=crypto.randomUUID()}catch(e){vid=Math.random().toString(36).slice(2)+Date.now().toString(36)}try{sessionStorage.setItem('styx_vid',vid)}catch(e){}}
function own(){var o='';try{o=localStorage.getItem('styx_owner:'+location.pathname)||''}catch(e){}if(!o)try{o=sessionStorage.getItem('styx_owner')||''}catch(e){}return o}
var sub=false,owner='';try{if(/^#display\d/.test(location.hash)){owner=own();sub=!!owner}}catch(e){}
if(!sub){try{sessionStorage.setItem('styx_owner',vid)}catch(e){}try{localStorage.setItem('styx_owner:'+location.pathname,vid)}catch(e){}}
function tag(u){if(sub)owner=own()||owner;return typeof u==='string'&&u.indexOf('/api/websockets')>=0?u+(u.indexOf('?')<0?'?':'&')+'styx_vid='+encodeURIComponent(vid)+(sub?'&styx_sub='+encodeURIComponent(owner):''):u}
var PM=Worker.prototype.postMessage;Worker.prototype.postMessage=function(m){if(m&&typeof m==='object'&&m.type==='open'&&typeof m.url==='string'){m=Object.assign({},m,{url:tag(m.url)});arguments[0]=m}return PM.apply(this,arguments)};
var W=window.WebSocket;function SW(u,p){return p===undefined?new W(tag(u)):new W(tag(u),p)}
SW.prototype=W.prototype;SW.CONNECTING=0;SW.OPEN=1;SW.CLOSING=2;SW.CLOSED=3;window.WebSocket=SW;
})();</script>