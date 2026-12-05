import argparse
import hashlib
import json
import os
from pathlib import Path
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
from urllib.parse import parse_qs,urlsplit
import ctypes
from ctypes import wintypes
from PIL import ImageGrab,Image
import queue
import shutil
import signal
import socket
import sqlite3
import subprocess
import threading
import time

p=argparse.ArgumentParser()
p.add_argument('--app',required=True)
p.add_argument('--phase',required=True)
p.add_argument('--out',required=True)
p.add_argument('--settings-only-shutdown',action='store_true')
p.add_argument('--visible-isolated',action='store_true')
p.add_argument('--focused-prompts',action='store_true')
p.add_argument('--source-label',default='portable-app-cc800aa82b724fd2e3ed7caf4fea25300c84faf1')
a=p.parse_args()
out=Path(a.out).resolve();out.mkdir(parents=True,exist_ok=True)
data=out/'data';data.mkdir()
root=Path(__file__).resolve().parents[2]
windows=os.name=='nt'
rows=[];calls=[];seq=0;connection=None;proc=None;quit_requested=False
class Blocked(Exception):pass

def save(name,value):
 (out/(name+'.json')).write_text(json.dumps(value,indent=2,default=str))
def report():
 save('results',{'platform':os.name,'source':a.source_label,'rows':rows,'calls':calls})
def case(name,fn):
 try: detail=fn();rows.append({'name':name,'status':'PASS','detail':detail})
 except Blocked as e:
  rows.append({'name':name,'status':'BLOCKED','detail':str(e)});shot('case-'+name+'-blocked')
 except Exception as e:
  rows.append({'name':name,'status':'FAIL','detail':repr(e)});shot('case-'+name+'-failed')
 report();print(json.dumps(rows[-1]),flush=True)
def until(fn,seconds=20):
 end=time.monotonic()+seconds
 while time.monotonic()<end:
  value=fn()
  if value:return value
  time.sleep(.2)
 raise Blocked('bounded condition did not complete')
def connect():
 if windows:
  slots=(data/'ardia.pipes').read_text().splitlines()
  names=[x for x in os.listdir('\\\\.\\pipe\\') if x.startswith('ardia-control-') and any(x.endswith('-'+s.strip()) for s in slots if len(s.strip())==32)]
  return open('\\\\.\\pipe\\'+names[0],'r+b',buffering=0)
 s=socket.socket(socket.AF_UNIX);s.settimeout(12);s.connect(str(data/'ArdiaControl.sock'));return s.makefile('rwb',buffering=0)
def rpc(method,params=None):
 global seq
 seq+=1;ident=seq
 connection.write((json.dumps({'id':ident,'method':method,'params':params or {}})+'\n').encode())
 result=queue.Queue()
 def read():
  try:
   while True:
    line=connection.readline()
    if not line:raise Blocked('control connection closed')
    value=json.loads(line)
    if value.get('id')==ident:result.put(value);return
  except Exception as e:result.put(e)
 threading.Thread(target=read,daemon=True).start()
 try:value=result.get(timeout=15)
 except queue.Empty:raise Blocked('control response timed out: '+method)
 if isinstance(value,Exception):raise value
 calls.append({'method':method,'params':params,'reply':value})
 if value.get('error'):raise Blocked(str(value['error']))
 return value.get('result')
def key(key,window=None):
 rpc('input',{'window':window or main,'actions':[{'type':'key','key':key}]});time.sleep(.4)
