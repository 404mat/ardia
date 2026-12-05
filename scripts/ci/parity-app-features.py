import argparse
import hashlib
import json
import os
from pathlib import Path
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
 try:value=result.get(timeout=50 if method=="profiles.delete" else 15)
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
 try:
  if windows and not visible:raise Blocked('desktop screenshots require verified private Windows isolation')
  if windows:subprocess.run(['pwsh','-NoProfile','-File',str(root/'scripts/windows/parity-app-ui.ps1'),'-AppPid',str(proc.pid),'-Action','shot','-Out',str(out/(name+'.png'))],check=True,timeout=12,capture_output=True)
  else:subprocess.run(['import','-window','root',str(out/(name+'.png'))],check=True,timeout=12,capture_output=True)
 except Exception as e:save(name+'-capture-error',str(e))
 try:save(name+'-ui',ui())
 except Exception as e:save(name+'-ui-error',str(e))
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

def shortcuts():
 rpc('settings.set',{'values':{'shortcuts':{'openSettings':'f6','importBrowserData':'f8','closeTab':'f10'}}});key('f6');time.sleep(.7);shot('00-settings-general')
 rpc('input',{'window':'settings','actions':[{'type':'click','x':80,'y':308}]});time.sleep(.5)
 shot('01-settings-shortcuts')
 nodes=ui();names=[n['name'] for n in nodes]
 matches=[n for n in nodes if n['name'].replace(' ','').lower() in ['shortcutctrl+t','shortcutcontrol+t']]
 if not matches:raise Blocked('shortcut list screenshot captured; New Tab keycap absent from ordinary accessibility tree')
 ui('act',matches[0]['id']);key('f7','settings');shot('02-rebound-shortcut')
 s=rpc('settings.get',{'keys':['shortcuts']});save('shortcuts-readback',s)
 assert 'newTab' in json.dumps(s) and ('f7' in json.dumps(s).lower() or '\uf70a' in json.dumps(s,ensure_ascii=False)),'ordinary shortcut editor did not persist F7'
 before=rpc('list_tabs');key('escape','settings');key('f7');after=rpc('list_tabs')
 assert len(after)>len(before),'rebound New Tab shortcut did not create a tab'
 return {'list':names,'persisted':s,'tabsBefore':len(before),'tabsAfter':len(after)}
def close_dismissal():
 clear_import()
 rpc('settings.set',{'values':{'warnBeforeClosingWindow':True}})
 target=rpc('windows.create',{'url':'ardia://history'})['id']
 rpc('new_tab',{'window':target,'url':'ardia://bookmarks'})
 time.sleep(.5);before=rpc('windows');key('ctrl-shift-w',target)
 def browser_cancel():return next((n for n in ui() if n['name']=='Cancel' and 'Import' not in n['window'] and 'Settings' not in n['window']),None)
 cancel=until(browser_cancel,10);shot('03-close-warning')
 ui('act',cancel['id']);until(lambda:not browser_cancel(),10);after_cancel=rpc('windows')
 assert target in json.dumps(after_cancel),'Cancel removed the browser window'
 key('ctrl-shift-w',target);until(browser_cancel,10)
 key('escape',target);until(lambda:not browser_cancel(),10);after=rpc('windows');shot('04-close-dismissed')
 assert target in json.dumps(after),'Escape removed the browser window'
 return {'before':before,'afterCancel':after_cancel,'afterEscape':after,'target':target}
def select_profiles(browser):
 nodes=ui();checkboxes=[n for n in nodes if 'Import' in n.get('window','') and 'check' in n.get('role','').lower()]
 if browser=='firefox' and not checkboxes:
  pointer('Import',54,256)
 for node in checkboxes:
  if 'Import' in node.get('window','') and 'check' in node.get('role','').lower() and node.get('checked') is False:
   ui('act',node['id']);time.sleep(.2)
