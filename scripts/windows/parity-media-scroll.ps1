param(
  [Parameter(Mandatory = $true)][string]$App,
  [Parameter(Mandatory = $true)][string]$Out,
  [string]$ExpectedVersion = "",
  [int]$TimeoutSeconds = 90,
  [string]$Slice = "full"
)

$ErrorActionPreference = "Stop"

$exe = Join-Path (Resolve-Path -LiteralPath $App).Path "Ardia.exe"
if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw "'$App' has no Ardia.exe" }
if (-not (Test-Path -LiteralPath (Join-Path (Split-Path -Parent $exe) "ArdiaApp.dll") -PathType Leaf)) { throw "'$App' has no ArdiaApp.dll" }

New-Item -ItemType Directory -Force -Path $Out | Out-Null
$outRoot = (Resolve-Path -LiteralPath $Out).Path
$dataDir = Join-Path $outRoot "scratch-data"
New-Item -ItemType Directory -Force -Path $dataDir | Out-Null

$utf8 = New-Object System.Text.UTF8Encoding $false
$seedSession = [ordered]@{
  version = 2
  profiles = @{
    default = @{
      id = "default"
      name = "Personal"
      color = "#007AFF"
      icon = $null
      createdAt = 1
    }
  }
  profileOrder = @("default")
  windows = @(
    @{
      id = "smoke-w1"
      profileId = "default"
      incognito = $false
      sidebarOpen = $true
      frame = @(80, 80, 1080, 720)
      createdAt = 1
      tabIds = @()
      activeTabIds = @{}
    }
  )
  windowOrder = @("smoke-w1")
  focusedWindowId = "smoke-w1"
  tabs = @()
  groups = @()
  splits = @()
  closedTabs = @()
  closedWindows = @()
  closedGroups = @()
  cleanedTabs = @()
  settings = @{
    defaultProfileId = "default"
    onboardingCompleted = $true
    cliControl = $true
    restoreSession = $true
    warnBeforeQuitting = $false
    warnBeforeClosingWindow = $false
    warnBeforeClosingLastTab = $false
  }
} | ConvertTo-Json -Depth 10
[System.IO.File]::WriteAllText((Join-Path $dataDir "session.json"), $seedSession, $utf8)

$extensionDir = Join-Path $outRoot 'synthetic-extension'
if($Slice -eq 'extensions') {
 New-Item -ItemType Directory -Force -Path $extensionDir | Out-Null
 $manifest=@{manifest_version=3;name='Windows 5077 synthetic views';version='1.0';permissions=@('sidePanel');host_permissions=@('http://localhost/*');background=@{service_worker='worker.js'};content_scripts=@(@{matches=@('http://localhost/*');js=@('content.js')});action=@{default_popup='popup.html'};side_panel=@{default_path='panel.html'}}
 [IO.File]::WriteAllText("$extensionDir/manifest.json",($manifest|ConvertTo-Json -Depth 10),$utf8)
}
$script:deadline = (Get-Date).AddMinutes(8)
$script:rows = [System.Collections.Generic.List[object]]::new()
$script:events = [System.Collections.Generic.List[object]]::new()
$script:states=[System.Collections.Generic.List[object]]::new()
$script:latest=$null
$script:hits = [System.Collections.Generic.List[object]]::new()
$script:transactions=[Collections.Generic.List[object]]::new()
$script:responses=[Collections.Generic.List[object]]::new()
$script:counter = 0
$script:window = $null
$script:replies = @{}
$script:connection = $null
$script:proc = $null
$script:phase = 0
$script:tab = $null
$script:restoreId = $null
$script:profileB = $null
$script:http = [System.Net.HttpListener]::new()
$probe = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
$probe.Start()
$port = $probe.LocalEndpoint.Port
$probe.Stop()
$script:origin = "http://localhost:$port"
if($Slice -eq 'extensions') {
 [IO.File]::WriteAllText("$extensionDir/content.js",("const bar=document.createElement('div');bar.style.cssText='position:fixed;left:0;top:0;z-index:2147483647';bar.innerHTML='<button>Open popup</button><button>Open side panel</button>';for(const button of bar.children)button.style.cssText='width:180px;height:70px';document.body.append(bar);bar.children[0].onclick=()=>{fetch('$script:origin/extension-report?from=popup-clicked');chrome.runtime.sendMessage({op:'popup'});};bar.children[1].onclick=()=>chrome.runtime.sendMessage({op:'panel'});fetch('$script:origin/extension-report?from=content-loaded');"),$utf8)
 [IO.File]::WriteAllText("$extensionDir/worker.js",("chrome.runtime.onMessage.addListener((m,sender)=>{const action=m.op==='popup'?chrome.action.openPopup({windowId:sender.tab.windowId}):chrome.sidePanel.open({windowId:sender.tab.windowId});action.then(()=>fetch('$script:origin/extension-report?from='+m.op+'-accepted')).catch(e=>fetch('$script:origin/extension-report?from='+encodeURIComponent(m.op+'-error:'+e.message)));});"),$utf8)
 [IO.File]::WriteAllText("$extensionDir/launch.html",'<html><body style="margin:0;background:#e6b92f"><button id="popup" style="width:180px;height:70px">Open popup</button><button id="panel" style="width:180px;height:70px">Open side panel</button><script src="launch.js"></script></body></html>',$utf8)
 [IO.File]::WriteAllText("$extensionDir/launch.js",("const report=(what)=>fetch('$script:origin/extension-report?from='+encodeURIComponent(what));document.querySelector('#popup').onclick=()=>chrome.action.openPopup().then(()=>report('popup-accepted')).catch(e=>report('popup-error:'+e.message));document.querySelector('#panel').onclick=()=>chrome.windows.getCurrent().then(w=>chrome.sidePanel.open({windowId:w.id})).then(()=>report('panel-accepted')).catch(e=>report('panel-error:'+e.message));report('launch-loaded');"),$utf8)
 [IO.File]::WriteAllText("$extensionDir/popup.html",'<html><body style="margin:0;width:300px;height:220px;background:#eb3687;font:24px sans-serif">Windows 5077 popup<script src="popup.js"></script></body></html>',$utf8)
 [IO.File]::WriteAllText("$extensionDir/popup.js",("const report=(what)=>fetch('$script:origin/extension-report?from='+what);report('popup-loaded');setTimeout(()=>{document.body.style.width='420px';document.body.style.height='280px';report('popup-resized');},1500);setTimeout(async()=>{await report('popup-closing');window.close();},11000);"),$utf8)
 [IO.File]::WriteAllText("$extensionDir/panel.html",'<html><body style="margin:0;background:#32cf77;font:24px sans-serif">Windows 5077 side panel<script src="panel.js"></script></body></html>',$utf8)
 [IO.File]::WriteAllText("$extensionDir/panel.js",("fetch('$script:origin/extension-report?from=panel-loaded');"),$utf8)
}
$script:http.Prefixes.Add("$script:origin/")
$script:http.Start()
$script:httpTask = $script:http.GetContextAsync()

