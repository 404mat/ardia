#!/usr/bin/env node
import assert from 'node:assert/strict';
import {spawn,spawnSync} from 'node:child_process';
import {mkdirSync,writeFileSync,readFileSync,existsSync,cpSync,readdirSync,statSync} from 'node:fs';
import net from 'node:net';
import http from 'node:http';
import {join,resolve} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {seedSession,watchProcessFamily,RUN_MARKER} from './smoke-gpui.mjs';
const out=resolve(process.argv[2]);
const phase='all';
const phaseCases={plain:['plain close and reopen retains history'],extensions:['scratch extension registered','extension action popup normal input','extension side panel normal input'],profiles:['secondary profile close and restart','restore initially unloaded secondary profile','delete synthetic profile normal confirmation'],reopen:['navigation back and forward','duplicate retains navigation history','reopen closed tab retains history','favicon fetch'],tools:['installed shortcut bindings','DevTools normal F12 shortcut'],capture:['installed shortcut bindings','viewport capture through F9 and drag','full page capture through F8','overlay cancellation on same-origin reload'],forms:['trusted page feedback via native input','password and autofill prompt observation','typed media state observation'],ops:['profile creation and list','clear browsing history','site storage clear synthetic loopback']};
mkdirSync(out,{recursive:true});
const data=join(out,'data');
mkdirSync(data,{mode:0o700});
seedSession(data);
const seed=JSON.parse(readFileSync(join(data,'session.json')));
seed.settings.shortcuts={capture:['f9'],captureFullPage:['f8'],toggleDevTools:['f12']};
writeFileSync(join(data,'session.json'),JSON.stringify(seed));
let latest;const states=[];const rows=[],calls=[],hits=[],navigationReports=[],historySnapshots=[];let stage='boot';
let socket,proc,family,exit,seq=0,nativePage;
const pending=new Map();
function xdo(args){const result=spawnSync('xdotool',args,{timeout:10000,encoding:'utf8'});assert.equal(result.status,0,result.stderr||String(result.error));}
function historySidecars(){const rows=[];let examined=0;function walk(dir,depth){if(depth>6||examined>4000)return;let names;try{names=readdirSync(dir,{withFileTypes:true});}catch{return;}for(const entry of names){examined++;const path=join(dir,entry.name);if(entry.isDirectory()){if(entry.name==='Ardia Tab History'){for(const file of readdirSync(path)){try{const data=JSON.parse(readFileSync(join(path,file),'utf8'));const bytes=Buffer.from(data.state||'','base64');if(bytes.length>=16)rows.push({appKey:Buffer.from(file.replace(/\.new$/,''),'hex').toString(),file,version:bytes.readInt32LE(4),selected:bytes.readInt32LE(8),count:bytes.readInt32LE(12),path:new URL(data.url).pathname});}catch{}}}else if(!['Cache','Code Cache','GPUCache','Crashpad'].includes(entry.name))walk(path,depth+1);}}}walk(data,0);return rows;}
async function historyCheckpoint(label,tab,wait=600){stage=label;await delay(wait);historySnapshots.push({label,at:Date.now(),tab,shared:await request('tabs.get',{tab}),disk:historySidecars(),reports:navigationReports.slice(-12)});save('history-snapshots.json',historySnapshots);}
async function clickFixture(name){assert(nativePage,'No Chromium X11 child found');const snapshot=await request('tabs.snapshot',{tab:main.tab});const ref=snapshot.refs.find(ref=>ref.name===name&&ref.box);assert(ref,'Fixture element missing: '+name);const[x,y,w,h]=ref.box;xdo(['windowfocus',nativePage]);xdo(['mousemove','--window',nativePage,String(Math.round(x+w/2)),String(Math.round(y+h/2)),'click','1']);}
function typeSynthetic(value){xdo(['type','--clearmodifiers','--delay','1','--',value]);}
const save=(name,value)=>writeFileSync(join(out,name),JSON.stringify(value,null,2));
const screenshot=name=>{const r=spawnSync('import',['-window','root',join(out,`${name}.png`)],{timeout:10000,encoding:'utf8'});if(r.status!==0)writeFileSync(join(out,`${name}-capture-error.txt`),r.stderr||String(r.error));};
function x11Evidence(){
const tree=spawnSync('xwininfo',['-root','-tree'],{timeout:10000,encoding:'utf8'});writeFileSync(join(out,'x11-tree.txt'),tree.stdout||tree.stderr||'');
spawnSync('import',['-descend','-window','root',join(out,'01-root-descend.png')],{timeout:10000});
let count=0;for(const line of (tree.stdout||'').split('\n')){const match=/^\s*(0x[0-9a-f]+).*?(\d+)x(\d+)\+?-?\d+\+?-?\d+/.exec(line);if(!match||+match[2]<300||+match[3]<200||count>=12)continue;const id=match[1];if(line.includes(' - Ardia'))nativePage=id;const attrs=spawnSync('xwininfo',['-id',id,'-all'],{timeout:10000,encoding:'utf8'});writeFileSync(join(out,`x11-child-${id}.txt`),attrs.stdout||attrs.stderr||'');spawnSync('import',['-window',id,join(out,`01-child-${id}.png`)],{timeout:10000});count++;}
}
const report=()=>{save('results.json',{engineRun:47422053757,appRun:47458862093,nativeSource:'c4cc6de14325a093e288de18b121546289350462',nativeBuild:'opt-in shared-client build on X11',appSource:'cb89a05f73d4eedd088f138acfab2364326756f6',phase,rows,hits,exit});save('calls.json',calls);writeFileSync(join(out,'features.md'),rows.map(r=>`${r.status}: ${r.name}: ${r.detail}`).join('\n'));};
async function test(name,fn){if(phase!=='all'&&!['catalogue','loopback initial navigation'].includes(name)&&!phaseCases[phase]?.includes(name))return;if(exit){rows.push({name,status:'BLOCKED',detail:JSON.stringify(exit)});report();return;}try{stage=name;const result=await fn();rows.push({name,status:result?.status||'PASS',detail:result?.detail??result??'verified'});}catch(e){rows.push({name,status:'FAIL',detail:e.stack});}report();console.log(JSON.stringify(rows.at(-1)));}
function request(method,params={},timeoutMs=12000){return new Promise((resolve,reject)=>{const id=++seq;const timer=setTimeout(()=>{pending.delete(id);reject(Error(`${method} timed out`));},timeoutMs);pending.set(id,{resolve:v=>{clearTimeout(timer);calls.push({method,params,result:v});resolve(v);},reject:e=>{clearTimeout(timer);calls.push({method,params,error:e.message});reject(e);}});socket.write(JSON.stringify({id,method,params})+'\n');});}
async function until(fn,ms=15000){const deadline=Date.now()+ms;let last;while(Date.now()<deadline){last=await fn();if(last)return last;await delay(150);}throw Error(`condition timed out: ${JSON.stringify(last)}`);}
const server=http.createServer((req,res)=>{hits.push(req.url);if(req.url.startsWith('/state?')){try{latest=JSON.parse(new URL(req.url,'http://localhost').searchParams.get('data'));states.push(latest);}catch{}res.writeHead(204);res.end();return;}const path=req.url.split('?')[0];if(path==='/favicon.ico'){res.writeHead(200,{'Content-Type':'image/svg+xml'});res.end('<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32" fill="green"/></svg>');return;}
if(path==='/navigation-report'){try{navigationReports.push({stage,received:Date.now(),data:JSON.parse(new URL(req.url,'http://localhost').searchParams.get('data'))});save('navigation-reports.json',navigationReports);}catch{}}
if(path==='/navigation-report'||path==='/extension-report'){res.writeHead(204);res.end();return;}
if(path==='/submit'){res.writeHead(303,{Location:'/saved'});res.end();return;}
let body=path==='/iframe-parent'?'<html><head><title>Fresh iframe host</title></head><body style="margin:0"><iframe src="/iframe-child" style="display:block;border:0;width:100vw;height:100vh"></iframe></body></html>':readFileSync(resolve('scripts/media-fixture.html'),'utf8');
if(path==='/saved')body=body.replace(/<form[\s\S]*?<\/form>/g,'');
res.writeHead(200,{'Content-Type':'text/html'});res.end(body);});
await new Promise(r=>server.listen(0,'127.0.0.1',r));
const origin=`http://localhost:${server.address().port}`;
let extensionDir;
if(phase==='extensions'){extensionDir=join(out,'synthetic-extension');mkdirSync(extensionDir);const files={'manifest.json':JSON.stringify({manifest_version:3,name:'Linux 5077 synthetic views',version:'1.0',permissions:['sidePanel'],host_permissions:['http://localhost/*'],background:{service_worker:'worker.js'},content_scripts:[{matches:['http://localhost/*'],js:['content.js']}],action:{default_popup:'popup.html'},side_panel:{default_path:'panel.html'}}),'content.js':`const bar=document.createElement('div');bar.style.cssText='position:fixed;right:0;top:0;z-index:2147483647;background:#ffe8a0';bar.innerHTML='<button>Open popup</button><button>Open side panel</button>';document.body.append(bar);bar.children[0].onclick=()=>chrome.runtime.sendMessage({op:'popup'});bar.children[1].onclick=()=>chrome.runtime.sendMessage({op:'panel'});fetch('${origin}/extension-report?from=content-loaded');`,'worker.js':`chrome.runtime.onMessage.addListener((m,s)=>{const action=m.op==='popup'?chrome.action.openPopup({windowId:s.tab.windowId}):chrome.sidePanel.open({windowId:s.tab.windowId});action.then(()=>fetch('${origin}/extension-report?from='+m.op+'-accepted')).catch(e=>fetch('${origin}/extension-report?from='+encodeURIComponent(m.op+'-error:'+e.message)));});`,'popup.html':'<html><body style="margin:0;width:300px;height:220px;background:#eb3687;font:24px sans-serif">Linux 5077 popup<script src="popup.js"></script></body></html>','popup.js':`fetch('${origin}/extension-report?from=popup-loaded');setTimeout(()=>{document.body.style.width='420px';document.body.style.height='280px';fetch('${origin}/extension-report?from=popup-resized');},1500);setTimeout(()=>window.close(),11000);`,'panel.html':'<html><body style="margin:0;background:#32cf77;font:24px sans-serif">Linux 5077 side panel<script src="panel.js"></script></body></html>','panel.js':`fetch('${origin}/extension-report?from=panel-loaded');`};for(const[name,text]of Object.entries(files))writeFileSync(join(extensionDir,name),text);}
let main;
async function loaded(tab,path){return until(async()=>{const tabs=await request('list_tabs');const row=tabs.find(t=>t.id===tab);return row?.url===origin+path&&!row.loading?row:false;});}
async function input(actions){return request('input',{window:main.window,actions});}
async function key(key){return input([{type:'key',key}]);}
async function clipboard(name){const r=spawnSync('python3',[resolve('scripts/linux/parity-clipboard.py'),join(out,name+'.png')],{timeout:10000,encoding:'utf8'});assert.equal(r.status,0,r.stderr||r.stdout);return JSON.parse(r.stdout);}
async function startApp(){exit=undefined;nativePage=undefined;
const env={...process.env,ARDIA_BACKGROUND:phase==='profiles'?'0':'1',ARDIA_LOG:'warn,ardia_app::program_control=trace,ardia_app::reconcile=debug',ARDIA_DATA_DIR:data,ARDIA_TEST_INPUT:'1',XDG_SESSION_TYPE:'x11',[RUN_MARKER]:'parity-features-5077'};delete env.WAYLAND_DISPLAY;
proc=spawn('/usr/lib/ardia/chrome',['--no-onboarding','--ozone-platform=x11',...(extensionDir?['--load-extension='+extensionDir]:[])],{env,detached:true,stdio:['ignore','pipe','pipe']});family=watchProcessFamily(proc.pid,{marker:env[RUN_MARKER]});proc.stdout.pipe((await import('node:fs')).createWriteStream(join(out,'stdout.log')));proc.stderr.pipe((await import('node:fs')).createWriteStream(join(out,'stderr.log')));proc.on('exit',(code,signal)=>{exit={code,signal};for(const p of pending.values())p.reject(Error('app exited '+JSON.stringify(exit)));pending.clear();report();});
await until(async()=>{try{socket=await new Promise((r,j)=>{const s=net.createConnection(join(data,'ArdiaControl.sock'));s.once('error',j);s.once('connect',()=>r(s));});return true;}catch{return false;}},90000);
let buffer='';socket.setEncoding('utf8');socket.on('data',chunk=>{buffer+=chunk;for(;;){const n=buffer.indexOf('\n');if(n<0)break;const line=buffer.slice(0,n);buffer=buffer.slice(n+1);let r;try{r=JSON.parse(line);}catch{continue;}const p=pending.get(r.id);if(p){pending.delete(r.id);r.error?p.reject(Error(`${r.error.code}: ${r.error.message}`)):p.resolve(r.result);}}});socket.on('error',()=>{});
await until(async()=>{try{return await request('hello',{protocol:4});}catch(e){if(!e.message.includes("Ardia didn't answer in time")&&!e.message.includes("Control is off"))throw e;return false;}},90000);await until(async()=>{const s=await request('status');return s.started&&s.windows>0;},30000);
}
async function quitApp(){await request('quit');socket.destroy();await until(()=>exit,30000);assert.equal(exit.code,0,JSON.stringify(exit));await family.stop();}
try{
await startApp();
await test('catalogue',async()=>{save('methods.json',await request('methods'));save('commands.json',await request('commands'));save('profiles.json',await request('profiles.list'));return 'saved artifact-advertised methods and commands';});
await test('loopback initial navigation',async()=>{main=await request('new_tab',{url:origin+'/a'});assert(main.tab);await loaded(main.tab,'/a');await delay(750);screenshot('01-page');x11Evidence();assert(hits.includes('/a'));});

async function state(){await delay(300);save('states.json',states);return latest;}
async function pageInput(action,target,delta=0){const point=(await state()).rects[target];try{return await request('tabs.input',{tab:main.tab,action,x:point.x,y:point.y,...(action==='wheel'?{deltaX:delta,deltaY:0}:{})});}catch(e){if(!/no ac_tab_input|not implemented|unsupported/.test(e.message))throw e;const visible=spawnSync('xdotool',['search','--onlyvisible','--class','^Ardia$'],{encoding:'utf8'});nativePage=(visible.stdout||'').trim().split('\n').filter(Boolean).at(-1)||nativePage;assert(nativePage);xdo(['windowfocus',nativePage]);xdo(['mousemove','--window',nativePage,String(Math.round(point.x)),String(Math.round(point.y)),'click',action==='click'?'1':delta>0?'7':'6']);save('native-input-fallback.json',{reason:e.message,method:'xdotool discrete wheel or click to disposable X11 child',action,target,delta});}}

const checks=[];
async function check(label,paused){
 await delay(700);const s=await state();const media=await request('media.list');const tab=await request('tabs.get',{tab:main.tab});
 const row={label,utc:new Date().toISOString(),state:s,media,tab};checks.push(row);save('document-checks.json',checks);
 assert.equal(s.paused,paused,label+' renderer');assert.equal(media.find(m=>m.tab===main.tab)?.state,paused?'paused':'playing',label+' app');return row;
}
await test('restored muted media and document navigation',async()=>{
 await request('tabs.navigate',{tab:main.tab,url:origin+'/muted-a'});await loaded(main.tab,'/muted-a');
 await request('tabs.navigate',{tab:main.tab,url:origin+'/muted-b'});await loaded(main.tab,'/muted-b');await delay(600);
 await pageInput('click','pip');const initial=await check('before-history',false);
 await request('tabs.back',{tab:main.tab});await loaded(main.tab,'/muted-a');
 await request('tabs.forward',{tab:main.tab});await loaded(main.tab,'/muted-b');await delay(600);
 await pageInput('click','pip');const restored=await check('restored-playing',false);
 assert.equal(restored.state.instance,initial.state.instance,'history document instance');assert(restored.state.muted);
 assert(states.some(s=>s.reason==='pageshow'&&s.persisted===true&&s.instance===restored.state.instance),'persisted pageshow missing');screenshot('restored-playing');
 await request('media.control',{tab:main.tab,action:'pause'});const paused=await check('ardia-paused',true);
 await request('media.control',{tab:main.tab,action:'play'});const resumed=await check('ardia-resumed',false);
 const advance=(resumed.state.time-paused.state.time+resumed.state.duration)%resumed.state.duration;assert(advance>0.1,'resume time did not advance');save('resume-advance.json',{seconds:advance});
 await pageInput('click','hash');const hash=await check('hash-playing',false);assert.equal(hash.state.instance,resumed.state.instance);assert.equal(hash.tab.url,origin+'/muted-b#retained');screenshot('hash-playing');
 await request('tabs.navigate',{tab:main.tab,url:'about:blank'});await until(async()=>{const t=await request('tabs.get',{tab:main.tab});return t.url==='about:blank'&&!t.loading;});
 await delay(500);const passive=[];const start=Date.now();for(let n=0;n<=50;n++){await delay(Math.max(0,start+n*100-Date.now()));passive.push({elapsedMs:Date.now()-start,media:await request('media.list'),tab:await request('tabs.get',{tab:main.tab})});save('blank-passive.json',{inputDuringWindow:false,samples:passive});}
 assert(passive.every(s=>s.media.length===0&&s.tab.url==='about:blank'),'blank row returned');screenshot('blank-empty');
 await request('tabs.navigate',{tab:main.tab,url:origin+'/iframe-parent'});await loaded(main.tab,'/iframe-parent');
 await until(()=>latest?.path==='/iframe-child'&&latest?.parentPath==='/iframe-parent');await delay(500);
 const freshBefore={state:await state(),media:await request('media.list'),tab:await request('tabs.get',{tab:main.tab})};save('iframe-before.json',freshBefore);
 assert(freshBefore.media.every(m=>m.title==='5077 fresh iframe media'&&m.state==='none'),'previous media row survived new document commit');assert.equal(freshBefore.state.topFrame,false);assert.notEqual(freshBefore.state.instance,restored.state.instance);
 await pageInput('click','pip');const iframe=await check('new-iframe-playing',false);assert.equal(iframe.state.topFrame,false);assert.equal(iframe.state.parentPath,'/iframe-parent');assert.equal(iframe.media.length,1);assert.equal(iframe.media[0].title,'5077 fresh iframe media');
 const iframePassive=[];const iframeStart=Date.now();for(let n=0;n<=20;n++){await delay(Math.max(0,iframeStart+n*100-Date.now()));iframePassive.push({elapsedMs:Date.now()-iframeStart,state:latest,media:await request('media.list')});save('iframe-passive.json',{inputDuringWindow:false,samples:iframePassive});}
 assert(iframePassive.every(s=>!s.state.paused&&s.state.instance===iframe.state.instance&&s.media.length===1&&s.media[0].title==='5077 fresh iframe media'&&s.media[0].state==='playing'),'fresh iframe row mismatch');
 const iframeAdvance=(iframePassive.at(-1).state.time-iframe.state.time+iframe.state.duration)%iframe.state.duration;assert(iframeAdvance>0.5,'iframe playback time did not advance');screenshot('new-iframe-playing');
 save('regression-verdict.json',{passed:true,historyPersisted:true,hashRetained:true,blankSamples:passive.length,blankDurationMs:passive.at(-1).elapsedMs,resumeAdvance:advance,iframeSamples:iframePassive.length,iframeDurationMs:iframePassive.at(-1).elapsedMs,iframeAdvance});return 'history restoration, resume, hash retention, blank cleanup and fresh iframe media passed';
});
await test('clean quit',async()=>{await quitApp();return 'exit 0';});save('states.json',states);
}catch(e){rows.push({name:'harness',status:'FAIL',detail:e.stack});}
finally{report();socket?.destroy();await family?.stop();server.closeAllConnections();await new Promise(r=>server.close(r));report();}
process.exitCode=rows.some(r=>r.status==='FAIL')?1:0;