def settings_only_shutdown():
 global quit_requested
 rpc('settings.set',{'values':{'shortcuts':{'openSettings':'f6'}}});key('f6');time.sleep(.5);shot('settings-before-browser-close')
 def settings_visible():
  if windows:return any('Settings' in n.get('window','') for n in ui())
  r=subprocess.run(['xdotool','search','--onlyvisible','--pid',str(proc.pid),'--name','^Settings$'],capture_output=True,text=True,encoding='utf-8-sig',timeout=5)
  return r.returncode==0 and bool(r.stdout.strip())
 until(settings_visible,10)
 rpc('windows.close',{'window':main});shot('settings-only-after-browser-close')
 def browser_windows_closed():
  remaining=rpc('windows')
  return {'windows':remaining} if not remaining else False
 remaining=until(browser_windows_closed,10)
 assert settings_visible(),'Settings disappeared before normal quit'
 save('settings-only-windows',remaining)
 rpc('quit');quit_requested=True
 proc.wait(timeout=15)
 text=(out/'stderr.log').read_text(errors='replace')
 assert proc.returncode==0,'Settings-only shutdown returned '+str(proc.returncode)
 assert 'panicked at' not in text,'Settings-only shutdown logged a Rust panic'
 return {'exitCode':proc.returncode,'remainingWindowsBeforeQuit':remaining,'settingsVisible':True}
def import_browser(browser):
 clear_import()
 key('f8');time.sleep(1);shot('05-'+browser+'-import-choose')
 try:act('Firefox' if browser=='firefox' else 'Zen')
 except Blocked:pointer('Import',200,170 if browser=='firefox' else 230)
 for label in ['History','Bookmarks','Favorites','Pinned Tabs']:
  try:
   n=find(label);role=n['role'].lower()
   if 'check' in role:
    save(browser+'-'+label+'-checkbox',n)
    if n.get('checked') is False:ui('act',n['id'])
  except Blocked:pass
 act('Continue')
 picked=False
 for i in range(4):
  time.sleep(.8);shot('06-'+browser+'-stage-'+str(i));nodes=ui();names=[n['name'] for n in nodes]
  if any(x in names for x in ['Done','Import Complete','Import complete','Finish importing']):break
  if 'Continue' in names:
   if not picked:select_profiles(browser);picked=True
   act('Continue');continue
  if 'Import' in names:act('Import');continue
  if 'Replace this profile' in names:
   import_native('escape');continue
  break
 time.sleep(1);save(browser+'-profiles',rpc('profiles.list'));save(browser+'-history',rpc('history.search',{'query':'example','limit':100}))
 if not any(n['name'] in ['Done','Import Complete','Import complete','Finish importing'] for n in ui()):raise Blocked('import entered through ordinary UI but completion not observed')
 history=rpc('history.search',{'query':'example','limit':100})
 expected={'https://in-wal.example/','https://developer.mozilla.example/docs','https://www.mozilla.example/','https://tagged.example/'}
 assert expected<={r['url'] for r in history.get('items',[])},'import finished without all four synthetic history URLs'
 act('Finish importing' if any(n['name']=='Finish importing' for n in ui()) else 'Done')
 return {'history':history,'completion':'ordinary import Done observed','favicons':'checked independently after quit'}
