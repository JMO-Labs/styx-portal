<script id="styx-codec-auto">(function(){try{
var L=window.localStorage,K='styx_codec_manual',busy=false;
function manual(){return L.getItem(K)==='1'}
function clear(){for(var i=L.length-1;i>=0;i--){var k=L.key(i);
if(/(^|_)encoder(_pick)?(_display2)?$/.test(k)&&!/webcam_encoder/.test(k))L.removeItem(k)}}
if(!manual())clear();
document.addEventListener('change',function(e){var s=e.target;
if(busy||!s||s.id!=='encoderSelect')return;
if(s.value!=='auto'){L.setItem(K,'1');return}
e.stopPropagation();L.removeItem(K);
var top=[].filter.call(s.options,function(o){return o.value!=='auto'&&!o.disabled})[0];
if(top){busy=true;s.value=top.value;s.dispatchEvent(new window.Event('change',{bubbles:true}));busy=false}
setTimeout(function(){clear();window.location.reload()},800);
},true);
setInterval(function(){var s=document.getElementById('encoderSelect');if(!s)return;
if(!s.querySelector('option[value=auto]')){var o=document.createElement('option');
o.value='auto';o.textContent='Auto';s.insertBefore(o,s.options[0])}
if(!manual()&&s.value!=='auto')s.value='auto';
},500);
}catch(e){}})();</script>