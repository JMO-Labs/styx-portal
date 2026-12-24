<script id="styx-hidden">(function(){
// A hidden tab can be told another screen's density: on a Mac with an external monitor it reads the
// laptop panel's. The page would resize the desktop for it, and again on return, moving every window.
// So the density and screen size last seen while visible hold until the tab is back and they settled.
var SETTLE=1500,D=document,kept=null,was=false,hold=0,P=[];
function prop(o,k){for(var p=o;p;p=Object.getPrototypeOf(p)){var d=Object.getOwnPropertyDescriptor(p,k);if(d&&d.get){P.push([o,k,function(){return d.get.call(o)}]);return}}}
prop(window,'devicePixelRatio');prop(screen,'width');prop(screen,'height');
function live(){return P.map(function(p){return p[2]()})}
function now(){var v=live();
if(D.hidden){was=true;return kept||v}
if(was){was=false;hold=Date.now()+SETTLE}
if(kept&&Date.now()<hold&&String(v)!==String(kept))return kept;
return kept=v}
P.forEach(function(p,i){try{Object.defineProperty(p[0],p[1],{configurable:true,get:function(){return now()[i]}})}catch(e){}});
D.addEventListener('visibilitychange',now,true);now();
})();</script>
