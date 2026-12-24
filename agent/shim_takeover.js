var W=window.WebSocket,PM=Worker.prototype.postMessage,t0=Date.now(),shown=false,gone=false;
function platform(){var u=navigator.userAgent||'',p=(navigator.userAgentData&&navigator.userAgentData.platform)||'';
if(/iPhone/.test(u))return'iPhone';if(/iPad/.test(u)||(/Mac/.test(u)&&navigator.maxTouchPoints>1))return'iPad';
if(/Android/.test(u))return'Android';if(/Windows/.test(u)||/Windows/.test(p))return'Windows';if(/Mac/.test(u))return'Mac';if(/Linux|X11/.test(u))return'Linux';return''}
var dev=platform().replace(/[^A-Za-z0-9 .-]/g,'').slice(0,32),take=false;
try{var q=new URLSearchParams(location.search);if(q.get('styx_takeover')==='1'){take=true;q.delete('styx_takeover');history.replaceState(null,'',location.pathname+(q.toString()?'?'+q:'')+location.hash)}}catch(e){}
function gw(u){return typeof u==='string'&&(u.indexOf('/api/websockets')>=0||u.indexOf('/api/webrtc/signaling')>=0)}
function tag(u){if(!gw(u))return u;var a=[];if(dev&&u.indexOf('styx_dev=')<0)a.push('styx_dev='+encodeURIComponent(dev));
if(watching&&!/[?&]role=/.test(u))a.push('role=viewer');   // WebRTC names its role inside the socket only
if(take&&Date.now()-t0<15000&&u.indexOf('styx_takeover=')<0)a.push('styx_takeover=1');
return a.length?u+(u.indexOf('?')<0?'?':'&')+a.join('&'):u}
Worker.prototype.postMessage=function(m){if(m&&typeof m==='object'&&m.type==='open'&&typeof m.url==='string'){m=Object.assign({},m,{url:tag(m.url)});arguments[0]=m}return PM.apply(this,arguments)};
// Watching is the page's own `#shared` role; the query says it to the gateway and the other shims.
var watching=/[?&]role=viewer/.test(location.search);if(watching&&location.hash!=='#shared')history.replaceState(null,'',location.pathname+location.search+'#shared');
function go(k,v){try{var q=new URLSearchParams(location.search),h=location.hash;q.delete('role');if(h==='#shared')h='';q.set(k,v);
history.replaceState(null,'',location.pathname+'?'+q+(k==='role'?'#shared':h))}catch(e){}location.reload()}
function btn(txt,fn,main){var b=document.createElement('button');b.type='button';b.textContent=txt;
b.style.cssText='padding:10px 22px;min-height:44px;font:inherit;cursor:pointer;border-radius:8px;border:0;color:#fff;background:'+(main?'#3b5bdb':'#2b3650');b.onclick=fn;return b}
function show(title,sub,btns){if(shown)return;shown=true;
var o=document.createElement('div');o.setAttribute('role','dialog');o.setAttribute('aria-modal','true');o.setAttribute('aria-labelledby','styx-tk-h');
o.style.cssText='position:fixed;inset:0;z-index:2147483647;display:flex;align-items:center;justify-content:center;font:600 20px system-ui,sans-serif;color:#e6e9ef;background:rgba(17,20,28,.85);text-align:center';
var c=document.createElement('div');c.style.cssText='max-width:min(90vw,420px);padding:28px 32px;border-radius:14px;background:#1b2130;box-shadow:0 8px 32px rgba(0,0,0,.5)';
var h=document.createElement('div');h.id='styx-tk-h';h.textContent=title;var p=document.createElement('div');p.textContent=sub;p.style.cssText='margin-top:8px;font:400 15px system-ui,sans-serif;color:#aab2c5';
var r=document.createElement('div');r.style.cssText='margin-top:20px;display:flex;gap:12px;justify-content:center;flex-wrap:wrap';btns.forEach(function(b){r.appendChild(b)});
c.appendChild(h);c.appendChild(p);c.appendChild(r);o.appendChild(c);
o.addEventListener('keydown',function(e){e.stopPropagation();if(e.key==='Tab'){var f=r.children,i=Array.prototype.indexOf.call(f,document.activeElement);e.preventDefault();f[(i+(e.shiftKey?f.length-1:1))%f.length].focus()}},true);
['keyup','keypress','mousedown','pointerdown','touchstart','wheel'].forEach(function(n){o.addEventListener(n,function(e){e.stopPropagation()},{passive:true})});
(document.body||document.documentElement).appendChild(o);r.firstChild.focus()}
function close(e){if(handle(e.code,e.reason))e.stopImmediatePropagation()}
function handle(c,r){r=String(r||'');var x;
if(c===4003&&r.indexOf('busy:')===0){x=r.slice(5)||'another device';
show('In use on '+x,'Take over to move the stream here, or watch without control.',[btn('Take over',function(){go('styx_takeover','1')},true),btn('Watch',function(){go('role','viewer')})]);return true}
if(c===4004&&r.indexOf('moved:')===0){x=r.slice(6)||'another device';
if(watching){gone=true;show('Watching on '+x,'Over WebRTC, one device can watch at a time.',[btn('Watch here',function(){go('role','viewer')},true)]);return true}
show('Moved to '+x,'The stream is now on another device.',[btn('Take back',function(){go('styx_takeover','1')},true)]);return true}
return false}
// A watcher sees no input reach the seat, so say why and offer the way out.
if(watching)addEventListener('DOMContentLoaded',function(){var b=btn('Watching \u00b7 Take control',function(){go('styx_takeover','1')});b.id='styx-watching';
b.style.cssText+=';position:fixed;top:12px;left:50%;transform:translateX(-50%);z-index:2147483646;font:600 14px system-ui,sans-serif;opacity:.85';document.body.appendChild(b)});
// The page's socket runs in a Worker by default and reports its close as {type:'close'}; this
// listener is added before the page sets onmessage, so it runs first and can stop it.
var WK=window.Worker;function SWk(u,o){var w=o===undefined?new WK(u):new WK(u,o);
w.addEventListener('message',function(e){var m=e.data;if(m&&m.type==='close'&&handle(m.code,m.reason))e.stopImmediatePropagation()});return w}
SWk.prototype=WK.prototype;window.Worker=SWk;
// A replaced watcher's page would connect again by itself and throw the new one out: it gets a socket that never opens.
function mute(){var w=new EventTarget();w.readyState=0;w.send=w.close=function(){};return w}
function SW(u,p){if(gone&&gw(String(u)))return mute();var s=tag(String(u)),w=p===undefined?new W(s):new W(s,p);if(gw(s))w.addEventListener('close',close);return w}
SW.prototype=W.prototype;SW.CONNECTING=0;SW.OPEN=1;SW.CLOSING=2;SW.CLOSED=3;window.WebSocket=SW;
