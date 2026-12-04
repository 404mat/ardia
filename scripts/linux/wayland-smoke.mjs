import assert from 'node:assert/strict';
import {spawn,spawnSync} from 'node:child_process';
import {createWriteStream,mkdirSync,writeFileSync,readFileSync,existsSync} from 'node:fs';
import net from 'node:net';
import http from 'node:http';
import {join,resolve} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
const out=resolve(process.argv[2]);
mkdirSync(out,{recursive:true,mode:0o700});
const data=join(out,'data');mkdirSync(data,{mode:0o700});
const settings={defaultProfileId:'default',onboardingCompleted:true,cliControl:true,restoreSession:true,warnBeforeQuitting:false,warnBeforeClosingWindow:false,warnBeforeClosingLastTab:false,pageFrameZeroInFullScreen:true};
writeFileSync(join(data,'session.json'),JSON.stringify({version:9,profiles:{default:{id:'default',name:'Synthetic',color:'#007AFF',icon:null,createdAt:1}},profileOrder:['default'],windows:[{id:'smoke-w1',profileId:'default',incognito:false,sidebarOpen:true,frame:[80,80,1080,720],createdAt:1,tabIds:[],activeTabIds:{}}],windowOrder:['smoke-w1'],focusedWindowId:'smoke-w1',tabs:[],groups:[],splits:[],closedTabs:[],closedWindows:[],closedGroups:[],cleanedTabs:[],settings,settingsMeta:{chosen:Object.keys(settings),inferred:[]}}));
const rows=[],calls=[],hits=[];let proc,compositor,socket,exit,mapTimer,seq=0;const pending=new Map();
const save=(name,value)=>writeFileSync(join(out,name),JSON.stringify(value,null,2));
const report=()=>{save('results.json',{engineRun:47415719368,engineArtifact:15883962358,engineSource:'57acee645721a4f863613fad3889aacf34d9f8a6',appRun:47342684039,appArtifact:15846741859,appSource:'f4542b0a2432472ae9875ec58f3886d7a940e7f5',rows,hits,exit});save('calls.json',calls);};
function command(bin,args){const r=spawnSync(bin,args,{encoding:'utf8',timeout:15000});if(r.status!==0)throw Error(`${bin}: ${r.status} ${r.stderr||r.error||r.stdout}`);return r.stdout;}
async function until(fn,ms=20000){const end=Date.now()+ms;let last;while(Date.now()<end){if(exit)throw Error('app exited '+JSON.stringify(exit));last=await fn();if(last)return last;await delay(200);}throw Error('condition timed out '+JSON.stringify(last));}
async function check(name,fn){try{const detail=await fn();rows.push({name,status:'PASS',detail:detail??true});}catch(e){rows.push({name,status:'FAIL',detail:e.stack});}report();console.log(JSON.stringify(rows.at(-1)));}
function request(method,params={}){return new Promise((resolve,reject)=>{const id=++seq;const timer=setTimeout(()=>{pending.delete(id);reject(Error(method+' timed out'));},15000);pending.set(id,{resolve:v=>{clearTimeout(timer);calls.push({method,params,result:v});resolve(v);},reject:e=>{clearTimeout(timer);calls.push({method,params,error:e.message});reject(e);}});socket.write(JSON.stringify({id,method,params})+'\n');});}
const sway=(...args)=>command('swaymsg',['-r',...args]);
function tree(name){const value=JSON.parse(sway('-t','get_tree'));save(name+'.json',value);return value;}
function windows(node){return [node,...(node.nodes||[]).flatMap(windows),...(node.floating_nodes||[]).flatMap(windows)].filter(n=>n.type==='con'&&n.pid);}
function capture(name){command('grim',['-o','HEADLESS-1',join(out,name+'.png')]);return JSON.parse(command('python3',[resolve('scripts/linux/wayland-pixels.py'),join(out,name+'.png')]));}
const server=http.createServer((req,res)=>{hits.push(req.url);if(req.url.startsWith('/event')){res.end('ok');return;}res.setHeader('Content-Type','text/html');res.end(`<!doctype html><title>Wayland Fixture</title><style>html,body{margin:0;width:100%;height:100%;background:rgb(17,215,207)}button{position:absolute;left:30px;top:30px;width:160px;height:160px;border:0;background:rgb(231,37,91);color:white;font:22px sans-serif}aside{position:absolute;right:30px;bottom:30px;width:160px;height:160px;background:rgb(73,217,41)}h1{position:absolute;left:220px;top:30px}</style><h1>Wayland native page</h1><button onclick="document.title='Clicked '+event.isTrusted;this.style.background='rgb(73,217,41)';fetch('/event?trusted='+event.isTrusted)">Click fixture</button><aside></aside><script>addEventListener('wheel',e=>fetch('/event?wheel='+e.isTrusted));</script>`);});
await new Promise(r=>server.listen(0,'127.0.0.1',r));const url=`http://localhost:${server.address().port}/fixture`;
try{
const config=join(out,'sway.config');writeFileSync(config,'output HEADLESS-1 mode 1280x900\noutput HEADLESS-1 bg #303030 solid_color\nseat seat0 fallback true\ndefault_border none\nfocus_follows_mouse no\n');
const compositorEnv={...process.env,WLR_BACKENDS:'headless',WLR_RENDERER:'pixman',WLR_LIBINPUT_NO_DEVICES:'1',XDG_SESSION_TYPE:'wayland'};delete compositorEnv.DISPLAY;delete compositorEnv.WAYLAND_DISPLAY;delete compositorEnv.SWAYSOCK;
compositor=spawn('sway',['-d','-c',config],{env:compositorEnv,stdio:['ignore','pipe','pipe']});compositor.stdout.pipe(createWriteStream(join(out,'sway.stdout.log')));compositor.stderr.pipe(createWriteStream(join(out,'sway.stderr.log')));
await until(()=>existsSync(join(process.env.XDG_RUNTIME_DIR,`sway-ipc.${process.getuid()}.${compositor.pid}.sock`)),15000);
process.env.SWAYSOCK=join(process.env.XDG_RUNTIME_DIR,`sway-ipc.${process.getuid()}.${compositor.pid}.sock`);
const outputs=JSON.parse(sway('-t','get_outputs'));save('outputs.json',outputs);assert(outputs.some(o=>o.name==='HEADLESS-1'));
const fs=await import('node:fs');const display=fs.readdirSync(process.env.XDG_RUNTIME_DIR).find(n=>/^wayland-\d+$/.test(n));assert(display);process.env.WAYLAND_DISPLAY=display;
writeFileSync(join(out,'wayland-info.txt'),command('wayland-info',[]));save('seats.json',JSON.parse(sway('-t','get_seats')));
const env={...process.env,ARDIA_BACKGROUND:'1',ARDIA_DATA_DIR:data,ARDIA_TEST_INPUT:'1',ARDIA_TEST_WAYLAND_HOST:'1',XDG_SESSION_TYPE:'wayland',WAYLAND_DEBUG:'1',ARDIA_LOG:'info'};delete env.DISPLAY;
proc=spawn('/usr/lib/ardia/chrome',['--no-onboarding','--ozone-platform=wayland','--enable-logging=stderr'],{env,detached:true,stdio:['ignore','pipe','pipe']});mapTimer=setInterval(()=>{try{writeFileSync(join(out,'process.maps'),readFileSync(`/proc/${proc.pid}/maps`));}catch{}},100);proc.stdout.pipe(createWriteStream(join(out,'app.stdout.log')));proc.stderr.pipe(createWriteStream(join(out,'app.stderr.log')));proc.on('exit',(code,signal)=>{exit={code,signal};for(const p of pending.values())p.reject(Error('app exited '+JSON.stringify(exit)));pending.clear();report();});
await until(async()=>{try{socket=await new Promise((r,j)=>{const s=net.createConnection(join(data,'ArdiaControl.sock'));s.once('error',j);s.once('connect',()=>r(s));});return true;}catch{return false;}},90000);
let buffer='';socket.setEncoding('utf8');socket.on('data',chunk=>{buffer+=chunk;for(;;){const n=buffer.indexOf('\n');if(n<0)break;const line=buffer.slice(0,n);buffer=buffer.slice(n+1);let r;try{r=JSON.parse(line);}catch{continue;}const p=pending.get(r.id);if(p){pending.delete(r.id);r.error?p.reject(Error(`${r.error.code}: ${r.error.message}`)):p.resolve(r.result);}}});socket.on('error',()=>{});
await until(async()=>{try{return await request('hello',{protocol:4});}catch(e){if(!e.message.includes("didn't answer in time"))throw e;return false;}},60000);
await until(async()=>{const s=await request('status');return s.started&&s.windows>0;});
await check('shared display startup',async()=>{save('status.json',await request('status'));save('methods.json',await request('methods'));writeFileSync(join(out,'process.maps'),readFileSync(`/proc/${proc.pid}/maps`));return {pid:proc.pid,windows:windows(tree('startup-tree'))};});
const tab=await request('new_tab',{url});assert(tab.tab);
await until(async()=>{const t=(await request('list_tabs')).find(t=>t.id===tab.tab);return t?.title==='Wayland Fixture'&&!t.loading;},30000);await delay(1800);
await check('normal rounded shell limitation',async()=>{const pixels=capture('01-normal-shell');save('normal-pixels.json',pixels);assert(pixels.cyan<1000,JSON.stringify(pixels));return {pixels,expected:'Rounded page is hidden by experimental composition guard'};});
const appWindows=windows(tree('normal-tree'));assert.equal(appWindows.length,1,'embedded page must not become a separate xdg toplevel');const id=appWindows[0].id;
await request('settings.set',{values:{pageFrameZeroInFullScreen:true}});sway(`[con_id=${id}] fullscreen enable`);await delay(2500);
let rectangular;
await check('rectangular attached page pixels',async()=>{rectangular=capture('02-fullscreen');save('fullscreen-pixels.json',rectangular);save('fullscreen-status.json',await request('status'));tree('fullscreen-tree');assert(rectangular.cyan>40000&&rectangular.red>10000&&rectangular.green>10000,JSON.stringify(rectangular));const log=readFileSync(join(out,'app.stderr.log'),'utf8');assert(/get_subsurface\(/.test(log),'missing native subsurface attachment');return rectangular;});
await check('compositor pointer routing',async()=>{assert(rectangular?.red>10000,'no visible fixture target');const [x,y]=rectangular.redCenter;sway(`seat seat0 cursor set ${x} ${y}`);sway('seat seat0 cursor press button1');sway('seat seat0 cursor release button1');await until(()=>hits.includes('/event?trusted=true'),5000);capture('03-pointer');return 'trusted click delivered through headless compositor seat';});
await check('scale two placement',async()=>{sway('output HEADLESS-1 scale 2');await delay(2500);const pixels=capture('04-scale-two');save('scale-two-pixels.json',pixels);save('scale-two-outputs.json',JSON.parse(sway('-t','get_outputs')));assert(pixels.cyan>20000&&pixels.red+pixels.green>10000,JSON.stringify(pixels));return pixels;});
await check('detach tab',async()=>{sway('output HEADLESS-1 scale 1');await request('new_tab',{url:'about:blank'});await request('close_tab',{tab:tab.tab});await delay(1800);const pixels=capture('05-detached');save('detached-pixels.json',pixels);assert(pixels.cyan<1000,JSON.stringify(pixels));const log=readFileSync(join(out,'app.stderr.log'),'utf8');assert(/wl_subsurface[^\n]*\.destroy\(/.test(log),'missing subsurface destruction');return pixels;});
await check('normal sandbox',async()=>{const log=readFileSync(join(out,'app.stderr.log'),'utf8');assert(!/No usable sandbox|Running as root without --no-sandbox/.test(log));return {args:readFileSync(`/proc/${proc.pid}/cmdline`,'utf8').split('\0'),sandboxStatus:readFileSync(`/proc/${proc.pid}/status`,'utf8')};});
await check('clean quit',async()=>{assert.equal((await request('quit')).quitting,true);const end=Date.now()+15000;while(!exit&&Date.now()<end)await delay(100);assert.deepEqual(exit,{code:0,signal:null});return exit;});
}catch(e){rows.push({name:'harness',status:'FAIL',detail:e.stack});try{capture('failure');tree('failure-tree');}catch{};}
finally{clearInterval(mapTimer);report();socket?.destroy();if(proc&&!exit){try{process.kill(-proc.pid,'SIGTERM');}catch{}await delay(1000);try{process.kill(-proc.pid,'SIGKILL');}catch{}}if(compositor){try{sway('exit');}catch{compositor.kill('SIGTERM');}}server.closeAllConnections();await new Promise(r=>server.close(r));report();}
process.exitCode=rows.some(r=>r.status==='FAIL')?1:0;