def prompt_state():
 nodes=ui();safe='Import as new profile';replace='Replace this profile'
 choices=[n for n in nodes if n['name'] in [safe,replace] and 'button' in n['role'].lower()]
 if len(choices)!=2:raise Blocked('actual prompt choices are not both exposed')
 cards=[n for n in nodes if n['name']=='Import as new profile?' and ('dialog' in n['role'].lower() or 'window' in n['role'].lower())]
 owners=[n for n in nodes if n['name']=='Import from Another Browser' and any(k in n['role'].lower() for k in ['frame','window'])]
 message='Import this data as a new profile to avoid data loss. If you replace a profile, your passwords, cookies, and payment info will be replaced, while your bookmarks and history will be combined.'
 details=[n for n in nodes if n['name']==message]
 if not cards or not owners or not details:raise Blocked('actual prompt dialog, owner or complete warning is absent from accessibility')
 def inside(outer,inner):
  if outer is None or inner is None:raise Blocked('ordinary accessibility bounds unavailable')
  x,y,w,h=outer;a,b,c,d=inner
  return w>0 and h>0 and c>0 and d>0 and x-1<=a and y-1<=b and a+c<=x+w+1 and b+d<=y+h+1
 card=cards[0];owner=owners[0];detail=details[0]
 assert inside(owner['bounds'],card['bounds']),'popup card is outside its Import window'
 assert inside(card['bounds'],detail['bounds']),'warning text is outside the popup card'
 assert detail['bounds'][3]>20,'replacement warning did not wrap into readable lines'
 assert all(inside(card['bounds'],n['bounds']) for n in choices),'a prompt button is clipped'
 focused=[n['name'] for n in nodes if n.get('focused') and 'Import' in n.get('window','')]
 assert len(focused)==1 and focused[0] in [safe,replace],'focus escaped the active prompt: '+repr(focused)
 return {'card':card,'owner':owner,'detail':detail,'choices':choices,'focused':focused[0]}
def clash(choice):
 clear_import()
 before=rpc('profiles.list');tabs_before=rpc('list_tabs')
 if len(before)<2:raise Blocked('no secondary imported profile exists for an actual name clash')
 key('f8');time.sleep(.7)
 try:act('Firefox')
 except Blocked:pointer('Import',200,170)
 act('Continue');time.sleep(.8);picked=False
 for attempt in range(4):
  names=[n['name'] for n in ui()]
  if 'Replace this profile' in names:break
  if 'Continue' in names:
   if not picked:select_profiles('firefox');picked=True
   act('Continue');time.sleep(.6)
  else:break
 try:until(lambda:any(n['name']=='Replace this profile' for n in ui()),10)
 except Blocked:raise Blocked('fixture import did not produce an ordinary clash prompt; safe dismissal remains unverified')
 shot('07-import-clash-'+choice)
 state=prompt_state();save('prompt-'+choice,state)
 assert state['focused']=='Import as new profile','initial focus selected the destructive replacement'
 if choice=='escape':
  focus=[]
  for expected in ['Replace this profile','Import as new profile','Replace this profile']:
   import_native('tab');current=prompt_state();focus.append(current['focused'])
   assert current['focused']==expected,'Tab did not stay inside the prompt choices'
  owner=state['owner']['bounds'];pointer('Import',int(owner[2]-50),int(owner[3]-28))
  current=prompt_state();assert current['focused']=='Replace this profile','backdrop click moved keyboard focus out of the active choice'
  assert {x['id'] for x in rpc('profiles.list')}=={x['id'] for x in before},'backdrop click applied an import'
  save('prompt-focus-and-backdrop',{'focusAfterTabs':focus,'afterBackdrop':current,'profilesUnchanged':True});shot('07-import-focus-contained')
 if choice=='close':
  import_native('close');time.sleep(1)
  until(lambda:not any(n['name']=='Import from Another Browser' and any(k in n['role'].lower() for k in ['frame','window']) for n in ui()),10)
  after=rpc('profiles.list');tabs_after=rpc('list_tabs');shot('08-import-clash-closed')
  assert {x['id'] for x in before}=={x['id'] for x in after},'closing Import applied a cancelled profile import'
  assert {x['id'] for x in tabs_before}=={x['id'] for x in tabs_after},'closing Import applied cancelled tabs'
  key('f8');until(lambda:any(n['name']=='Continue' and 'Import' in n['window'] for n in ui()),10)
  shot('08-import-owner-reopened');clear_import()
  return {'before':before,'after':after,'tabsUnchanged':True,'freshOwnerOpened':True}
 if choice=='replace':
  button=next(n for n in state['choices'] if n['name']=='Replace this profile')['bounds'];owner=state['owner']['bounds']
  pointer('Import',int(button[0]+button[2]/2-owner[0]),int(button[1]+button[3]/2-owner[1]))
 elif choice in ['tab-space','tab-enter']:
  import_native('tab');assert prompt_state()['focused']=='Replace this profile','Tab did not focus Replace'
  import_native('space' if choice=='tab-space' else 'enter')
 else:import_native(choice)
 until(lambda:any(n['name']=='Finish importing' for n in ui()),20)
 act('Finish importing');after=rpc('profiles.list');shot('08-import-clash-'+choice)
 before_ids={x['id'] for x in before};after_ids={x['id'] for x in after}
 if choice in ['replace','tab-space','tab-enter']:assert before_ids==after_ids,'explicit Replace created or removed a logical profile'
 else:assert before_ids<after_ids,'Escape did not retain every profile and import the clash as a new profile'
 return {'before':before,'after':after,'input':choice,'prompt':state}

