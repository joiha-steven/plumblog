(()=>{var N="__NONCE__",P=parent,d=document,r=d.documentElement,y0=0,q=0,say=(k,o)=>P.postMessage(Object.assign({pb:"preview",n:N,k:k},o),"*"),st=x=>!!x&&x.name==="SecurityError",sc=s=>{if(s==="light"||s==="dark"){r.dataset.theme=s;r.style.colorScheme=s}};
addEventListener("error",e=>say("script-error",{m:String(e.message||"").slice(0,200),s:st(e.error)}));
addEventListener("unhandledrejection",e=>say("script-error",{m:"unhandled rejection",s:st(e.reason)}));
addEventListener("message",e=>{var m=e.data;if(e.source!==P||!m||m.pb!=="preview"||m.n!==N)return;
if(m.k==="init"){sc(m.scheme);y0=+m.y||0;scrollTo(0,y0);setTimeout(()=>Promise.race([d.fonts?d.fonts.ready:0,new Promise(f=>setTimeout(f,1500))]).then(()=>say("applied")),50)}else if(m.k==="scheme")sc(m.scheme)});
addEventListener("load",()=>{if(y0&&!scrollY)scrollTo(0,y0)});
addEventListener("scroll",()=>{q||(q=requestAnimationFrame(()=>{q=0;say("scroll",{y:scrollY})}))},{passive:true});
var go=()=>say("ready");d.readyState==="loading"?d.addEventListener("DOMContentLoaded",go):go()})()