def ui(action='dump',node=None):
 if windows:
  command=['pwsh','-NoProfile','-File',str(root/'scripts/windows/parity-app-ui.ps1'),'-AppPid',str(proc.pid),'-Action',action]
  if node:command+=['-Node',node]
  r=subprocess.run(command,capture_output=True,text=True,encoding='utf-8-sig',timeout=12)
  if r.returncode:raise Blocked('Windows UIA unavailable: '+r.stderr[-500:])
  return json.loads(r.stdout or '[]')
 import pyatspi
 desktop=pyatspi.Registry.getDesktop(0);nodes=[];objects={};apps=[]
 def visit(e,path,parent,window,depth=0):
  if len(nodes)>1800 or depth>25:return
  try:
   ident='.'.join(map(str,path));name=e.name or '';role=e.getRoleName()
   if role in ['frame','dialog','window']:window=name
   bounds=None
   try:
    box=e.queryComponent().getExtents(pyatspi.DESKTOP_COORDS);bounds=[box.x,box.y,box.width,box.height]
   except Exception:pass
   nodes.append({'id':ident,'parent':parent,'name':name,'role':role,'window':window,'enabled':True,'checked':bool(e.getState().contains(pyatspi.STATE_CHECKED)),'focused':bool(e.getState().contains(pyatspi.STATE_FOCUSED)),'bounds':bounds});objects[ident]=e
   for i in range(e.childCount):visit(e[i],path+[i],ident,window,depth+1)
  except Exception:pass
 for i in range(desktop.childCount):
  try:
   app=desktop[i]
   pid=app.get_process_id();apps.append({'name':app.name,'pid':pid})
   if pid==proc.pid:visit(app,[i],'','')
  except Exception as e:apps.append({'error':repr(e)})
 save('accessibility-apps',apps)
 if action=='act':
  e=objects[node];act=e.queryAction()
  if not act.nActions:raise Blocked('UI node has no ordinary action')
  if not act.doAction(0):raise Blocked('UI action refused')
  return True
 return nodes

def shot(name):
 if not visible:raise Blocked('Screenshot needs verified isolated desktop')
 ImageGrab.grab(all_screens=True).save(out/(name+'.png'))
 return out/(name+'.png')

def pointer(window,x,y):
 if windows:
  r=subprocess.run(['pwsh','-NoProfile','-File',str(root/'scripts/windows/parity-app-ui.ps1'),'-AppPid',str(proc.pid),'-Action','click','-Node',window,'-X',str(x),'-Y',str(y)],capture_output=True,text=True,encoding='utf-8-sig',timeout=10)
  if r.returncode:raise Blocked(r.stderr[-500:])
 else:
  r=subprocess.run(['xdotool','search','--onlyvisible','--pid',str(proc.pid),'--name',window],capture_output=True,text=True,encoding='utf-8-sig',timeout=5)
  ids=r.stdout.split()
  if not ids:raise Blocked('ordinary native utility window unavailable: '+window)
  subprocess.run(['xdotool','mousemove','--window',ids[-1],str(x),str(y),'click','1'],check=True,timeout=5)
 time.sleep(.5)
def import_native(action):
 if windows:
  command=['pwsh','-NoProfile','-File',str(root/'scripts/windows/parity-app-ui.ps1'),'-AppPid',str(proc.pid),'-Action','close' if action=='close' else 'key','-Node','Import']
  if action!='close':command+=['-Key',action]
  r=subprocess.run(command,capture_output=True,text=True,encoding='utf-8-sig',timeout=10)
  if r.returncode:raise Blocked(r.stderr[-500:])
 else:
  r=subprocess.run(['xdotool','search','--onlyvisible','--pid',str(proc.pid),'--name','Import'],capture_output=True,text=True,encoding='utf-8-sig',timeout=5)
  ids=r.stdout.split()
  if not ids:raise Blocked('normal Import window unavailable for '+action)
  if action!='close':subprocess.run(['xdotool','key','--window',ids[-1],{'escape':'Escape','tab':'Tab','space':'space','enter':'Return'}[action]],check=True,timeout=5)
  else:
   import ctypes as c
   class Data(c.Union):_fields_=[('bytes',c.c_char*20),('shorts',c.c_short*10),('longs',c.c_long*5)]
   class Message(c.Structure):_fields_=[('type',c.c_int),('serial',c.c_ulong),('send_event',c.c_int),('display',c.c_void_p),('window',c.c_ulong),('message_type',c.c_ulong),('format',c.c_int),('data',Data)]
   class Event(c.Union):_fields_=[('message',Message),('padding',c.c_long*24)]
   x=c.CDLL('libX11.so.6');x.XOpenDisplay.argtypes=[c.c_char_p];x.XOpenDisplay.restype=c.c_void_p
   x.XInternAtom.argtypes=[c.c_void_p,c.c_char_p,c.c_int];x.XInternAtom.restype=c.c_ulong
   x.XSendEvent.argtypes=[c.c_void_p,c.c_ulong,c.c_int,c.c_long,c.POINTER(Event)]
   x.XFlush.argtypes=[c.c_void_p];x.XCloseDisplay.argtypes=[c.c_void_p]
   display=x.XOpenDisplay(None)
   if not display:raise Blocked('private X11 display unavailable for ordinary window close')
   try:
    event=Event();message=event.message
    message.type=33;message.send_event=1;message.display=display;message.window=int(ids[-1])
    message.message_type=x.XInternAtom(display,b'WM_PROTOCOLS',0);message.format=32
    message.data.longs[0]=x.XInternAtom(display,b'WM_DELETE_WINDOW',0)
    if not x.XSendEvent(display,message.window,0,0,c.byref(event)):raise Blocked('ordinary WM_DELETE_WINDOW was refused')
    x.XFlush(display)
   finally:x.XCloseDisplay(display)
 time.sleep(.5)