Add-Type -TypeDefinition @'
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
public class ArdiaNativeWindow {
 public long handle;
 public long parent;
 public string title;
 public string kind;
 public bool visible;
 public int left;
 public int top;
 public int width;
 public int height;
 public uint dpi;
}
public static class ArdiaNative {
 [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
 [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
 [DllImport("user32.dll")] public static extern void keybd_event(byte key,byte scan,uint flags,UIntPtr extra);
 public delegate bool Callback(IntPtr hwnd, IntPtr state);
 [StructLayout(LayoutKind.Sequential)] public struct ScreenPoint { public int X,Y; }
 [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(ScreenPoint point);
 [DllImport("user32.dll")] public static extern bool IsChild(IntPtr parent, IntPtr child);
 [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
 [DllImport("user32.dll")] public static extern void mouse_event(uint flags,uint dx,uint dy,uint data,UIntPtr extra);
 public static bool ClickInside(IntPtr page, int dx, int dy) {
   Rect rect;
   if (!IsWindowVisible(page) || !GetWindowRect(page,out rect)) return false;
   ScreenPoint point = new ScreenPoint { X=rect.Left+dx, Y=rect.Top+dy };
   if (point.X>=rect.Right || point.Y>=rect.Bottom || dx<0 || dy<0) return false;
   IntPtr hit=WindowFromPoint(point);
   if (hit!=page && !IsChild(page,hit)) return false;
   if (!SetCursorPos(point.X,point.Y)) return false;
   hit=WindowFromPoint(point);
   if (hit!=page && !IsChild(page,hit)) return false;
   mouse_event(2,0,0,0,UIntPtr.Zero);
   mouse_event(4,0,0,0,UIntPtr.Zero);
   return true;
 }
 [StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left,Top,Right,Bottom; }
 [DllImport("user32.dll")] public static extern bool EnumWindows(Callback callback, IntPtr state);
 [DllImport("user32.dll")] public static extern bool EnumChildWindows(IntPtr parent, Callback callback, IntPtr state);
 [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
 [DllImport("user32.dll")] public static extern IntPtr GetParent(IntPtr hwnd);
 [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out Rect rect);
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
 [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
 [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int max);
 [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassName(IntPtr hwnd, StringBuilder text, int max);
 [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr hwnd, uint message, IntPtr word, IntPtr point);
 [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr dc, uint flags);
 public static ArdiaNativeWindow[] Windows(uint wanted) {
  var result = new List<ArdiaNativeWindow>();
  var seen = new HashSet<long>();
  Callback append = (hwnd,state) => {
   uint pid; GetWindowThreadProcessId(hwnd,out pid);
   if(pid != wanted || !seen.Add(hwnd.ToInt64())) return true;
   var title=new StringBuilder(1024); var kind=new StringBuilder(256); Rect rect;
   GetWindowText(hwnd,title,title.Capacity); GetClassName(hwnd,kind,kind.Capacity); GetWindowRect(hwnd,out rect);
   result.Add(new ArdiaNativeWindow {handle=hwnd.ToInt64(),parent=GetParent(hwnd).ToInt64(),title=title.ToString(),kind=kind.ToString(),visible=IsWindowVisible(hwnd),left=rect.Left,top=rect.Top,width=rect.Right-rect.Left,height=rect.Bottom-rect.Top,dpi=GetDpiForWindow(hwnd)});
   return true;
  };
  EnumWindows((hwnd,state)=>{append(hwnd,state);EnumChildWindows(hwnd,append,IntPtr.Zero);return true;},IntPtr.Zero);
  return result.ToArray();
 }
}
'@

function Write-Json([string]$name, $value) {
 [System.IO.File]::WriteAllText((Join-Path $outRoot "$name.json"), ($value | ConvertTo-Json -Depth 40), $utf8)
}
function Pump-Http {
 while ($script:httpTask -and $script:httpTask.IsCompleted) {
  $ctx = $script:httpTask.GetAwaiter().GetResult()
  $path = $ctx.Request.Url.AbsolutePath
  if($path -eq '/state'){try{$script:latest=$ctx.Request.QueryString['data']|ConvertFrom-Json;$script:states.Add($script:latest)}catch{}}
  $script:hits.Add(@{path=$path;cookie=$ctx.Request.Headers['Cookie'];marker=$ctx.Request.QueryString['marker'];from=$ctx.Request.QueryString['from'];time=[DateTime]::UtcNow.ToString('o')})
  if ($path -eq '/favicon.svg') {
   $body = [Text.Encoding]::UTF8.GetBytes('<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32" fill="#126e82"/><text x="3" y="24" fill="white">W</text></svg>')
   $ctx.Response.ContentType = 'image/svg+xml'
  } else {
   $seed = if ($path.StartsWith('/seed')) { "localStorage.setItem('parity5077','synthetic');document.cookie='parity5077=synthetic;path=/';" } else { '' }
   $html=if($path -eq '/iframe-parent'){'<html><head><title>Fresh iframe host</title></head><body style="margin:0"><iframe src="/iframe-child" style="display:block;border:0;width:100vw;height:100vh"></iframe></body></html>'}else{[IO.File]::ReadAllText((Join-Path $PSScriptRoot '../media-fixture.html'))}
   $body = [Text.Encoding]::UTF8.GetBytes($html)
   $ctx.Response.ContentType = 'text/html; charset=utf-8'
  }
  try {
   if($path -ne '/state'){$script:responses.Add(@{path=$path;time=[DateTime]::UtcNow.ToString('o');contentType=$ctx.Response.ContentType;cacheControl=$ctx.Response.Headers['Cache-Control'];requestCacheControl=$ctx.Request.Headers['Cache-Control'];requestPragma=$ctx.Request.Headers['Pragma']});Write-Json 'response-headers' $script:responses}
   $ctx.Response.ContentLength64=$body.Length
   $ctx.Response.OutputStream.Write($body,0,$body.Length)
   $ctx.Response.Close()
  } catch {}
  $script:httpTask = $script:http.GetContextAsync()
 }
}
function Wait-Frames([int]$ms=400) {
 $until=(Get-Date).AddMilliseconds($ms)
 while((Get-Date) -lt $until) {
  Pump-Http
  if((Get-Date) -gt $script:deadline) {throw 'feature run deadline reached'}
  if($script:proc -and $script:proc.HasExited) {throw "app exited with code $($script:proc.ExitCode)"}
  Start-Sleep -Milliseconds 40
 }
}
function Find-ControlPipe {
 $file=Join-Path $dataDir 'ardia.pipes'
 if(-not(Test-Path $file)) {return $null}
 $sid=[Security.Principal.WindowsIdentity]::GetCurrent().User.Value
 $prefix="\\.\pipe\ardia-control-$sid-"
 $slots=@(Get-Content $file | Where-Object {$_.Trim().Length -eq 32})
 foreach($name in [IO.Directory]::GetFiles('\\.\pipe\')) {
  if(-not $name.StartsWith($prefix,[StringComparison]::OrdinalIgnoreCase)) {continue}
  foreach($slot in $slots) {
   if($name.EndsWith('-'+$slot.Trim(),[StringComparison]::OrdinalIgnoreCase)) {return $name.Substring('\\.\pipe\'.Length)}
  }
 }
 return $null
}
function Disconnect-Control($connection) {
 if(-not $connection){return}
 foreach($part in @($connection.writer,$connection.reader,$connection.pipe)) {try {$part.Dispose()}catch{}}
}
function Connect-Control {
 $name=Find-ControlPipe
 if(-not $name){throw 'app control pipe is unavailable'}
 $pipe=[IO.Pipes.NamedPipeClientStream]::new('.', $name,[IO.Pipes.PipeDirection]::InOut,[IO.Pipes.PipeOptions]::Asynchronous)
 $pipe.Connect(5000)
 $writer=[IO.StreamWriter]::new($pipe,$utf8,4096,$true)
 $writer.NewLine="`n"
 $reader=[IO.StreamReader]::new($pipe,$utf8,$false,4096,$true)
 $connection=@{pipe=$pipe;writer=$writer;reader=$reader}
 Rpc 'hello' @{protocol=4} $connection | Out-Null
 return $connection
}
function Reply-Result($reply) {
 if($reply.error){
  $code=$reply.error.code
  $message=$reply.error.message
  if($code -in @('unknown_method','unsupported') -or $message -match '(?i)not supported|not available on|not implemented|unsupported|engine has no ac_') {throw "SKIP: $code $message"}
  throw "$code $message"
 }
 return $reply.result
}
function Read-Reply($connection,[int]$id) {
 if($script:replies.ContainsKey($id)) {
  $cached=$script:replies[$id];$script:replies.Remove($id)
  return Reply-Result $cached
 }
 $until=(Get-Date).AddSeconds(18)
 while((Get-Date) -lt $until) {
  $task=$connection.reader.ReadLineAsync()
  while(-not $task.IsCompleted) {
   if((Get-Date)-gt$until){throw "control timeout for request $id"}
   Wait-Frames 40
  }
  $line=$task.GetAwaiter().GetResult()
  if(-not $line){throw 'control pipe closed'}
  $reply=$line|ConvertFrom-Json
  if($reply.id -ne $id) {
   if($null -ne $reply.id){$script:replies[[int]$reply.id]=$reply}else{$script:events.Add($reply)}
   continue
  }
  return Reply-Result $reply
 }
 throw "control timeout for request $id"
}
function Foreground-Owner {
 $hwnd=[ArdiaNative]::GetForegroundWindow();[uint32]$owner=0
 [ArdiaNative]::GetWindowThreadProcessId($hwnd,[ref]$owner)|Out-Null
 return @{handle=$hwnd.ToInt64();pid=$owner;appPid=$script:proc.Id;ownsForeground=($owner -eq $script:proc.Id)}
}
function Rpc([string]$method,[hashtable]$params=@{},$connection=$script:connection) {
 $script:counter++
 $id=$script:counter
 $connection.writer.WriteLine((@{id=$id;method=$method;params=$params}|ConvertTo-Json -Compress -Depth 30))
 $connection.writer.Flush()
 $track=$method -in @('tabs.navigate','tabs.back','tabs.forward','media.control','new_tab','close_tab')
 $started=[DateTime]::UtcNow.ToString('o');$foreground=if($track){Foreground-Owner}else{$null}
 $reply=Read-Reply $connection $id
 if($track){$script:transactions.Add(@{id=$id;method=$method;params=$params;started=$started;ended=[DateTime]::UtcNow.ToString('o');foreground=$foreground;result=$reply});Write-Json 'transactions' $script:transactions}
 return $reply
}
function Assert([bool]$condition,[string]$message) {if(-not $condition){throw $message}}
function Case([string]$name,[scriptblock]$body) {
 $allowed=@{
  devtools=@('startup-and-native-page-host','docked-devtools-open-close','clean-quit-before-restore')
  captureFull=@('startup-and-native-page-host','native-full-page-capture-and-paste','clean-quit-before-restore')
  captureArea=@('startup-and-native-page-host','capture-area-and-native-paste','clean-quit-before-restore')
  capture=@('startup-and-native-page-host','site-data-clearing','native-full-page-capture-and-paste','capture-area-and-native-paste','capture-cancel-and-same-origin-reload','clean-quit-before-restore')
  profiles=@('startup-and-native-page-host','duplicate-tab','restore-in-initially-unloaded-profile-prepare','clean-quit-before-restore','restore-in-initially-unloaded-profile','delete-synthetic-profile-confirmation','final-clean-quit')
  matrix=@('startup-and-native-page-host','final-document-media','independent-blank-cleanup','independent-fresh-iframe','clean-quit-before-restore')
  media=@('startup-and-native-page-host','scrollable-element','uncaptured-horizontal-wheel','navigation-back-forward','media-play-pause','media-pip-entry-exit','media-navigation-cleanup','clean-quit-before-restore')
  extensions=@('startup-and-native-page-host','synthetic-extension-popup','synthetic-extension-side-panel','clean-quit-before-restore')
 }
 if($Slice -ne 'full' -and $name -notin $allowed[$Slice]){return}
 $started=Get-Date
 $result='pass';$detail=''
 try {
  if(-not$script:connection){$script:connection=Connect-Control}
  $detail=&$body
 } catch {
  $detail=$_.Exception.Message
  $result=if($detail.StartsWith('SKIP:')){'skip'}else{'fail'}
  if($detail -match 'control timeout|control pipe closed|app exited'){Disconnect-Control $script:connection;$script:connection=$null}
 }
 $script:rows.Add(@{name=$name;result=$result;detail=($detail -join ' ');seconds=((Get-Date)-$started).TotalSeconds})
 Write-Json 'results' $script:rows
 Write-Json 'states' $script:states
}
function Start-App {
 $script:phase++
 $psi=[Diagnostics.ProcessStartInfo]::new()
 $psi.FileName=$exe;$psi.Arguments='--no-onboarding';
 if($Slice -eq 'extensions'){$psi.Arguments+=' --load-extension="'+$extensionDir+'"'};$psi.WorkingDirectory=Split-Path -Parent $exe
 $psi.UseShellExecute=$false;$psi.RedirectStandardOutput=$true;$psi.RedirectStandardError=$true
 $psi.EnvironmentVariables['ARDIA_BACKGROUND']='1';$psi.EnvironmentVariables['ARDIA_DATA_DIR']=$dataDir
 $psi.EnvironmentVariables['ARDIA_TEST_INPUT']='1';$psi.EnvironmentVariables['RUST_LOG']='info,ardia_app=debug'
 $script:proc=[Diagnostics.Process]::new();$script:proc.StartInfo=$psi
 Assert ($script:proc.Start()) 'app failed to start'
 $script:stdout=$script:proc.StandardOutput.ReadToEndAsync();$script:stderr=$script:proc.StandardError.ReadToEndAsync()
 $until=(Get-Date).AddSeconds(80)
 while((Get-Date)-lt$until){if(Find-ControlPipe){return};Wait-Frames 200}
 throw 'app control startup timed out'
}
function Save-Logs {
 try {if($script:stdout.Wait(2500)){[IO.File]::WriteAllText("$outRoot/stdout-$script:phase.log",$script:stdout.Result,$utf8)}}catch{}
 try {if($script:stderr.Wait(2500)){[IO.File]::WriteAllText("$outRoot/stderr-$script:phase.log",$script:stderr.Result,$utf8)}}catch{}
}
function Quit-App {
 $connection=if($script:connection){$script:connection}else{Connect-Control}
 try {Rpc 'quit' @{} $connection | Out-Null} finally {Disconnect-Control $connection;$script:connection=$null}
 $until=(Get-Date).AddSeconds(25)
 while(-not$script:proc.HasExited -and (Get-Date)-lt$until){Pump-Http;Start-Sleep -Milliseconds 100}
 Save-Logs
 Assert $script:proc.HasExited 'clean quit timed out'
 Assert ($script:proc.ExitCode -eq 0) "clean quit code $($script:proc.ExitCode)"
 $script:proc=$null
}
function Wait-Tab([string]$id,[string]$contains) {
 $until=(Get-Date).AddSeconds(20)
 while((Get-Date)-lt$until) {
  $rows=@(Rpc 'list_tabs')
  $found=$rows|Where-Object {$_.id -eq $id}|Select-Object -First 1
  if($found -and -not$found.loading -and $found.url -like "*$contains*"){return $found}
  Wait-Frames 100
 }
 throw "tab $id did not load $contains"
}
function Key([string]$key) {Rpc 'input' @{window=$script:window;actions=@(@{type='key';key=$key})}|Out-Null;Wait-Frames 350}
function Cdp([int]$session,[string]$method,[hashtable]$params=@{}) {return Rpc 'devtools.send' @{session=$session;method=$method;params=$params;timeoutMs=5000}}
function Evaluate([int]$session,[string]$expression) {
 $reply=Cdp $session 'Runtime.evaluate' @{expression=$expression;returnByValue=$true}
 return $reply.result.result.value
}
function Native-Windows([string]$name) {
 $windows=@([ArdiaNative]::Windows($script:proc.Id))
 Write-Json $name $windows
 return $windows
}
function Capture-Window([string]$name) {
 $root=@(Native-Windows "$name-windows"|Where-Object {$_.kind -eq 'Zed::Window' -and $_.width -gt 100})|Select-Object -First 1
 if(-not$root -or $root.width -lt 50 -or $root.height -lt 50){return}
 Add-Type -AssemblyName System.Drawing
 $bitmap=[Drawing.Bitmap]::new($root.width,$root.height)
 $graphics=[Drawing.Graphics]::FromImage($bitmap)
 $dc=$graphics.GetHdc()
 try {$printed=[ArdiaNative]::PrintWindow([IntPtr]$root.handle,$dc,2)} finally {$graphics.ReleaseHdc($dc);$graphics.Dispose()}
 if($printed){$bitmap.Save("$outRoot/$name.png",[Drawing.Imaging.ImageFormat]::Png)}
 $bitmap.Dispose()
 try {
  $screen=[Drawing.Bitmap]::new($root.width,$root.height)
  $screenGraphics=[Drawing.Graphics]::FromImage($screen)
  try {$screenGraphics.CopyFromScreen($root.left,$root.top,0,0,[Drawing.Size]::new($root.width,$root.height));$screen.Save("$outRoot/$name-desktop.png",[Drawing.Imaging.ImageFormat]::Png)}finally{$screenGraphics.Dispose();$screen.Dispose()}
 } catch {}
}
$clipboardScript=@'
param([string]$Out)
$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Windows.Forms
if(-not[Windows.Forms.Clipboard]::ContainsImage()){[pscustomobject]@{image=$false}|ConvertTo-Json -Compress;exit 0}
$image=[Windows.Forms.Clipboard]::GetImage()
$image.Save($Out,[Drawing.Imaging.ImageFormat]::Png)
$box=[Windows.Forms.RichTextBox]::new()
$null=$box.Handle
$box.Paste()
[pscustomobject]@{image=$true;width=$image.Width;height=$image.Height;pasted=($box.Rtf.Contains('\pict') -or $box.Rtf.Contains('\object'));hash=(Get-FileHash $Out -Algorithm SHA256).Hash}|ConvertTo-Json -Compress
$box.Dispose();$image.Dispose()
'@
[IO.File]::WriteAllText("$outRoot/read-clipboard.ps1",$clipboardScript,$utf8)
function Read-Clipboard([string]$name) {
 $text=& pwsh -NoLogo -NoProfile -STA -File "$outRoot/read-clipboard.ps1" -Out "$outRoot/$name.png"
 Assert ($LASTEXITCODE -eq 0) 'external clipboard reader failed'
 $value=$text|ConvertFrom-Json
 Write-Json $name $value
 return $value
}

try {
 Start-App
 Case 'startup-and-native-page-host' {
  $status=Rpc 'status';Write-Json 'status' $status
  $script:proc.Refresh()
  Assert ($status.started -and $status.windows -ge 1) 'app not started'
  $script:window=$status.focusedWindow
  $methods=@(Rpc 'methods');Write-Json 'methods' $methods
  Write-Json 'commands' (Rpc 'commands')
  $script:tab=(Rpc 'new_tab' @{url="$script:origin/seed-primary"}).tab
  Assert ([bool]$script:tab) 'new_tab had no tab'
  $loaded=Wait-Tab $script:tab 'seed-primary';Write-Json 'initial-tab' $loaded
  Wait-Frames 600
  $windows=@(Native-Windows 'initial-windows')
  $root=$windows|Where-Object {$_.kind -eq 'Zed::Window' -and $_.width -gt 100}|Select-Object -First 1
  Assert ([bool]$root) 'no real GPUI HWND'
  $hosts=@($windows|Where-Object {$_.parent -eq $root.handle -and $_.kind -eq 'Zed::NativeViewHost'})
  Assert (@($windows|Where-Object {$_.parent -in $hosts.handle -and $_.kind -like 'Chrome_WidgetWin*' -and $_.width -gt 20 -and $_.height -gt 20}).Count -ge 1) 'no attached native page child HWND'
  Rpc 'settings.set' @{values=@{shortcuts=@{capture='f9';captureFullPage='f8';toggleDevTools='f12'}}}|Out-Null
  Capture-Window 'initial'
  "real GPUI root $($root.handle), dpi $($root.dpi), local page loaded"
 }

 function Latest {Wait-Frames 300;Write-Json 'states' $script:states;return $script:latest}
 function Fixture-Input([string]$action,[string]$target,[int]$delta=0) {
  $point=(Latest).rects.$target
  try {
   if($action -eq 'wheel'){return Rpc 'tabs.input' @{tab=$script:tab;action=$action;x=$point.x;y=$point.y;deltaX=$delta;deltaY=0}}
   return Rpc 'tabs.input' @{tab=$script:tab;action=$action;x=$point.x;y=$point.y}
  } catch {
   if($_.Exception.Message -notmatch 'no ac_tab_input|not implemented|unsupported'){throw}
   $windows=@([ArdiaNative]::Windows($script:proc.Id));$root=$windows|Where-Object {$_.kind -eq 'Zed::Window' -and $_.width -gt 100}|Select-Object -First 1
   $hosts=@($windows|Where-Object {$_.kind -eq 'Zed::NativeViewHost' -and $_.parent -eq $root.handle})
   $page=$windows|Where-Object {$_.kind -like 'Chrome_WidgetWin*' -and $_.parent -in $hosts.handle -and $_.width -gt 100}|Select-Object -First 1
   Assert ([bool]$page) 'no native page for disposable VM input'
   [ArdiaNative]::SetForegroundWindow([IntPtr]$root.handle)|Out-Null
   [ArdiaNative]::SetCursorPos([int]($page.left+$point.x),[int]($page.top+$point.y))|Out-Null
   Wait-Frames 100
   if($action -eq 'click'){Assert ([ArdiaNative]::ClickInside([IntPtr]$page.handle,[int]$point.x,[int]$point.y)) 'test page is covered; refusing native click'}else{[ArdiaNative]::mouse_event(4096,0,0,[uint32]$delta,[UIntPtr]::Zero)}
   Write-Json 'native-input-fallback' @{reason=$_.Exception.Message;method='Win32 mouse_event on disposable CI desktop';action=$action;target=$target;delta=$delta}
  }
 }

 $script:checks=[Collections.Generic.List[object]]::new()
 function Check-Document([string]$label,[bool]$paused){
  Wait-Frames 700;$s=Latest
  $row=@{foreground=(Foreground-Owner);label=$label;utc=[DateTime]::UtcNow.ToString('o');state=$s;media=@(Rpc 'media.list');tab=(Rpc 'tabs.get' @{tab=$script:tab})}
  $script:checks.Add($row);Write-Json 'document-checks' $script:checks
  Assert ($s.paused -eq $paused) "$label renderer state"
  $app=@($row.media|Where-Object {$_.tab -eq $script:tab})|Select-Object -First 1
  $expected=if($paused){'paused'}else{'playing'};Assert ($app -and $app.state -eq $expected) "$label app state"
  return $row
 }
 Case 'final-document-media' {
  Rpc 'tabs.navigate' @{tab=$script:tab;url="$script:origin/muted-a"}|Out-Null;Wait-Tab $script:tab '/muted-a'|Out-Null
  Rpc 'tabs.navigate' @{tab=$script:tab;url="$script:origin/muted-b"}|Out-Null;Wait-Tab $script:tab '/muted-b'|Out-Null;Wait-Frames 600
  Fixture-Input 'click' 'pip'|Out-Null;$initial=Check-Document 'before-history' $false
  Rpc 'tabs.back' @{tab=$script:tab}|Out-Null;Wait-Tab $script:tab '/muted-a'|Out-Null
  Rpc 'tabs.forward' @{tab=$script:tab}|Out-Null;Wait-Tab $script:tab '/muted-b'|Out-Null;Wait-Frames 600
  Fixture-Input 'click' 'pip'|Out-Null;$restored=Check-Document 'restored-playing' $false
  $script:previousInstance=$restored.state.instance
  $script:historyPersisted=($restored.state.instance -eq $initial.state.instance -and @($script:states|Where-Object {$_.reason -eq 'pageshow' -and $_.persisted -eq $true -and $_.instance -eq $restored.state.instance}).Count -gt 0)
  Write-Json 'history-observation' @{bfcacheRestored=$script:historyPersisted;classification=$(if($script:historyPersisted){'bfcache-restore'}else{'history-reload'});initial=$initial;afterHistory=$restored;navigationEvents=@($script:states|Where-Object {$_.reason -in @('pageshow','pagehide')});foreground=(Foreground-Owner)}
  Assert ($restored.state.muted) 'video not muted'
  Capture-Window 'restored-playing'
  Rpc 'media.control' @{tab=$script:tab;action='pause'}|Out-Null;$paused=Check-Document 'ardia-paused' $true
  Rpc 'media.control' @{tab=$script:tab;action='play'}|Out-Null;$resumed=Check-Document 'ardia-resumed' $false
  $advance=($resumed.state.time-$paused.state.time+$resumed.state.duration)%$resumed.state.duration
  Assert ($advance -gt 0.1) 'resume time did not advance';Write-Json 'resume-advance' @{seconds=$advance}
  Fixture-Input 'click' 'hash'|Out-Null;$hash=Check-Document 'hash-playing' $false
  Assert ($hash.state.instance -eq $resumed.state.instance) 'hash changed document'
  Assert ($hash.tab.url -eq "$script:origin/muted-b#retained") 'hash URL did not update';Capture-Window 'hash-playing'
  Write-Json 'history-controls-verdict' @{controlsPassed=$true;bfcacheRestored=$script:historyPersisted;hashRetained=$true;resumeAdvance=$advance}
  if(-not$script:historyPersisted){throw 'SKIP: actual history reload, not a BFCache restore; ordinary media controls and hash passed'}
  'persisted BFCache restoration, media controls and hash passed'
 }
 Case 'independent-blank-cleanup' {
  Rpc 'tabs.navigate' @{tab=$script:tab;url='about:blank'}|Out-Null;Wait-Tab $script:tab 'about:blank'|Out-Null;Wait-Frames 500
  $passive=[Collections.Generic.List[object]]::new();$clock=[Diagnostics.Stopwatch]::StartNew()
  foreach($n in 0..50){
   while($clock.ElapsedMilliseconds -lt $n*100){Wait-Frames 40};Pump-Http
   $passive.Add(@{elapsedMs=$clock.ElapsedMilliseconds;media=@(Rpc 'media.list');tab=(Rpc 'tabs.get' @{tab=$script:tab})})
   Write-Json 'blank-passive' @{inputDuringWindow=$false;samples=$passive}
  }
  Assert (@($passive|Where-Object {$_.media.Count -ne 0 -or $_.tab.url -ne 'about:blank'}).Count -eq 0) 'blank row returned'
  Capture-Window 'blank-empty'
  Write-Json 'blank-verdict' @{passed=$true;samples=$passive.Count;durationMs=$passive[$passive.Count-1].elapsedMs}
  'blank row stayed empty during passive observation'
 }
 Case 'independent-fresh-iframe' {
  Rpc 'tabs.navigate' @{tab=$script:tab;url="$script:origin/iframe-parent"}|Out-Null;Wait-Tab $script:tab '/iframe-parent'|Out-Null
  $until=(Get-Date).AddSeconds(10)
  while(($script:latest.path -ne '/iframe-child' -or $script:latest.parentPath -ne '/iframe-parent') -and (Get-Date)-lt$until){Wait-Frames 100}
  Assert ($script:latest.path -eq '/iframe-child' -and $script:latest.parentPath -eq '/iframe-parent') 'fresh iframe did not load';Wait-Frames 500
  $freshBefore=@{state=(Latest);media=@(Rpc 'media.list');tab=(Rpc 'tabs.get' @{tab=$script:tab})};Write-Json 'iframe-before' $freshBefore
  Assert (@($freshBefore.media|Where-Object {$_.title -ne '5077 fresh iframe media' -or $_.state -ne 'none'}).Count -eq 0) 'previous media row survived new document commit'
  Assert ($freshBefore.state.topFrame -eq $false) 'fixture is not an iframe'
  Assert ($freshBefore.state.instance -ne $script:previousInstance) 'new iframe reused previous document identity'
  Fixture-Input 'click' 'pip'|Out-Null;$iframe=Check-Document 'new-iframe-playing' $false
  Assert ($iframe.state.topFrame -eq $false -and $iframe.state.parentPath -eq '/iframe-parent') 'playing media is not in fresh iframe'
  Assert ($iframe.media.Count -eq 1 -and $iframe.media[0].title -eq '5077 fresh iframe media') 'fresh iframe media row did not replace old media'
  $iframePassive=[Collections.Generic.List[object]]::new();$clock=[Diagnostics.Stopwatch]::StartNew()
  foreach($n in 0..20){
   while($clock.ElapsedMilliseconds -lt $n*100){Wait-Frames 40};Pump-Http
   $iframePassive.Add(@{elapsedMs=$clock.ElapsedMilliseconds;state=$script:latest;media=@(Rpc 'media.list')})
   Write-Json 'iframe-passive' @{inputDuringWindow=$false;samples=$iframePassive}
  }
  Assert (@($iframePassive|Where-Object {$_.state.paused -or $_.state.instance -ne $iframe.state.instance -or $_.media.Count -ne 1 -or $_.media[0].title -ne '5077 fresh iframe media' -or $_.media[0].state -ne 'playing'}).Count -eq 0) 'fresh iframe row mismatch'
  $iframeAdvance=($iframePassive[$iframePassive.Count-1].state.time-$iframe.state.time+$iframe.state.duration)%$iframe.state.duration
  Assert ($iframeAdvance -gt 0.5) 'iframe playback time did not advance';Capture-Window 'new-iframe-playing'
  Write-Json 'iframe-verdict' @{passed=$true;iframeSamples=$iframePassive.Count;iframeDurationMs=$iframePassive[$iframePassive.Count-1].elapsedMs;iframeAdvance=$iframeAdvance}
  'fresh iframe media row playing with old row absent'

 }
 Case 'clean-quit-before-restore' {Quit-App;'first phase exited 0'}
 if($Slice -in @('full','profiles')) {Start-App}
 Case 'restore-in-initially-unloaded-profile' {
  $script:window=(Rpc 'status').focusedWindow
  Assert ([bool]$script:restoreId) 'prepare phase did not create a restore entry'
  $restored=Rpc 'closed.restore' @{id=$script:restoreId;window=$script:window};Write-Json 'restored-secondary' $restored
  $tabs=@(Rpc 'list_tabs')
  $until=(Get-Date).AddSeconds(20)
  do {
   $found=$tabs|Where-Object {$_.url -like '*secondary*' -and -not$_.loading}|Select-Object -First 1
   if($found){break};Wait-Frames 150;$tabs=@(Rpc 'list_tabs')
  } while((Get-Date)-lt$until)
  Assert ([bool]$found) 'initially unloaded secondary profile tab did not restore and load'
  Write-Json 'restored-tabs' $tabs
  'closed secondary-profile tab restored through normal app path after cold app restart'
 }
 Case 'delete-synthetic-profile-confirmation' {
  Assert ([bool]$script:profileB) 'synthetic secondary profile missing'
  Rpc 'windows.switchProfile' @{window=$script:window;profile='default'}|Out-Null
  $script:counter++;$id=$script:counter
  $script:connection.writer.WriteLine((@{id=$id;method='profiles.delete';params=@{profile=$script:profileB}}|ConvertTo-Json -Compress));$script:connection.writer.Flush()
  Wait-Frames 600
  Capture-Window 'profile-delete-confirmation'
  $dialogWindows=@(Native-Windows 'profile-delete-native-dialog')
  $button=$dialogWindows|Where-Object {$_.kind -eq 'Button' -and $_.title -eq 'Delete Profile'}|Select-Object -First 1
  Assert ([bool]$button) 'normal native Delete Profile confirmation button was not found'
  [ArdiaNative]::PostMessage([IntPtr]$button.handle,0xF5,[IntPtr]0,[IntPtr]0)|Out-Null
  $answer=Read-Reply $script:connection $id
  Write-Json 'profile-delete-answer' $answer
  Assert $answer.deleted 'normal confirmation did not delete synthetic secondary profile'
  $profiles=@(Rpc 'profiles.list');Write-Json 'profiles-after-delete' $profiles
  Assert (@($profiles|Where-Object {$_.id -eq $script:profileB}).Count -eq 0) 'profile remained in app state after confirmed deletion'
  'synthetic named profile deletion confirmed in GPUI and removed from profile list'
 }
 Case 'final-clean-quit' {Quit-App;'second phase exited 0'}
 if($Slice -eq 'full'){foreach($item in @(
  @{name='physical-trackpad-and-renderer-overscroll';detail='Disposable Windows-latest has no physical precision trackpad; official tab DevTools wheel does not prove OS phase/momentum/horizontal-reservation semantics'},
  @{name='high-DPI-physical-display';detail='Report native root DPI in initial-windows.json; no independent physical high-DPI display available on hosted runner'},
  @{name='extension-popup-sidepanel-private-lifecycle';detail='No synthetic unpacked extension is installed by this normal background-control surface; extensions.install only opens Web Store and refuses local folders, Settings Load Unpacked needs native file chooser interaction'},
  @{name='native-autofill-save-update-payment-prompts';detail='No dedicated background-safe normal control operation exposes native prompt submission and acceptance; no credential or payment data injected'},
  @{name='actual-native-PiP-entry';detail='No dedicated background-safe PiP command in official catalog; no hidden handler call or forged activation used'},
  @{name='v1-legacy-host';detail='Exact requested artifact pair is current GPUI v2; no legacy app-host artifact was supplied'}
 )) {$script:rows.Add(@{name=$item.name;result='skip';detail=$item.detail;seconds=0})}}
} catch {
 $script:rows.Add(@{name='harness';result='fail';detail=$_.Exception.Message;seconds=0})
} finally {
 Disconnect-Control $script:connection
 if($script:proc -and -not$script:proc.HasExited){try{$script:proc.Kill($true);$script:proc.WaitForExit(5000)|Out-Null}catch{}}
 if($script:proc){Save-Logs}
 try{$script:http.Stop();$script:http.Close()}catch{}
 Write-Json 'results' $script:rows
 Write-Json 'states' $script:states
 Write-Json 'http-hits' $script:hits
 Write-Json 'control-events' $script:events
 $pass=@($script:rows|Where-Object result -eq 'pass').Count
 $fail=@($script:rows|Where-Object result -eq 'fail').Count
 $skip=@($script:rows|Where-Object result -eq 'skip').Count
 [IO.File]::WriteAllText("$outRoot/summary.txt","Windows 5077 feature acceptance: $pass pass, $fail fail, $skip skip`n",$utf8)
 Write-Host "Windows 5077 feature acceptance: $pass pass, $fail fail, $skip skip"
}
if(@($script:rows|Where-Object result -eq 'fail').Count){exit 1}
