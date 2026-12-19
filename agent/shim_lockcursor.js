<script id="styx-lockcursor">(function(){
var img=null,x=0,y=0,lx=0,ly=0,hooked=null,raw=null,echo=null,first=null,pend=[];
function inp(){return window.webrtcInput}
function locked(){return !!document.pointerLockElement}
function hook(){var w=inp();if(!w||w===hooked||typeof w.send!=='function')return;hooked=w;var s=w.send.bind(w);raw=s;
w.send=function(m){if(typeof m==='string'&&(m.indexOf('SET_NATIVE_CURSOR_RENDERING,')===0||/^p,[01]$/.test(m)))return;return s.apply(null,arguments)};
var oe=w.onPointerEcho;w.onPointerEcho=function(m){try{onEcho(m)}catch(z){}if(typeof oe==='function')return oe.apply(w,arguments)};
var sp=w._sendPointer;if(typeof sp==='function')w._sendPointer=function(e){var r=sp.apply(w,arguments);
try{if(locked()&&e&&e[0]==='m2'){pend.push([w._pointerSeq,+e[1]||0,+e[2]||0]);if(pend.length>512)pend.shift();place()}}catch(z){}return r}}
function onEcho(m){var t=String(m).split(','),w=inp(),px=+t[2],py=+t[3],sc=+t[4],sq=+t[5];
if(t.length<6||!isFinite(px)||!isFinite(py)||!isFinite(sq)||(w.displayId&&t[1]!==w.displayId))return;
var k=px+','+py;if(first===null)first=k;if(!echo&&k===first)return;
echo={x:px,y:py,s:sc>0?sc:1};pend=pend.filter(function(d){return d[0]>sq});place()}
function place(){var w=inp(),b=echo&&locked()&&w._streamBox&&w._streamBox();if(!b||!(b.scaleX>0)||!(b.scaleY>0))return;
var mx=b.width*b.scaleX-1,my=b.height*b.scaleY-1,sx=echo.x,sy=echo.y;
for(var i=0;i<pend.length;i++){sx=Math.min(Math.max(sx+pend[i][1]*echo.s,0),mx);sy=Math.min(Math.max(sy+pend[i][2]*echo.s,0),my)}
x=b.left+sx/b.scaleX;y=b.top+sy/b.scaleY;draw()}
function clamp(){var w=inp(),r=w&&w.element&&w.element.getBoundingClientRect();if(!r)return;
x=Math.max(r.left,Math.min(r.right-1,x));y=Math.max(r.top,Math.min(r.bottom-1,y))}
function draw(){hook();var w=inp(),d=w&&w._cursorBase64Data;
if(!locked()||!d){if(img)img.style.display='none';return}
if(!img){img=document.createElement('img');img.id='styx-lock-cursor';
img.style.cssText='position:fixed;left:0;top:0;pointer-events:none;z-index:2147483647';document.body.appendChild(img)}
var src='data:image/png;base64,'+d;if(img.getAttribute('src')!==src)img.setAttribute('src',src);
var h=w.cursorHotspot||{x:0,y:0};img.style.display='block';
img.style.transform='translate('+(x-h.x)+'px,'+(y-h.y)+'px)'}
addEventListener('mousemove',function(e){try{if(locked()){if(echo)place();else{x+=e.movementX||0;y+=e.movementY||0;clamp();draw()}}
else{lx=e.clientX;ly=e.clientY}}catch(z){}},true);
document.addEventListener('pointerlockchange',function(){try{x=lx;y=ly;echo=null;first=null;pend=[];draw();if(raw)raw('_pointer_echo,'+(locked()?1:0))}catch(z){}});
setInterval(function(){try{draw()}catch(z){}},100);
})();</script>