def clear_import():
 try:import_native('close')
 except Blocked:pass
def find(name,window=None):
 nodes=ui();matches=[n for n in nodes if n['name'].casefold()==name.casefold() and (not window or window.casefold() in n['window'].casefold())]
 if not matches:raise Blocked('ordinary accessibility node unavailable: '+name)
 return matches[0]
def act(name,window=None):
 n=find(name,window);ui('act',n['id']);time.sleep(.5)

submissions=[];events=[];geometry=[];continuation_gate=threading.Event()
class Fixture(BaseHTTPRequestHandler):
 def log_message(self,*args):pass
 def do_GET(self):
  path=urlsplit(self.path).path
  if path=='/continuation-gate':
   allowed=continuation_gate.wait(40);self.send_response(200 if allowed else 408);self.end_headers();return
  if path=='/geometry':
   geometry.append({'at':time.time(),**json.loads(parse_qs(urlsplit(self.path).query)['data'][0])});save('fixture-geometry',geometry)
   self.send_response(204);self.end_headers();return
  if path=='/event':
   events.append({'at':time.time(),**{k:v[0] for k,v in parse_qs(urlsplit(self.path).query).items()}});save('page-events',events)
   self.send_response(204);self.end_headers();return
  if path=='/favicon.ico':self.send_response(204);self.end_headers();return
  body='''<!doctype html><html><head><title>Windows ordinary form fixture</title><style>body{margin:20px;background:#e0f0ff;color:#102238;font:20px sans-serif;border:8px solid #369;padding:16px}h1{font-size:24px;margin:0 0 12px}input,button{display:block;margin:8px 0;padding:8px;font:20px sans-serif}input{width:350px}button{min-width:180px}#restored{background:#e2ffe2}</style></head><body><h1>Windows 5077 synthetic fixture</h1>'''
  if path=='/forms':body+='''<form method="post" action="/submit"><input name="username" autocomplete="username" placeholder="Synthetic user"><input name="password" type="password" autocomplete="current-password" placeholder="Synthetic password"><button>Sign in</button></form>'''
  elif path in ['/address','/address-xhr']:
   body+='''<form method="post" action="/submit"><input name="name" autocomplete="name" placeholder="Name"><input name="street" autocomplete="street-address" placeholder="Street"><input name="city" autocomplete="address-level2" placeholder="City"><input name="state" autocomplete="address-level1" placeholder="State"><input name="zip" autocomplete="postal-code" placeholder="Postal"><input name="country" autocomplete="country-name" placeholder="Country"><button>Save address</button></form>'''
   if a.phase=='address-xhr-subsequent':body+='''<form id="distinct" method="post" action="/subsequent"><input type="hidden" name="receipt" value="synthetic-5077-distinct"><button>Continue order</button></form>'''
   if path=='/address-xhr':body+='''<script>document.querySelector('form').addEventListener('submit',async event=>{event.preventDefault();const form=event.target;fetch('/event?kind=submit&trusted='+event.isTrusted);const response=await fetch('/submit?xhr=1',{method:'POST',body:new URLSearchParams(new FormData(form))});if(response.ok){form.remove();const confirmation=document.createElement('h2');confirmation.textContent='Order placed: thank you';document.body.prepend(confirmation);reportGeometry();fetch('/event?kind=confirmed');if(document.querySelector('#distinct')){const gate=await fetch('/continuation-gate');if(gate.ok)document.querySelector('#distinct').requestSubmit();}}});</script>'''
  else:body+='<h2>Order placed: thank you</h2>'
  body+='''<button id="restored" onclick="this.textContent='Page restored';fetch('/event?kind=restored&trusted='+event.isTrusted)">Restored page</button><script>for(const type of ['click','input','submit'])addEventListener(type,event=>{fetch('/event?kind='+type+'&trusted='+event.isTrusted+'&target='+encodeURIComponent(event.target.name||event.target.textContent.slice(0,40)));});function reportGeometry(){fetch('/geometry?data='+encodeURIComponent(JSON.stringify({path:location.pathname,viewport:{width:innerWidth,height:innerHeight},refs:[...document.querySelectorAll('input,button,h2')].map((element,index)=>{const rect=element.getBoundingClientRect();return {ref:'f'+index,name:element.placeholder||element.textContent,role:element.tagName==='INPUT'?'textbox':element.tagName==='BUTTON'?'button':'heading',box:[rect.x,rect.y,rect.width,rect.height]};})})));}addEventListener('load',reportGeometry);addEventListener('resize',reportGeometry);addEventListener('focusin',event=>fetch('/event?kind=focus&target='+encodeURIComponent(event.target.placeholder||event.target.textContent)));</script></body></html>'''
  self.send_response(200);self.send_header('Content-Type','text/html');self.end_headers();self.wfile.write(body.encode())
 def do_POST(self):
  fields={k:v[0] for k,v in parse_qs(self.rfile.read(int(self.headers.get('Content-Length',0))).decode(),keep_blank_values=True).items()}
  if 'password' in fields:fields['passwordLength']=len(fields.pop('password'))
  submissions.append({'at':time.time(),'fields':fields});save('form-submissions',submissions)
  if 'xhr=1' in self.path:self.send_response(200);self.send_header('Content-Type','application/json');self.end_headers();self.wfile.write(b'{"ok":true}')
  else:self.send_response(303);self.send_header('Location','/saved-subsequent' if urlsplit(self.path).path=='/subsequent' else '/saved');self.end_headers()
