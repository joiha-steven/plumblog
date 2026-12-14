(()=>{var N="__NONCE__",P=parent,d=document,r=d.documentElement,y0=0,q=0,f=0,G,X=null,held=0,say=(k,o)=>P.postMessage(Object.assign({pb:"preview",n:N,k:k},o),"*"),st=x=>!!x&&x.name==="SecurityError",sc=s=>{if(s==="light"||s==="dark"){r.dataset.theme=s;r.style.colorScheme=s}},
map=()=>{var a=[],l=0,t=-1,end=0;d.querySelectorAll("[data-src-line]").forEach(e=>{var n=+e.dataset.srcLine,b=e.getBoundingClientRect(),y=b.top+scrollY;if(!b.height)return;end=Math.max(end,y+b.height);if(n>l&&y>t){a.push([n,y]);l=n;t=y}});if(a.length){a.unshift([0,Math.min(G.at,a[0][1]-1)]);a.push([l+1,Math.max(end,t+1)])}return a},
lerp=(a,v,i,o)=>{var k=1;while(k<a.length-1&&a[k][i]<v)k++;var p=a[k-1],q=a[k];return p[o]+(q[o]-p[o])*Math.min(1,Math.max(0,(v-p[i])/(q[i]-p[i]||1)))},
show=()=>{if(!G||!held)return;var a=map();if(!a.length)return;var y=G.line>0?lerp(a,G.line,0,1)-G.at:0;if(G.see){var s=lerp(a,G.see,0,1)-y;if(s<0||s>innerHeight-64)y+=s-innerHeight*.6}scrollTo({top:Math.max(0,y),behavior:"instant"});X=scrollY},
goto=m=>{if(typeof m.line==="number"){G={line:m.line,at:+m.at||0,see:+m.see||0};held=1;show()}},
later=()=>{f||(f=requestAnimationFrame(()=>{f=0;show()}))},
report=()=>{q=0;var o={y:scrollY};if(X===null||Math.abs(scrollY-X)>=2||(scrollY<1&&X>=1)){X=null;held=0;var a=G&&map();if(a&&a.length)o.line=scrollY<1?0:lerp(a,scrollY+G.at,1,0)}say("scroll",o)};
addEventListener("error",e=>say("script-error",{m:String(e.message||"").slice(0,200),s:st(e.error)}));
addEventListener("unhandledrejection",e=>say("script-error",{m:"unhandled rejection",s:st(e.reason)}));
addEventListener("message",e=>{var m=e.data;if(e.source!==P||!m||m.pb!=="preview"||m.n!==N)return;
if(m.k==="init"){sc(m.scheme);y0=+m.y||0;scrollTo(0,y0);setTimeout(()=>Promise.race([d.fonts?d.fonts.ready:0,new Promise(f=>setTimeout(f,1500))]).then(()=>{goto(m);say("applied")}),50)}else if(m.k==="scheme")sc(m.scheme);else if(m.k==="goto")goto(m)});
addEventListener("load",()=>{if(held)show();else if(y0&&!scrollY)scrollTo(0,y0)});
d.addEventListener("load",later,true);
addEventListener("resize",later);
addEventListener("scroll",()=>{q||(q=requestAnimationFrame(report))},{passive:true});
var go=()=>say("ready");d.readyState==="loading"?d.addEventListener("DOMContentLoaded",go):go()})()
