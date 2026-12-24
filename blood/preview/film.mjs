// Drives the preview over CDP and films it: node film.mjs out
import {spawn} from 'node:child_process'; import fs from 'node:fs'
const out=process.argv[2]||'run'; fs.rmSync(out,{recursive:true,force:true}); fs.mkdirSync(out)
const ch=spawn('/usr/bin/google-chrome-stable',['--headless=new','--no-sandbox','--remote-debugging-port=9333','--user-data-dir=/tmp/filmprof','--window-size=1440,900','--hide-scrollbars','about:blank'],{stdio:'ignore'})
const sleep=ms=>new Promise(r=>setTimeout(r,ms))
let t; for(let i=0;i<50;i++){try{t=(await(await fetch('http://127.0.0.1:9333/json')).json()).find(x=>x.type=='page');if(t)break}catch{}await sleep(200)}
const ws=new WebSocket(t.webSocketDebuggerUrl); await new Promise(r=>ws.onopen=r)
let id=0; const wait=new Map(); const frames=[]; let on=false; const logs=[]
ws.onmessage=e=>{const m=JSON.parse(e.data); if(m.id){wait.get(m.id)?.(m);return}
 if(m.method=='Page.screencastFrame'){send('Page.screencastFrameAck',{sessionId:m.params.sessionId}); if(on){const n=`${out}/${String(frames.length).padStart(5,'0')}.jpg`; fs.writeFileSync(n,Buffer.from(m.params.data,'base64')); frames.push([n,m.params.metadata.timestamp])}}
 if(m.method=='Runtime.exceptionThrown'||m.method=='Runtime.consoleAPICalled'||m.method=='Log.entryAdded')logs.push(JSON.stringify(m.params).slice(0,400))}
const send=(method,params={})=>new Promise(r=>{const i=++id;wait.set(i,r);ws.send(JSON.stringify({id:i,method,params}))})
await send('Page.enable');await send('Runtime.enable');await send('Log.enable')
await send('Emulation.setDeviceMetricsOverride',{width:1440,height:900,deviceScaleFactor:1,mobile:false})
await send('Page.navigate',{url:'http://127.0.0.1:4173/?film'}); await sleep(1800)
let px=720,py=450,down=false; const marks=[]
const mouse=(type,x,y,extra={})=>send('Input.dispatchMouseEvent',{type,x,y,button:down||type!='mouseMoved'?'left':'none',buttons:down?1:0,clickCount:1,...extra})
const move=async(x,y,ms=350)=>{const n=Math.max(2,Math.round(ms/16)),x0=px,y0=py;for(let i=1;i<=n;i++){const q=i/n,e=q*q*(3-2*q);px=x0+(x-x0)*e;py=y0+(y-y0)*e;await mouse('mouseMoved',px,py);await sleep(12)}}
const click=async()=>{down=true;await mouse('mousePressed',px,py);await sleep(50);down=false;await mouse('mouseReleased',px,py)}
const press=async()=>{down=true;await mouse('mousePressed',px,py)}, release=async()=>{down=false;await mouse('mouseReleased',px,py)}
const mark=n=>marks.push([n,frames.length])
const script=(await import(process.argv[3]?fs.realpathSync(process.argv[3]):'./script.mjs')).default
await send('Page.startScreencast',{format:'jpeg',quality:88,everyNthFrame:1}); await sleep(200); on=true
await script({move,click,press,release,sleep,mark,send}); on=false
let list='';for(let i=0;i<frames.length;i++){const d=i+1<frames.length?frames[i+1][1]-frames[i][1]:.3;list+=`file '${fs.realpathSync(frames[i][0])}'\nduration ${Math.max(.001,d).toFixed(4)}\n`}
fs.writeFileSync(`${out}/list.txt`,list)
const dur=frames.at(-1)[1]-frames[0][1]; console.log(JSON.stringify({frames:frames.length,dur,fps:frames.length/dur,marks,logs:logs.slice(0,8)}))
ws.close();ch.kill();process.exit(0)