def profile_decisions():
 import ctypes as ct
 from ctypes import wintypes as wt
 from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
 from urllib.parse import urlsplit
 from html import escape
 hits=[]
 class Form(BaseHTTPRequestHandler):
  def do_GET(self):
   path=urlsplit(self.path).path
   hits.append(path)
   if path.startswith('/report/'):
    self.send_response(204);self.end_headers();return
   content=f"""<!doctype html><title>Unsaved {escape(path)}</title><body style="margin:0;background:#ded"><button id="edit" style="width:100vw;height:100vh;font-size:32px">Edit synthetic {escape(path)}</button><script>
edit.onclick=async e=>{{if(!e.isTrusted || !navigator.userActivation.hasBeenActive)return;addEventListener('beforeunload',e=>{{navigator.sendBeacon('/report/leave'+location.pathname);e.preventDefault();e.returnValue='';}});await fetch('/report/edited'+location.pathname);}};
</script></body>""".encode()
   self.send_response(200); self.send_header('content-type','text/html');self.end_headers();self.wfile.write(content)
  def do_POST(self):hits.append(urlsplit(self.path).path);self.send_response(204);self.end_headers()
 server=ThreadingHTTPServer(('127.0.0.1',0),Form)
 threading.Thread(target=server.serve_forever,daemon=True).start()
 profile=rpc('profiles.create',{'name':'Disposable edits 5077','color':'blue'})['id']
 rpc('windows.switchProfile',{'window':main,'profile':profile})
 user32=ct.windll.user32
 user32.GetForegroundWindow.restype=wt.HWND
 user32.WindowFromPoint.argtypes=[wt.POINT];user32.WindowFromPoint.restype=wt.HWND
 user32.GetAncestor.argtypes=[wt.HWND,wt.UINT];user32.GetAncestor.restype=wt.HWND
 user32.GetWindowThreadProcessId.argtypes=[wt.HWND,ct.POINTER(wt.DWORD)]
 user32.GetWindowRect.argtypes=[wt.HWND,ct.POINTER(wt.RECT)]
 user32.GetWindowTextW.argtypes=[wt.HWND,wt.LPWSTR,ct.c_int]
 user32.keybd_event.argtypes=[wt.BYTE,wt.BYTE,wt.DWORD,ct.c_size_t]
 def normal_page_click():
  hwnd=user32.GetForegroundWindow();pid=wt.DWORD();rect=wt.RECT()
  user32.GetWindowThreadProcessId(hwnd,ct.byref(pid))
  if pid.value!=proc.pid or not user32.GetWindowRect(hwnd,ct.byref(rect)):raise Blocked('Ardia browser must own the foreground')
  point=wt.POINT(rect.left+3*(rect.right-rect.left)//4,rect.top+(rect.bottom-rect.top)//2)
  hit=user32.WindowFromPoint(point)
  if not hit or hit==hwnd or user32.GetAncestor(hit,2)!=hwnd:raise Blocked('the page child must own the fixture point')
  user32.SetCursorPos(point.x,point.y)
  user32.mouse_event(2,0,0,0,0);user32.mouse_event(4,0,0,0,0)
 tab_ids=[]
 for doc in ('first','second'):
  url=f'http://127.0.0.1:{server.server_port}/{doc}'
  tab_ids.append(rpc('new_tab',{'window':main,'url':url})['tab'])
  until(lambda:'/'+doc in hits);time.sleep(1)
  normal_page_click();until(lambda:'/report/edited/'+doc in hits)
 save('edited',{'profile':profile,'tabs':tab_ids,'reports':hits})
 save('before-deletion-state',{'status':rpc('status'),'windows':rpc('windows'),'tabs':rpc('list_tabs'),'profiles':rpc('profiles.list')})
 result=queue.Queue()
 def request():
  try:
   reply=rpc('profiles.delete',{'profile':profile});save('profile-delete-reply',reply);result.put(reply)
  except Exception as e:save('profile-delete-reply',repr(e));result.put(e)
 threading.Thread(target=request,daemon=True).start()
 def choose(name,stage):
  def button():
   nodes=ui();save(stage+'-nodes',nodes)
   matches=[n for n in nodes if n['role'].endswith('Button') and n['name'].casefold()==name.casefold()]
   return matches[0] if len(matches)==1 else None
  node=until(button,8);shot(stage)
  save(stage+'-reports',list(hits))
  ui('act',node['id'])
  save(stage+'-choice',{'button':node,'reports':list(hits)})
 choose('Delete Profile','profile-confirmation')
 for index,doc in enumerate(('first','second')):
  until(lambda:'/report/leave/'+doc in hits,12)
  time.sleep(1)
  stage=f'page-leave-{index}'
  shot(stage)
  hwnd=user32.GetForegroundWindow();pid=wt.DWORD();title=ct.create_unicode_buffer(512)
  user32.GetWindowThreadProcessId(hwnd,ct.byref(pid));user32.GetWindowTextW(hwnd,title,len(title))
  save(stage+'-foreground',{'pid':pid.value,'appPid':proc.pid,'title':title.value,'page':doc})
  if pid.value!=proc.pid:raise Blocked('Ardia must own the foreground for native Leave input')
  save(stage+'-reports',list(hits))
  user32.keybd_event(13,0,0,0);user32.keybd_event(13,0,2,0)
  save(stage+'-choice',{'input':'normal native Enter on the focused Leave button','page':doc,'foreground':title.value,'pid':pid.value,'reports':list(hits)})
 reply=result.get(timeout=45)
 save('profile-delete-reply',repr(reply) if isinstance(reply,Exception) else reply)
 save('after-deletion-state',{'status':rpc('status'),'windows':rpc('windows'),'tabs':rpc('list_tabs'),'profiles':rpc('profiles.list'),'reports':list(hits)})
 shot('after-deletion')
 if isinstance(reply,Exception):raise reply
 assert reply.get('deleted') is True,reply
 assert set(['/report/leave/first','/report/leave/second']).issubset(hits),hits
 assert profile not in [p['id'] for p in rpc('profiles.list')]
 server.shutdown()
 return {'profile':profile,'reply':reply,'reports':hits,'tabs':tab_ids}

env=os.environ.copy();fixtures=root/'packages/import/fixtures/home/Library/Application Support'
for browser,source in [('firefox','Firefox'),('zen','zen')]:
 base=out/'sources'/('Mozilla/Firefox' if browser=='firefox' and windows else 'mozilla/firefox' if browser=='firefox' else 'zen')
 base.mkdir(parents=True);source_profile=fixtures/source/'Profiles'/('abcd1234.default-release' if browser=='firefox' else 'zen12345.Default (release)')
 shutil.copytree(source_profile,base/'Profiles'/'synthetic')
 (base/'profiles.ini').write_text('[Profile0]\nName=Synthetic '+source+'\nIsRelative=1\nPath=Profiles/synthetic\nDefault=1\n')
 if browser=='firefox':
  shutil.copytree(source_profile,base/'Profiles'/'secondary')
  with (base/'profiles.ini').open('a') as f:f.write('\n[Profile1]\nName=Synthetic Firefox secondary\nIsRelative=1\nPath=Profiles/secondary\nDefault=0\n')
for k in ['APPDATA' if windows else 'XDG_CONFIG_HOME']:env[k]=str(out/'sources')
seed={'version':2,'profiles':{'default':{'id':'default','name':'Personal','color':'#007AFF','createdAt':1}},'profileOrder':['default'],'windows':[{'id':'app-features-w1','profileId':'default','incognito':False,'sidebarOpen':True,'frame':[80,80,1080,720],'createdAt':1,'tabIds':[],'activeTabIds':{}}],'windowOrder':['app-features-w1'],'focusedWindowId':'app-features-w1','tabs':[],'groups':[],'splits':[],'closedTabs':[],'closedWindows':[],'closedGroups':[],'cleanedTabs':[],'settings':{'defaultProfileId':'default','onboardingCompleted':True,'cliControl':True,'restoreSession':True,'warnBeforeQuitting':False,'warnBeforeClosingWindow':False,'warnBeforeClosingLastTab':False}}
(data/'session.json').write_text(json.dumps(seed))
desktop_name=None
if windows:
 import ctypes
 from ctypes import wintypes
 native_ui=ctypes.WinDLL('user32',use_last_error=True);native_kernel=ctypes.WinDLL('kernel32',use_last_error=True)
 native_ui.GetThreadDesktop.argtypes=[wintypes.DWORD];native_ui.GetThreadDesktop.restype=wintypes.HANDLE
 native_ui.GetUserObjectInformationW.argtypes=[wintypes.HANDLE,ctypes.c_int,ctypes.c_void_p,wintypes.DWORD,ctypes.POINTER(wintypes.DWORD)]
 name=ctypes.create_unicode_buffer(256);needed=wintypes.DWORD()
 desktop=native_ui.GetThreadDesktop(native_kernel.GetCurrentThreadId())
 if native_ui.GetUserObjectInformationW(desktop,2,ctypes.byref(name),ctypes.sizeof(name),ctypes.byref(needed)):desktop_name=name.value
visible=a.visible_isolated and (not windows or bool(desktop_name and desktop_name==env.get('ARDIA_FEATURE_PRIVATE_DESKTOP')))
save('ui-isolation',{'visible':visible,'privateDesktop':desktop_name if windows else None,'privateXvfb':visible and not windows})
env.update(ARDIA_BACKGROUND='0' if visible else '1',ARDIA_DATA_DIR=str(data),ARDIA_TEST_INPUT='1',ARDIA_LOG='info,ardia_app=debug',RUST_BACKTRACE='1')
exe=Path(a.app)/('Ardia.exe' if windows else 'chrome')
stdout=open(out/'stdout.log','w');stderr=open(out/'stderr.log','w')
try:
 if not windows:
  import dbus
  bus=dbus.SessionBus();status=bus.get_object('org.a11y.Bus','/org/a11y/bus')
  dbus.Interface(status,'org.freedesktop.DBus.Properties').Set('org.a11y.Status','IsEnabled',dbus.Boolean(True))
  import pyatspi
  pyatspi.Registry.getDesktop(0)
 proc=subprocess.Popen([str(exe),'--no-onboarding']+([] if windows else ['--ozone-platform=x11']),cwd=str(exe.parent),env=env,stdout=stdout,stderr=stderr,start_new_session=not windows)
 def ready():
  global connection
  try:connection=connect();return True
  except Exception:return False
 until(ready,120)
 def hello_ready():
  try:return rpc('hello',{'protocol':4})
  except Blocked as e:
   if "didn't answer in time" in str(e):return False
   raise
 until(hello_ready,60);status=rpc('status');save('startup-status',status);save('commands',rpc('commands'));main=status.get('focusedWindow')
 if not main:raise Blocked('no restored ordinary browser window')
 if windows and not visible:raise Blocked('ordinary Windows UI requires a verified private desktop; background mode retained')
 ui();time.sleep(.3)
 try:act('Not now')
 except Blocked:pass
 rpc('new_tab',{'window':main,'url':'about:blank'})
 if a.settings_only_shutdown:case('ordinary-profile-decisions',profile_decisions)
 else:
  case('ordinary-shortcuts-list-and-rebind',shortcuts)
  case('synthetic-firefox-import',lambda:import_browser('firefox'))
  if not a.focused_prompts:case('synthetic-zen-import',lambda:import_browser('zen'))
  case('import-clash-safe-dismissal',lambda:clash('escape'))
  if a.focused_prompts:case('import-clash-immediate-Space-is-safe',lambda:clash('space'))
  case('import-clash-explicit-replace',lambda:clash('replace'))
  if a.focused_prompts:
   case('import-clash-Tab-Space-replaces',lambda:clash('tab-space'))
   case('import-clash-Tab-Enter-replaces',lambda:clash('tab-enter'))
  case('import-clash-close-cancels-run',lambda:clash('close'))
  case('close-confirmation-Escape-keeps-window',close_dismissal)
except Exception as e:
 names=['settings-only-shutdown'] if a.settings_only_shutdown else ['ordinary-shortcuts-list-and-rebind','close-confirmation-Escape-keeps-window','synthetic-firefox-import','synthetic-zen-import','import-clash-safe-dismissal','import-clash-explicit-replace','import-clash-close-cancels-run']
 if a.focused_prompts:
  names=[n for n in names if n!='synthetic-zen-import']+['import-clash-immediate-Space-is-safe','import-clash-Tab-Space-replaces','import-clash-Tab-Enter-replaces']
 for name in names:
  if not any(r['name']==name for r in rows):rows.append({'name':name,'status':'BLOCKED','detail':'startup/control: '+repr(e)})
 shot('startup-blocker')
finally:
 if connection:
  try:
   if not quit_requested:rpc('quit')
  except Exception:pass
  try:connection.close()
  except Exception:pass
 if proc:
  try:proc.wait(timeout=10)
  except subprocess.TimeoutExpired:
   if windows:subprocess.run(['taskkill','/PID',str(proc.pid),'/T','/F'],capture_output=True)
   else:os.killpg(proc.pid,signal.SIGKILL)
 quit_calls=[c for c in calls if c['method']=='quit' and not c['reply'].get('error')]
 quit_detail={'exitCode':proc.returncode if proc else None,'normalQuitReply':quit_calls[-1]['reply'] if quit_calls else None,'rustPanic':'panicked at' in (out/'stderr.log').read_text(errors='replace')}
 save('normal-quit',quit_detail)
 rows.append({'name':'normal-quit','status':'PASS' if quit_detail['exitCode']==0 and quit_calls and not quit_detail['rustPanic'] else 'FAIL','detail':quit_detail})
 if (data/'session.json').exists():save('persisted-store',json.loads((data/'session.json').read_text(encoding='utf-8-sig')))
 favicon_pages=[];favicon_bitmaps=0
 for db in data.rglob('Favicons'):
  try:
   c=sqlite3.connect('file:'+db.as_posix()+'?mode=ro',uri=True)
   mappings=c.execute('select page_url from icon_mapping').fetchall();count=c.execute('select count(*) from favicon_bitmaps where length(image_data)>0').fetchone()[0];c.close()
   favicon_pages.extend(x[0] for x in mappings);favicon_bitmaps+=count
   save('favicons-'+hashlib.sha256(str(db).encode()).hexdigest()[:8],{'path':str(db),'pages':mappings,'bitmaps':count})
  except Exception as e:save('favicon-read-error',repr(e))
 expected_icons=[] if a.settings_only_shutdown else [('firefox','https://www.mozilla.example/')]+([] if a.focused_prompts else [('zen','https://chat.example/room')])
 for browser,expected in expected_icons:
  imported=any(r['name']=='synthetic-'+browser+'-import' and r['status']=='PASS' for r in rows)
  rows.append({'name':browser+'-import-favicons','status':('PASS' if expected in favicon_pages and favicon_bitmaps>0 else 'FAIL') if imported else 'BLOCKED','detail':{'expectedPage':expected,'storedPages':favicon_pages,'bitmaps':favicon_bitmaps}})
 report()
raise SystemExit(1 if any(r['status']!='PASS' for r in rows) else 0)