server=ThreadingHTTPServer(('127.0.0.1',0),Fixture)
threading.Thread(target=server.serve_forever,daemon=True).start()
origin='http://localhost:'+str(server.server_port)
native_ui=ctypes.WinDLL('user32',use_last_error=True);native_kernel=ctypes.WinDLL('kernel32',use_last_error=True)
callback=ctypes.WINFUNCTYPE(wintypes.BOOL,wintypes.HWND,wintypes.LPARAM)
for fn,args,ret in [('GetWindowThreadProcessId',[wintypes.HWND,ctypes.POINTER(wintypes.DWORD)],wintypes.DWORD),('IsWindowVisible',[wintypes.HWND],wintypes.BOOL),('GetClassNameW',[wintypes.HWND,wintypes.LPWSTR,ctypes.c_int],ctypes.c_int),('GetClientRect',[wintypes.HWND,ctypes.POINTER(wintypes.RECT)],wintypes.BOOL),('ClientToScreen',[wintypes.HWND,ctypes.POINTER(wintypes.POINT)],wintypes.BOOL),('GetWindowRect',[wintypes.HWND,ctypes.POINTER(wintypes.RECT)],wintypes.BOOL),('SetForegroundWindow',[wintypes.HWND],wintypes.BOOL),('GetThreadDesktop',[wintypes.DWORD],wintypes.HANDLE)]:
 f=getattr(native_ui,fn);f.argtypes=args;f.restype=ret
native_ui.EnumWindows.argtypes=[callback,wintypes.LPARAM];native_ui.EnumChildWindows.argtypes=[wintypes.HWND,callback,wintypes.LPARAM]
native_ui.GetUserObjectInformationW.argtypes=[wintypes.HANDLE,ctypes.c_int,ctypes.c_void_p,wintypes.DWORD,ctypes.POINTER(wintypes.DWORD)]
native_ui.SetCursorPos.argtypes=[ctypes.c_int,ctypes.c_int];native_ui.SetCursorPos.restype=wintypes.BOOL
native_ui.mouse_event.argtypes=[wintypes.DWORD,wintypes.DWORD,wintypes.DWORD,wintypes.DWORD,ctypes.c_size_t]
class MouseInput(ctypes.Structure):_fields_=[('dx',wintypes.LONG),('dy',wintypes.LONG),('mouseData',wintypes.DWORD),('flags',wintypes.DWORD),('time',wintypes.DWORD),('extra',ctypes.c_size_t)]
class KeyboardInput(ctypes.Structure):_fields_=[('vk',wintypes.WORD),('scan',wintypes.WORD),('flags',wintypes.DWORD),('time',wintypes.DWORD),('extra',ctypes.c_size_t)]
class InputValue(ctypes.Union):_fields_=[('mi',MouseInput),('ki',KeyboardInput)]
class NativeInput(ctypes.Structure):_fields_=[('type',wintypes.DWORD),('value',InputValue)]
native_ui.SendInput.argtypes=[wintypes.UINT,ctypes.POINTER(NativeInput),ctypes.c_int];native_ui.SendInput.restype=wintypes.UINT
try:native_ui.SetProcessDpiAwarenessContext(ctypes.c_void_p(-4))
except Exception:pass

