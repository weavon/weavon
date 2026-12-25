(()=>{
const d=document,f=d.getElementById('preview-frame'),u=F==='pdf'?'/document.pdf':'/content',tb=d.getElementById('wv-sync-toggle'),st=d.getElementById('wv-line-status'),L=['data-source-line','data-source-line-end','data-wv-line'],S='['+L[0]+']',N=Number.isInteger,P=s=>parseInt(s,10),M=Math;
let on=true,suppressUntil=0,sent='',view=null,shown=-1,newest=__VERSION__,loading=true,wait=[],srv=null,ret=0;
if(tb)tb.addEventListener('click',()=>{on=!on;tb.textContent='Sync: '+(on?'ON':'OFF');tb.setAttribute('aria-pressed',String(on));});
const lineTxt=t=>{if(st)st.textContent='Line '+t;},linesOf=e=>{const s=P(e.getAttribute(L[0]));return[s,P(e.getAttribute(L[1])||s)];};
const send=(line,endLine,jump)=>{if(!jump&&(!on||Date.now()<suppressUntil))return;const k=line+':'+endLine+':'+jump;if(!jump&&k===sent)return;sent=k;lineTxt(line);fetch('/cursor',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({line,endLine,source:'preview',jump})}).catch(()=>{});};
const toLine=l=>{if(!on||!l)return;suppressUntil=Date.now()+400;lineTxt(l);try{const w=f.contentWindow;let g=null;for(const e of f.contentDocument.querySelectorAll(S)){const[a,b]=linesOf(e);if(a<=l)g={e,a,b};if(a<=l&&l<=b)break;}if(g){const r=M.max(0,M.min(1,(l-g.a)/M.max(1,g.b-g.a))),b=g.e.getBoundingClientRect();w.scrollTo({top:M.max(0,b.top+w.scrollY+r*b.height),behavior:'smooth'});return;}}catch(_){}fetch('/sourcemap').then(r=>r.ok?r.json():null).then(m=>{let g=null;for(const b of(m&&m.blocks)||[]){if(b.startLine<=l)g=b;if(b.startLine<=l&&l<=b.endLine)break;}if(g&&g.id&&!g.id.startsWith('wv-block-'))lineTxt(l+' (#'+g.id+')');}).catch(()=>{});};
const watch=(doc,win)=>{const vis=new Set(),ac=new AbortController(),{signal}=ac;let tm=null;const rep=()=>{if(signal.aborted||Date.now()<suppressUntil)return;let a=Infinity,b=0;for(const e of vis.size?vis:doc.querySelectorAll(S)){const r=e.getBoundingClientRect();if(r.bottom<=0||r.top>=win.innerHeight)continue;const[s,t]=linesOf(e);a=M.min(a,s);b=M.max(b,t);}if(a!==Infinity)send(a,M.max(a,b),false);},io=typeof IntersectionObserver==='undefined'?null:new IntersectionObserver(es=>{for(const e of es)e.isIntersecting?vis.add(e.target):vis.delete(e.target);rep();},{root:null,threshold:.05}),each=(ns,fn)=>{for(const n of ns){if(n.nodeType!==1)continue;if(n.hasAttribute(L[0]))fn(n);n.querySelectorAll(S).forEach(fn);}},add=ns=>each(ns,e=>{if(io)io.observe(e);}),drop=ns=>each(ns,e=>{vis.delete(e);if(io)io.unobserve(e);});win.addEventListener('scroll',()=>{if(Date.now()<suppressUntil)return;clearTimeout(tm);tm=setTimeout(rep,80);},{passive:true,signal});doc.addEventListener('click',ev=>{if(!ev.altKey&&!ev.metaKey)return;const e=ev.target&&ev.target.closest?ev.target.closest(S):null;if(!e)return;ev.preventDefault();const[a,b]=linesOf(e);if(a>=1)send(a,M.max(a,b),true);},{signal});add(doc.body.children);return{doc,win,each,add,drop,stop:()=>{ac.abort();clearTimeout(tm);if(io)io.disconnect();}};};
const bad=r=>{const q=[...r.children];while(q.length){const e=q.pop();if(/^(SCRIPT|LINK|STYLE|BASE|IFRAME|OBJECT|EMBED)$/i.test(e.tagName))return true;if(e.getAttributeNames&&e.getAttributeNames().some(a=>/^on/i.test(a)))return true;for(const c of e.children)q.push(c);}return false;};
const walk=(ns,fn)=>{for(const n of ns){if(n.nodeType===3){if(fn(n))return true;}else if(n.childNodes&&walk(n.childNodes,fn))return true;}return false;};
const tval=n=>n.nodeValue!=null?n.nodeValue:n.text||'';
const ttxt=ns=>{let s='';walk(ns,n=>{s+=tval(n);});return s;};
const tpos=(ns,t,o)=>{let s=0,p=-1;walk(ns,n=>{if(n===t){p=s+o;return true;}s+=tval(n).length;});return p;};
const tat=(ns,o)=>{let s=0,h=null,z=null;walk(ns,n=>{const l=tval(n).length;z=n;if(o<=s+l){h=[n,M.max(0,o-s)];return true;}s+=l;});return h||(z?[z,tval(z).length]:null);};
const patch=c=>{
if(!view||!c||!N(c.from)||c.from<1||typeof c.html!=='string'||(c.until!=null&&(!N(c.until)||c.until<1))||(c.delta!=null&&!N(c.delta)))return false;
const{doc,win,each,add,drop}=view;if(!doc||!doc.body)return false;
const at=l=>doc.body.querySelector(':scope > [data-source-line="'+l+'"]'),st0=at(c.from),en=c.until!=null?at(c.until):null;
if(!st0||(c.until!=null&&!en)||/<(link|style|script|base|iframe|object|embed)\b/i.test(c.html))return false;
const pd=new DOMParser().parseFromString(c.html,'text/html');if(pd.head.childNodes.length||bad(pd.body))return false;
const old=[];for(let n=st0;n!==en;n=n.nextSibling){if(!n)return false;old.push(n);}
const inOld=n=>!!n&&old.some(o=>o===n||(o.contains&&o.contains(n))),sx=(win&&win.scrollX)||0,sy=(win&&win.scrollY)||0;
let anc=null,atop=0;if(sy>0&&st0.getBoundingClientRect().top<0){const vh=(win&&win.innerHeight)||Infinity;for(let e=en;e;e=e.nextElementSibling){const t=e.getBoundingClientRect().top;if(t>=0&&t<vh){anc=e;atop=t;break;}}}
const ae=doc.activeElement,sf=inOld(ae)?{id:ae.id||(ae.getAttribute&&ae.getAttribute('id')),l:ae.getAttribute&&ae.getAttribute(L[0]),t:ae.tagName}:null;
let ss=null;try{const sl=win&&win.getSelection&&win.getSelection();if(sl&&sl.rangeCount){const r=sl.getRangeAt(0);if(inOld(r.startContainer)&&inOld(r.endContainer)){const a=tpos(old,r.startContainer,r.startOffset),b=tpos(old,r.endContainer,r.endOffset);if(a>=0&&b>=a)ss=[a,b,ttxt(old).slice(a,b)];}}}catch(_){}
suppressUntil=Date.now()+400;
if(c.delta){const lat=[];for(let e=en;e;e=e.nextElementSibling)lat.push(e);each(lat,e=>{for(const k of L)if(e.hasAttribute(k))e.setAttribute(k,P(e.getAttribute(k))+c.delta);});}
drop(old);for(const n of old)n.remove();
const fr=Array.from(pd.body.childNodes),fg=doc.createDocumentFragment();fg.append(...fr);doc.body.insertBefore(fg,en);add(fr);
try{
if(anc){const dy=anc.getBoundingClientRect().top-atop;if(dy&&win.scrollTo)win.scrollTo(sx,M.max(0,sy+dy));}
if(sf){const q=fn=>{const s=fr.filter(n=>n.nodeType===1);while(s.length){const e=s.shift();if(fn(e))return e;for(const x of e.children)s.push(x);}return null;};const tg=(sf.id&&q(e=>(e.id||e.getAttribute('id'))===sf.id))||(sf.l&&q(e=>e.getAttribute(L[0])===sf.l))||q(e=>e.tagName===sf.t)||fr.find(n=>n.nodeType===1);if(tg&&tg.focus)tg.focus({preventScroll:true});}
if(ss&&win&&win.getSelection){const sl=win.getSelection();sl.removeAllRanges();const nt=ttxt(fr);if(doc.createRange&&ss[1]<=nt.length&&nt.slice(ss[0],ss[1])===ss[2]){const a=tat(fr,ss[0]),b=tat(fr,ss[1]);if(a&&b){const r=doc.createRange();r.setStart(a[0],a[1]);r.setEnd(b[0],b[1]);sl.addRange(r);}}}
}catch(_){}
return true;
};
const leave=()=>{if(view)view.stop();view=null;},load=()=>{loading=true;wait=[];leave();f.src=u+'?v='+newest;};
const show=c=>{if(loading&&F==='html'){wait.push(c);return;}if(c.version<=shown)return;if(c.type==='patch'&&c.version===shown+1&&patch(c))shown=c.version;else load();};
const ver=()=>{if(F!=='html')return newest;try{return f.contentWindow.performance.getEntriesByType('navigation')[0].serverTiming.find(e=>e.name==='v').duration;}catch(_){}try{return P(f.contentDocument.querySelector('meta[name="weavon-version"]').content);}catch(_){return-1;}};
const loaded=()=>{loading=false;leave();shown=ver();if(F!=='pdf')try{view=watch(f.contentDocument,f.contentWindow);}catch(_){}const q=wait;wait=[];q.forEach(show);};
f.addEventListener('load',loaded);if(ver()>=0&&F==='html'&&f.contentDocument.readyState==='complete')loaded();
const conn=m=>{const rst=m.version<newest||(srv!==null&&m.server!==srv);srv=m.server;if(rst){newest=m.version;load();}else if(m.version>newest){newest=m.version;show({type:'reload',version:newest});}};
const recv=ev=>{try{const m=JSON.parse(ev.data);if(m.type==='connected')return conn(m);if(m.type==='scroll')return toLine(m.line);if((m.type!=='reload'&&m.type!=='patch')||m.version<=newest)return;newest=m.version;show(m);}catch(_){}};
const listen=()=>{if(typeof EventSource==='undefined')return void setTimeout(connect,500);const es=new EventSource('/events?patch');for(const n of['connected','reload','patch','scroll'])es.addEventListener(n,recv);let ref=false;es.onerror=()=>{if(ref||es.readyState!==2)return;ref=true;setTimeout(connect,500);};};
const connect=()=>{let ws;try{ws=new WebSocket((location.protocol==='https:'?'wss:':'ws:')+'//'+location.host+'/ws?patch');}catch(_){return listen();}ws.onmessage=ev=>{ret=3;recv(ev);};ws.onclose=()=>ret-->0?setTimeout(connect,500):listen();};
connect();
})();
