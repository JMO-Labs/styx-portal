<script id="styx-thumb">(function(){
// Portal preview: a small JPEG of the picture this page shows, soon after the stream starts, once a
// minute, and as the page is hidden or closed, so the last one stands once the stream ends. Posted to
// the gateway, which only the streaming controller's own page does.
if(/[?&]role=viewer/.test(location.search)||/^#display\d/.test(location.hash))return;
var W=640,last=0,LEAST=3000,FITS=6e4;
function media(){var best=null,area=0;document.querySelectorAll('video,canvas').forEach(function(e){
var r=e.getBoundingClientRect(),w=e.videoWidth||e.width||0,a=r.width*r.height;if(w>=320&&a>area){area=a;best=e}});return best}
function shot(leaving){var m=media();if(!m)return null;var w=m.videoWidth||m.width,h=m.videoHeight||m.height,k=Math.min(1,W/w);
var c=document.createElement('canvas');c.width=Math.round(w*k);c.height=Math.max(1,Math.round(h*k));
var x=c.getContext('2d');x.drawImage(m,0,0,c.width,c.height);
// A picture of one flat color is a stream not drawn yet (or a surface that cannot be read back).
var d=x.getImageData(0,0,c.width,c.height).data,flat=true;for(var i=4;i<d.length&&flat;i+=388)flat=Math.abs(d[i]-d[0])+Math.abs(d[i+1]-d[1])+Math.abs(d[i+2]-d[2])<12;
if(flat)return null;
// A page being left may send 64 KiB at most (a keepalive body): a detailed picture is sent coarser.
var q=.7,s;do{s=atob(c.toDataURL('image/jpeg',q).split(',')[1]);q-=.2}while(leaving&&s.length>=FITS&&q>0);var b=new Uint8Array(s.length);for(var j=0;j<s.length;j++)b[j]=s.charCodeAt(j);return b}
function send(leaving){try{if(Date.now()-last<LEAST||(!leaving&&document.visibilityState!=='visible'))return false;var b=shot(leaving);if(!b)return false;last=Date.now();
var v='';try{v=sessionStorage.getItem('styx_owner')||''}catch(e){}fetch('styx/thumb?styx_vid='+encodeURIComponent(v),{method:'POST',headers:{'Content-Type':'image/jpeg'},credentials:'same-origin',keepalive:b.length<FITS,body:b}).catch(function(){});return true}catch(e){return false}}
var first=setInterval(function(){if(send(false))clearInterval(first)},5000);
setInterval(function(){send(false)},60000);
addEventListener('pagehide',function(){send(true)});
document.addEventListener('visibilitychange',function(){if(document.visibilityState==='hidden')send(true)});
})();</script>