def native_windows():
 result=[]
 def add(hwnd,state):
  pid=wintypes.DWORD();native_ui.GetWindowThreadProcessId(hwnd,ctypes.byref(pid))
  if pid.value!=proc.pid:return True
  kind=ctypes.create_unicode_buffer(256);native_ui.GetClassNameW(hwnd,kind,256)
  rect=wintypes.RECT();native_ui.GetWindowRect(hwnd,ctypes.byref(rect));point=wintypes.POINT();native_ui.ClientToScreen(hwnd,ctypes.byref(point));client=wintypes.RECT();native_ui.GetClientRect(hwnd,ctypes.byref(client))
  result.append({'handle':int(hwnd),'kind':kind.value,'visible':bool(native_ui.IsWindowVisible(hwnd)),'rect':[rect.left,rect.top,rect.right-rect.left,rect.bottom-rect.top],'client':[point.x,point.y,client.right,client.bottom]})
  return True
 cb=callback(add)
 tops=[]
 def top(hwnd,state):
  pid=wintypes.DWORD();native_ui.GetWindowThreadProcessId(hwnd,ctypes.byref(pid))
  if pid.value==proc.pid:tops.append(hwnd);add(hwnd,state)
  return True
 native_ui.EnumWindows(callback(top),0)
 for hwnd in tops:native_ui.EnumChildWindows(hwnd,cb,0)
 return result

def physical_click(x,y):
 assert visible
 assert native_ui.SetCursorPos(round(x),round(y))
 native_ui.mouse_event(2,0,0,0,0);native_ui.mouse_event(4,0,0,0,0);time.sleep(.18)

def type_synthetic(text):
 for char in text:
  inputs=(NativeInput*2)()
  for index,flags in enumerate([4,6]):inputs[index].type=1;inputs[index].value.ki=KeyboardInput(0,ord(char),flags,0,0)
  assert native_ui.SendInput(2,inputs,ctypes.sizeof(NativeInput))==2
  time.sleep(.006)
 time.sleep(.12)

def page_snapshot():return geometry[-1] if geometry else {'refs':[]}
def click_fixture(name):
 snapshot=page_snapshot();ref=next((item for item in snapshot['refs'] if item.get('name')==name and item.get('box')),None)
 assert ref,'Missing visible fixture '+name
 windows=native_windows();save('native-windows',windows)
 matches=[w for w in windows if w['kind']=='Chrome_RenderWidgetHostHWND' and w['visible'] and w['client'][2]>200]
 assert len(matches)==1,'Expected one visible native page'
 host=matches[0];x,y,w,h=ref['box'];cx,cy,cw,ch=host['client'];viewport=snapshot['viewport'];sx=cw/viewport['width'];sy=ch/viewport['height']
 assert .8<sx<2 and .8<sy<2
 physical_click(cx+(x+w/2)*sx,cy+(y+h/2)*sy)
 save('last-fixture-click',{'name':name,'ref':ref,'native':host})
 if ref.get('role')=='textbox':until(lambda:next((event.get('target')==name for event in reversed(events) if event.get('kind')=='focus'),False),4)

def observe_popup(label):
 def target():
  nodes=ui();save('offer-ui',nodes)
  return next((n for n in nodes if n.get('name','').casefold()==label.casefold() and n.get('enabled') and n.get('role')=='ControlType.Button' and n.get('bounds',[0,0,0,0])[2]>0),None)
 button=until(target,12);shot('offer-visible');save('offer-target',{'label':label,'button':button,'prompts':rpc(prompt_method)})
 return button

def popup_click(label):
 button=observe_popup(label);x,y,w,h=button['bounds'];physical_click(x+w/2,y+h/2);save('choice',{'label':label,'button':button,'nativeClick':True});shot('choice-after')

