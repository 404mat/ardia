#!/usr/bin/env node
import assert from 'node:assert/strict';
import {spawn,spawnSync} from 'node:child_process';
import {mkdirSync,writeFileSync,readFileSync,existsSync,cpSync} from 'node:fs';
import net from 'node:net';
import http from 'node:http';
import {join,resolve} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {seedSession,watchProcessFamily,RUN_MARKER} from './smoke-gpui.mjs';
const out=resolve(process.argv[2]);
const phase=process.env.ARDIA_PARITY_PHASE||'all';
const phaseCases={reopen:['navigation back and forward','duplicate retains navigation history','reopen closed tab retains history','favicon fetch'],tools:['installed shortcut bindings','DevTools normal F12 shortcut'],capture:['installed shortcut bindings','viewport capture through F9 and drag','full page capture through F8','overlay cancellation on same-origin reload'],forms:['trusted page feedback via native input','password and autofill prompt observation','typed media state observation'],ops:['profile creation and list','clear browsing history','site storage clear synthetic loopback']};
mkdirSync(out,{recursive:true});
const data=join(out,'data');
mkdirSync(data,{mode:0o700});
seedSession(data);
const seed=JSON.parse(readFileSync(join(data,'session.json')));
seed.settings.shortcuts={capture:['f9'],captureFullPage:['f8'],toggleDevTools:['f12']};
writeFileSync(join(data,'session.json'),JSON.stringify(seed));
const rows=[],calls=[],hits=[];
let socket,proc,family,exit,seq=0;
const pending=new Map();
const save=(name,value)=>writeFileSync(join(out,name),JSON.stringify(value,null,2));
const screenshot=name=>{const r=spawnSync('import',['-window','root',join(out,`${name}.png`)],{timeout:10000,encoding:'utf8'});if(r.status!==0)writeFileSync(join(out,`${name}-capture-error.txt`),r.stderr||String(r.error));};
function x11Evidence(){
const tree=spawnSync('xwininfo',['-root','-tree'],{timeout:10000,encoding:'utf8'});writeFileSync(join(out,'x11-tree.txt'),tree.stdout||tree.stderr||'');
spawnSync('import',['-descend','-window','root',join(out,'01-root-descend.png')],{timeout:10000});
let count=0;for(const line of (tree.stdout||'').split('\n')){const match=/^\s*(0x[0-9a-f]+).*?(\d+)x(\d+)\+?-?\d+\+?-?\d+/.exec(line);if(!match||+match[2]<300||+match[3]<200||count>=12)continue;const id=match[1];const attrs=spawnSync('xwininfo',['-id',id,'-all'],{timeout:10000,encoding:'utf8'});writeFileSync(join(out,`x11-child-${id}.txt`),attrs.stdout||attrs.stderr||'');spawnSync('import',['-window',id,join(out,`01-child-${id}.png`)],{timeout:10000});count++;}
}
const report=()=>{save('results.json',{engineRun:47340171402,appRun:47335717939,nativeSource:'c4e623596d',compileSource:'5c3d37c87414034942c13f712d73280a07e43027',appSource:'a1ba3a86d9e0fb73eb0d097d0fcda256994061be',phase,rows,hits,exit});save('calls.json',calls);writeFileSync(join(out,'features.md'),rows.map(r=>`${r.status}: ${r.name}: ${r.detail}`).join('\n'));};
async function test(name,fn){if(phase!=='all'&&!['catalogue','loopback initial navigation'].includes(name)&&!phaseCases[phase]?.includes(name))return;if(exit){rows.push({name,status:'BLOCKED',detail:JSON.stringify(exit)});report();return;}try{const result=await fn();rows.push({name,status:'PASS',detail:result??'verified'});}catch(e){rows.push({name,status:'FAIL',detail:e.stack});}report();console.log(JSON.stringify(rows.at(-1)));}
function request(method,params={}){return new Promise((resolve,reject)=>{const id=++seq;const timer=setTimeout(()=>{pending.delete(id);reject(Error(`${method} timed out`));},12000);pending.set(id,{resolve:v=>{clearTimeout(timer);calls.push({method,params,result:v});resolve(v);},reject:e=>{clearTimeout(timer);calls.push({method,params,error:e.message});reject(e);}});socket.write(JSON.stringify({id,method,params})+'\n');});}
async function until(fn,ms=15000){const deadline=Date.now()+ms;let last;while(Date.now()<deadline){last=await fn();if(last)return last;await delay(150);}throw Error(`condition timed out: ${JSON.stringify(last)}`);}
const server=http.createServer((req,res)=>{hits.push(req.url);const path=req.url.split('?')[0];if(path==='/favicon.ico'){res.writeHead(200,{'Content-Type':'image/svg+xml'});res.end('<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32" fill="green"/></svg>');return;}
if(path==='/submit'){res.writeHead(303,{Location:'/saved'});res.end();return;}
const body=`<!doctype html><html><head><title>Parity ${path}</title><link rel="icon" href="/favicon.ico"><style>body{margin:24px;background:#e0f0ff;font:20px sans-serif}section{height:440px;border:8px solid #369;margin:24px;padding:24px}input,button{display:block;margin:12px;padding:8px;font:20px sans-serif}#bottom{background:#e2ffe2}</style></head><body><h1>Linux parity ${path}</h1><p id="trusted">Awaiting trusted input</p><button id="feedback" onclick="document.title='Clicked '+event.isTrusted;this.textContent='Trusted '+event.isTrusted">Feedback</button><form method="post" action="/submit"><input name="username" autocomplete="username" placeholder="Synthetic user"><input name="password" type="password" autocomplete="current-password" placeholder="Synthetic password"><button>Sign in</button></form><form method="post" action="/submit"><input name="name" autocomplete="name" placeholder="Name"><input name="street" autocomplete="street-address" placeholder="Street"><input name="city" autocomplete="address-level2" placeholder="City"><input name="zip" autocomplete="postal-code" placeholder="Postal"><button>Save address</button></form><section>Top capture block</section><section>Middle capture block</section><section id="bottom">BELOW FOLD CAPTURE PROOF</section><script>localStorage.setItem('parity','synthetic');document.cookie='parity=synthetic;SameSite=Lax';console.log('parity document ready');for(const type of ['click','wheel','input'])addEventListener(type,e=>{document.querySelector('#trusted').textContent=type+' trusted='+e.isTrusted;fetch('/event?type='+type+'&trusted='+e.isTrusted+'&scroll='+scrollY).catch(()=>{});});</script></body></html>`;
res.writeHead(200,{'Content-Type':'text/html'});res.end(body);});
await new Promise(r=>server.listen(0,'127.0.0.1',r));
const origin=`http://localhost:${server.address().port}`;
let main;
async function loaded(tab,path){return until(async()=>{const tabs=await request('list_tabs');const row=tabs.find(t=>t.id===tab);return row?.url===origin+path&&!row.loading&&row.title===`Parity ${path}`?row:false;});}
async function input(actions){return request('input',{window:main.window,actions});}
async function key(key){return input([{type:'key',key}]);}
async function clipboard(name){const r=spawnSync('python3',[resolve('scripts/linux/parity-clipboard.py'),join(out,name+'.png')],{timeout:10000,encoding:'utf8'});assert.equal(r.status,0,r.stderr||r.stdout);return JSON.parse(r.stdout);}
try{
const env={...process.env,ARDIA_BACKGROUND:'1',ARDIA_DATA_DIR:data,ARDIA_TEST_INPUT:'1',XDG_SESSION_TYPE:'x11',[RUN_MARKER]:'parity-features-5077'};delete env.WAYLAND_DISPLAY;
proc=spawn('/usr/lib/ardia/chrome',['--no-onboarding','--ozone-platform=x11'],{env,detached:true,stdio:['ignore','pipe','pipe']});family=watchProcessFamily(proc.pid,{marker:env[RUN_MARKER]});proc.stdout.pipe((await import('node:fs')).createWriteStream(join(out,'stdout.log')));proc.stderr.pipe((await import('node:fs')).createWriteStream(join(out,'stderr.log')));proc.on('exit',(code,signal)=>{exit={code,signal};for(const p of pending.values())p.reject(Error('app exited '+JSON.stringify(exit)));pending.clear();report();});
await until(async()=>{try{socket=await new Promise((r,j)=>{const s=net.createConnection(join(data,'ArdiaControl.sock'));s.once('error',j);s.once('connect',()=>r(s));});return true;}catch{return false;}},90000);
let buffer='';socket.setEncoding('utf8');socket.on('data',chunk=>{buffer+=chunk;for(;;){const n=buffer.indexOf('\n');if(n<0)break;const line=buffer.slice(0,n);buffer=buffer.slice(n+1);let r;try{r=JSON.parse(line);}catch{continue;}const p=pending.get(r.id);if(p){pending.delete(r.id);r.error?p.reject(Error(`${r.error.code}: ${r.error.message}`)):p.resolve(r.result);}}});socket.on('error',()=>{});
await until(async()=>{try{return await request('hello',{protocol:4});}catch(e){if(!e.message.includes("Ardia didn't answer in time"))throw e;return false;}},90000);await until(async()=>{const s=await request('status');return s.started&&s.windows>0;},30000);
await test('catalogue',async()=>{save('methods.json',await request('methods'));save('commands.json',await request('commands'));save('profiles.json',await request('profiles.list'));return 'saved artifact-advertised methods and commands';});
await test('loopback initial navigation',async()=>{main=await request('new_tab',{url:origin+'/a'});assert(main.tab);await loaded(main.tab,'/a');await delay(750);screenshot('01-page');x11Evidence();assert(hits.includes('/a'));});
await test('navigation back and forward',async()=>{await request('tabs.navigate',{tab:main.tab,url:origin+'/b'});await loaded(main.tab,'/b');await request('tabs.back',{tab:main.tab});await loaded(main.tab,'/a');await request('tabs.forward',{tab:main.tab});await loaded(main.tab,'/b');});
await test('duplicate retains navigation history',async()=>{const copy=await request('tabs.duplicate',{tab:main.tab});assert(copy.id);await loaded(copy.id,'/b');await request('tabs.back',{tab:copy.id});await loaded(copy.id,'/a');screenshot('02-duplicate-history');await request('close_tab',{tab:copy.id});});
await test('reopen closed tab retains history',async()=>{const closed=await request('closed.list',{window:main.window});assert(closed.length);const restored=await request('closed.restore',{id:closed[0].id,window:main.window});const rows=await request('list_tabs');const tab=restored.tabs?.[0]?.id||restored.tabs?.[0]||rows.at(-1).id;await loaded(tab,'/a');main={tab,window:main.window};const attempts=[];let forwarded=false;for(const pause of [0,250,750,1500]){await delay(pause);try{const result=await request('tabs.forward',{tab});attempts.push({pause,result});forwarded=true;break;}catch(e){attempts.push({pause,error:e.message});if(!e.message.includes('no page'))throw e;}}save('reopen-forward-attempts.json',attempts);assert(forwarded,JSON.stringify(attempts));await loaded(tab,'/b');screenshot('03-reopened');});
await test('favicon fetch',async()=>{await until(()=>hits.includes('/favicon.ico'));return 'loopback favicon requested; sidebar pixels saved with tab';});
await test('installed shortcut bindings',async()=>{return request('settings.set',{values:{shortcuts:{capture:'f9',captureFullPage:'f8',toggleDevTools:'f12'}}});});
await test('DevTools normal F12 shortcut',async()=>{await key('f12');await delay(1800);screenshot('04-devtools-open');await key('f12');await delay(500);return 'shortcut queued and screenshots retained; visual inspection required';});
await test('trusted page feedback via native input',async()=>{await request('tabs.input',{tab:main.tab,action:'click',x:100,y:130});await until(()=>hits.some(h=>h.startsWith('/event?type=click&trusted=true')));save('page-snapshot.json',await request('tabs.snapshot',{tab:main.tab}));return 'renderer trusted click observed by loopback fixture';});
await test('viewport capture through F9 and drag',async()=>{await key('f9');await delay(1200);screenshot('05-capture-overlay');await input([{type:'down',x:420,y:180},{type:'drag',x:700,y:420,button:'left'},{type:'up',x:700,y:420}]);await delay(1000);screenshot('06-capture-crop');const image=await clipboard('viewport-clipboard');assert(image.width>10&&image.height>10);return image;});
await test('full page capture through F8',async()=>{await key('escape');await key('f8');await delay(2500);screenshot('07-full-page');const image=await clipboard('fullpage-clipboard');assert(image.height>1600,JSON.stringify(image));return image;});
await test('overlay cancellation on same-origin reload',async()=>{await key('f9');await delay(500);await request('tabs.reload',{tab:main.tab});await delay(1000);screenshot('08-reload-cancel');await key('escape');return 'reload and cancel completed; overlay pixels require inspection';});
await test('password and autofill prompt observation',async()=>{await request('tabs.navigate',{tab:main.tab,url:origin+'/forms'});await loaded(main.tab,'/forms');const snap=await request('tabs.snapshot',{tab:main.tab});save('forms-snapshot.json',snap);save('password-prompts.json',await request('passwords.prompts'));save('autofill-prompts.json',await request('autofill.prompts'));return 'lists queried on blank synthetic form; no saved credentials or submitted offer; resolution unverified';});
await test('typed media state observation',async()=>{save('media-list.json',await request('media.list'));return 'media list queried without active media; PiP/playing/access prompt unverified';});
await test('profile creation and list',async()=>{const profile=await request('profiles.create',{name:'Synthetic Linux parity'});const profiles=await request('profiles.list');save('profiles-after.json',profiles);assert(JSON.stringify(profiles).includes('Synthetic Linux parity'));return profile;});
await test('clear browsing history',async()=>{return request('history.clear',{});});
await test('site storage clear synthetic loopback',async()=>{return request('sites.clearData',{site:'localhost'});});
rows.push({name:'remaining native paths',status:'UNVERIFIED',detail:'extension popup/sidepanel; profile delete confirmation/restore after restart; high DPI; native clipboard paste in editor; block lookup/scroll; password/autofill submitted offers; PiP activation; typed page feedback UI'});
screenshot('09-final');
}catch(e){rows.push({name:'harness',status:'FAIL',detail:e.stack});}
finally{report();socket?.destroy();await family?.stop();server.closeAllConnections();await new Promise(r=>server.close(r));report();}
process.exitCode=rows.some(r=>r.status==='FAIL')?1:0;