def form_case():
 global tab
 address=a.phase.startswith('address-');accept=a.phase.endswith('save');xhr='xhr' in a.phase
 path='/address-xhr' if xhr else '/address' if address else '/forms'
 save('initial-store',rpc(store_method))
 page=rpc('new_tab',{'window':main,'url':origin+path});tab=page['tab'];rpc('activate_tab',{'tab':tab})
 until(lambda:any(t['id']==tab and t['url']==origin+path and not t['loading'] for t in rpc('list_tabs')),30)
 until(lambda:len(page_snapshot().get('refs',[]))>2,20)
 root_window=next(w for w in native_windows() if w['kind']=='Zed::Window' and w['visible']);native_ui.SetForegroundWindow(root_window['handle']);time.sleep(.3)
 fields=[('Name','Synthetic Person'),('Street','123 Test Street'),('City','San Francisco'),('State','CA'),('Postal','94105'),('Country','United States')] if address else [('Synthetic user',username),('Synthetic password','SyntheticParity5077')]
 for name,value in fields:click_fixture(name);type_synthetic(value)
 save('filled-page',page_snapshot());shot('filled-form');click_fixture('Save address' if address else 'Sign in')
 until(lambda:bool(submissions),15)
 expected={'name':'Synthetic Person','street':'123 Test Street','city':'San Francisco','state':'CA','zip':'94105','country':'United States'} if address else {'username':username,'passwordLength':19}
 save('expected-submission',expected);assert submissions[-1]['fields']==expected,submissions
 if xhr:until(lambda:any(e.get('kind')=='confirmed' for e in events),10)
 else:until(lambda:any(t['id']==tab and t['url']==origin+'/saved' and not t['loading'] for t in rpc('list_tabs')),20)
 timeline=[];end=time.monotonic()+10;prompts=[]
 while time.monotonic()<end:
  prompts=rpc(prompt_method);timeline.append({'at':time.time(),'prompts':prompts})
  if prompts:break
  time.sleep(.1)
 save('offer-timeline',timeline);save('offers',prompts);shot('submitted-page')
 if not prompts:save('unoffered-store',rpc(store_method));raise Blocked('No ordinary prompt after validated synthetic submission')
 assert any(p.get('tab')==tab for p in prompts)
 if a.phase=='address-xhr-subsequent':return subsequent_case(prompts)
 popup_click('Save' if accept else 'No thanks' if address else 'Not Now')
 until(lambda:not rpc(prompt_method),10);save('dismissed-offers',rpc(prompt_method))
 def observed_store():
  store=rpc(store_method)
  found='123 Test Street' in json.dumps(store.get('addresses',[])) if address else any(p.get('username')==username for p in store)
  return {'value':store} if found==accept else None
 store=until(observed_store,15)['value'];save('final-store',store)
 until(lambda:geometry and geometry[-1]['path']==(path if xhr else '/saved'),5);time.sleep(.6);snapshot=page_snapshot();save('restored-page',snapshot);file=shot('restored-page');image=Image.open(file).convert('RGB');counts=image.getcolors(image.width*image.height) or [];pixels=sum(n for n,color in counts if color in [(51,102,153),(226,255,226)])
 save('restored-pixels',{'fixturePixels':pixels,'width':image.width,'height':image.height});assert pixels>100
 click_fixture('Restored page');until(lambda:any(e.get('kind')=='restored' and e.get('trusted')=='true' for e in events),5);shot('restored-input-confirmed')
 return {'choice':'Save' if accept else 'No thanks' if address else 'Not Now','nativeInput':True,'validatedSubmission':True,'storeMatched':True,'pageRestored':True,'fixturePixels':pixels}

def subsequent_case(prompts):
 original=next(p for p in prompts if p.get('tab')==tab);button=observe_popup('Save');save('original-xhr-offer',{'offer':original,'visibleSave':button,'submissions':submissions.copy()});shot('xhr-before-distinct-submission')
 continuation_gate.set()
 until(lambda:len(submissions)==2,15);assert submissions[1]['fields']=={'receipt':'synthetic-5077-distinct'},submissions
 until(lambda:any(t['id']==tab and t['url']==origin+'/saved-subsequent' and not t['loading'] for t in rpc('list_tabs')),20)
 until(lambda:not rpc(prompt_method),10);after=rpc(prompt_method);save('subsequent-offers',after);assert not after
 store=rpc(store_method);save('subsequent-store',store);assert store['addresses']==[] and store['cards']==[],store
 until(lambda:geometry and geometry[-1]['path']=='/saved-subsequent',5);time.sleep(.6);save('restored-page',page_snapshot());file=shot('restored-page');image=Image.open(file).convert('RGB');counts=image.getcolors(image.width*image.height) or [];pixels=sum(n for n,color in counts if color in [(51,102,153),(226,255,226)]);save('restored-pixels',{'fixturePixels':pixels});assert pixels>100
 click_fixture('Restored page');until(lambda:any(e.get('kind')=='restored' and e.get('trusted')=='true' for e in events),5);shot('restored-input-confirmed')
 return {'originalOffer':original,'distinctSubmission':submissions[1],'oldOfferClosed':True,'savedAddresses':0,'pageRestored':True,'fixturePixels':pixels}

env=os.environ.copy()
seed={'version':2,'profiles':{'default':{'id':'default','name':'Personal','color':'#007AFF','createdAt':1}},'profileOrder':['default'],'windows':[{'id':'forms-w1','profileId':'default','incognito':False,'sidebarOpen':True,'frame':[30,30,1080,850],'createdAt':1,'tabIds':[],'activeTabIds':{}}],'windowOrder':['forms-w1'],'focusedWindowId':'forms-w1','tabs':[],'groups':[],'splits':[],'closedTabs':[],'closedWindows':[],'closedGroups':[],'cleanedTabs':[],'settings':{'defaultProfileId':'default','onboardingCompleted':True,'cliControl':True,'restoreSession':True,'warnBeforeQuitting':False,'warnBeforeClosingWindow':False,'warnBeforeClosingLastTab':False}}
(data/'session.json').write_text(json.dumps(seed))
name=ctypes.create_unicode_buffer(256);needed=wintypes.DWORD();desktop=native_ui.GetThreadDesktop(native_kernel.GetCurrentThreadId())
assert native_ui.GetUserObjectInformationW(desktop,2,ctypes.byref(name),ctypes.sizeof(name),ctypes.byref(needed))
visible=a.visible_isolated and name.value==env.get('ARDIA_FEATURE_PRIVATE_DESKTOP')
save('ui-isolation',{'visible':visible,'desktop':name.value});assert visible,'Private desktop required'
env.update(ARDIA_BACKGROUND='0',ARDIA_DATA_DIR=str(data),ARDIA_TEST_INPUT='1',ARDIA_LOG='info,ardia_app=debug',RUST_BACKTRACE='1')
exe=Path(a.app)/'Ardia.exe';stdout=open(out/'stdout.log','w');stderr=open(out/'stderr.log','w')
username=('save' if a.phase.endswith('save') else 'decline')+'-win@example.test'
prompt_method='autofill.prompts' if a.phase.startswith('address-') else 'passwords.prompts';store_method='autofill.list' if a.phase.startswith('address-') else 'passwords.list'
try:
 proc=subprocess.Popen([str(exe),'--no-onboarding'],cwd=str(exe.parent),env=env,stdout=stdout,stderr=stderr)
 def ready():
  global connection
  try:connection=connect();return True
  except Exception:return False
 until(ready,100);until(lambda:rpc('hello',{'protocol':4}),40);status=rpc('status');save('startup-status',status);main=status.get('focusedWindow');assert main
 case(a.phase,form_case)
except Exception as error:rows.append({'name':a.phase,'status':'BLOCKED','detail':repr(error)});shot('startup-blocker')
finally:
 if connection:
  try:rpc('quit');quit_requested=True
  except Exception as error:save('quit-error',repr(error))
  try:connection.close()
  except Exception:pass
 if proc:
  try:proc.wait(timeout=20)
  except subprocess.TimeoutExpired:subprocess.run(['taskkill','/PID',str(proc.pid),'/T','/F'],capture_output=True)
 stdout.close();stderr.close();server.shutdown()
 panic='panicked at' in (out/'stderr.log').read_text(errors='replace')
 rows.append({'name':'normal-quit','status':'PASS' if proc and proc.returncode==0 and quit_requested and not panic else 'FAIL','detail':{'exitCode':proc.returncode if proc else None,'quitReply':quit_requested,'panic':panic}})
 report()
raise SystemExit(1 if any(r['status']!='PASS' for r in rows) else 0)
