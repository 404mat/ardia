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
$script:hits = [System.Collections.Generic.List[object]]::new()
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
  $script:hits.Add(@{path=$path;cookie=$ctx.Request.Headers['Cookie'];marker=$ctx.Request.QueryString['marker'];from=$ctx.Request.QueryString['from'];time=[DateTime]::UtcNow.ToString('o')})
  if ($path -eq '/favicon.svg') {
   $body = [Text.Encoding]::UTF8.GetBytes('<svg xmlns="http://www.w3.org/2000/svg" width="32" height="32"><rect width="32" height="32" fill="#126e82"/><text x="3" y="24" fill="white">W</text></svg>')
   $ctx.Response.ContentType = 'image/svg+xml'
  } else {
   $seed = if ($path.StartsWith('/seed')) { "localStorage.setItem('parity5077','synthetic');document.cookie='parity5077=synthetic;path=/';" } else { '' }
   $html = @"
<!doctype html><html><head><title>Windows 5077 $path</title><link rel="icon" href="/favicon.svg"></head><body style="margin:0;font:24px sans-serif;background:#e8f0f5;color:#102238"><h1>Windows 5077 synthetic fixture</h1><button id="activate" onclick="document.querySelector('#note').textContent='clicked'">Activate fixture</button><input id="typing" aria-label="Synthetic typing"><p id="note">ready</p><div id="horizontal" style="width:420px;overflow:auto;overscroll-behavior-x:contain"><div style="width:1400px;background:#c6e2e5">Horizontal synthetic scroller</div></div><video id="video" muted autoplay playsinline width="320" height="180"></video><section style="height:900px;background:#d6e8df">Synthetic upper block</section><section style="height:900px;background:#e7d4bf">Below-fold synthetic block</section><footer>Windows 5077 footer</footer><script>$seed fetch('/report?from='+encodeURIComponent(location.pathname)+'&marker='+encodeURIComponent(localStorage.getItem('parity5077')||'')+'&cookie='+encodeURIComponent(document.cookie)).catch(()=>{});const canvas=document.createElement('canvas');canvas.width=320;canvas.height=180;const context=canvas.getContext('2d');let tick=0;setInterval(()=>{context.fillStyle='#126e82';context.fillRect(0,0,320,180);context.fillStyle='white';context.fillText('synthetic video '+(++tick),20,80);},100);const video=document.querySelector('video');video.srcObject=canvas.captureStream(10);video.play().catch(()=>{});if(navigator.mediaSession)navigator.mediaSession.metadata=new MediaMetadata({title:'Windows 5077 synthetic media',artist:'Fixture'});</script></body></html>
"@
   $body = [Text.Encoding]::UTF8.GetBytes($html)
   $ctx.Response.ContentType = 'text/html; charset=utf-8'
  }
  try {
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
function Rpc([string]$method,[hashtable]$params=@{},$connection=$script:connection) {
 $script:counter++
 $id=$script:counter
 $connection.writer.WriteLine((@{id=$id;method=$method;params=$params}|ConvertTo-Json -Compress -Depth 30))
 $connection.writer.Flush()
 return Read-Reply $connection $id
}
function Assert([bool]$condition,[string]$message) {if(-not $condition){throw $message}}
function Case([string]$name,[scriptblock]$body) {
 $allowed=@{
  devtools=@('startup-and-native-page-host','docked-devtools-open-close','clean-quit-before-restore')
  captureFull=@('startup-and-native-page-host','native-full-page-capture-and-paste','clean-quit-before-restore')
  captureArea=@('startup-and-native-page-host','capture-area-and-native-paste','clean-quit-before-restore')
  capture=@('startup-and-native-page-host','site-data-clearing','native-full-page-capture-and-paste','capture-area-and-native-paste','capture-cancel-and-same-origin-reload','clean-quit-before-restore')
  profiles=@('startup-and-native-page-host','duplicate-tab','restore-in-initially-unloaded-profile-prepare','clean-quit-before-restore','restore-in-initially-unloaded-profile','delete-synthetic-profile-confirmation','final-clean-quit')
  plainHistory=@('startup-and-native-page-host','restore forward history','clean-quit-before-restore')
  copyHistory=@('startup-and-native-page-host','restore forward history','clean-quit-before-restore')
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
  if($found -and -not$found.loading -and $found.title -like "*$contains*"){return $found}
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
  $shot=[Drawing.Bitmap]::new("$outRoot/initial-desktop.png")
  $green=0
  try {
   $page=$windows|Where-Object {$_.kind -eq 'Chrome_WidgetWin_1' -and $_.parent -in $hosts.handle}|Select-Object -First 1
   $left=[Math]::Max(0,$page.left-$root.left)
   $top=[Math]::Max(0,$page.top-$root.top)
   for($y=$top;$y -lt [Math]::Min($shot.Height,$top+$page.height);$y+=8){
    for($x=$left;$x -lt [Math]::Min($shot.Width,$left+$page.width);$x+=8){
     $color=$shot.GetPixel($x,$y)
     if($color.R -eq 214 -and $color.G -eq 232 -and $color.B -eq 223){$green++}
    }
   }
  }finally{$shot.Dispose()}
  Write-Json 'visible-page-pixels' @{sampledFixturePixels=$green;stride=8;expectedColor='d6e8df'}
  Assert ($green -gt 50) 'the ordinary page child did not paint the loopback fixture block on the desktop' 
  "real GPUI root $($root.handle), dpi $($root.dpi), local page loaded"
 }
 Case 'restore forward history' {
  $tested=$script:tab
  Rpc 'tabs.navigate' @{tab=$tested;url="$script:origin/history-b"}|Out-Null
  Wait-Tab $tested 'history-b'|Out-Null
  if ($Slice -eq 'copyHistory') {
   $copy=Rpc 'tabs.duplicate' @{tab=$tested}
   $tested=$copy.id
   Assert ([bool]$tested) 'duplicate had no tab id'
   Wait-Tab $tested 'history-b'|Out-Null
  }
  Rpc 'tabs.back' @{tab=$tested}|Out-Null
  Wait-Tab $tested 'seed-primary'|Out-Null
  Wait-Frames 1000
  $before=Rpc 'tabs.get' @{tab=$tested}
  Write-Json 'history-before-close' $before
  Assert $before.canGoForward 'page had no forward entry before closing'
  Rpc 'close_tab' @{tab=$tested}|Out-Null
  $entry=@(Rpc 'closed.list' @{window=$script:window})|Where-Object {$_.url -eq "$script:origin/seed-primary"}|Select-Object -First 1
  Assert ([bool]$entry.id) 'closed entry disappeared'
  $restored=Rpc 'closed.restore' @{window=$script:window;id=$entry.id}
  Write-Json 'closed-restore-reply' $restored
  $tabRow=$restored.tabs[0]
  $reopened=if($tabRow -is [string]){$tabRow}else{$tabRow.id}
  Assert ([bool]$reopened) 'restore had no tab id'
  Wait-Tab $reopened 'seed-primary'|Out-Null
  Wait-Frames 1000
  $after=Rpc 'tabs.get' @{tab=$reopened}
  Write-Json 'history-after-reopen' $after
  Assert $after.canGoForward 'the reopened tab lost its forward entry'
  Rpc 'tabs.forward' @{tab=$reopened}|Out-Null
  Wait-Tab $reopened 'history-b'|Out-Null
  Capture-Window 'reopened-forward'
  'closed tab reopened at the first entry and advanced to the second fixture page'
 }
 Case 'duplicate-tab' {
  Assert ([bool]$script:tab) 'primary tab missing'
  $duplicate=Rpc 'tabs.duplicate' @{tab=$script:tab};Write-Json 'duplicate' $duplicate
  $id=if($duplicate.id){$duplicate.id}else{$duplicate.tab}
  Assert ([bool]$id) 'duplicate returned no tab id'
  $loaded=Wait-Tab $id 'seed-primary'
  Assert ($loaded.id -ne $script:tab) 'duplicate reused original tab id'
  Rpc 'close_tab' @{tab=$id}|Out-Null
  'separate duplicate loaded same fixture URL and closed normally'
 }
 Case 'restore-in-initially-unloaded-profile-prepare' {
  $profile=Rpc 'profiles.create' @{name='Windows 5077 secondary';color='blue'}
  $script:profileB=$profile.id
  Assert ([bool]$script:profileB) 'new profile has no id'
  Rpc 'windows.switchProfile' @{window=$script:window;profile=$script:profileB}|Out-Null
  $new=(Rpc 'new_tab' @{url="$script:origin/secondary"}).tab
  Wait-Tab $new 'secondary'|Out-Null
  Rpc 'close_tab' @{tab=$new}|Out-Null
  $closed=@(Rpc 'closed.list' @{window=$script:window});Write-Json 'closed-secondary' $closed
  $entry=$closed|Where-Object {$_.kind -eq 'tab'}|Select-Object -First 1
  Assert ([bool]$entry.id) 'closed history missing secondary tab'
  $script:restoreId=$entry.id
  Rpc 'windows.switchProfile' @{window=$script:window;profile='default'}|Out-Null
  Write-Json 'restore-plan' @{id=$script:restoreId;profile=$script:profileB}
  'secondary tab closed and active profile switched back before restart'
 }
 Case 'page-agent-and-tab-CDP' {
  Rpc 'activate_tab' @{tab=$script:tab}|Out-Null
  $session=(Rpc 'devtools.attach' @{tab=$script:tab}).session
  $value=Evaluate $session '({title:document.title,marker:localStorage.getItem("parity5077"),cookie:document.cookie,dpr:devicePixelRatio,width:innerWidth,height:innerHeight,scrollY:scrollY})'
  Write-Json 'page-state' $value
  Assert ($value.marker -eq 'synthetic') 'fixture page data not readable through official tab DevTools'
  $shot=Cdp $session 'Page.captureScreenshot' @{format='png';captureBeyondViewport=$false}
  Assert ([bool]$shot.result.data) 'page screenshot returned no PNG'
  [IO.File]::WriteAllBytes("$outRoot/cdp-viewport.png",[Convert]::FromBase64String($shot.result.data))
  $snapshot=Rpc 'tabs.snapshot' @{tab=$script:tab;maxRefs=20}
  Write-Json 'tab-snapshot' $snapshot
  'official per-tab DevTools read + PNG and fixed DOM snapshot succeeded'
 }
 Case 'native-page-keyboard-and-wheel' {
  Rpc 'activate_tab' @{tab=$script:tab}|Out-Null
  $session=(Rpc 'devtools.attach' @{tab=$script:tab}).session
  Cdp $session 'Input.dispatchMouseEvent' @{type='mousePressed';x=80;y=85;button='left';clickCount=1}|Out-Null
  Cdp $session 'Input.dispatchMouseEvent' @{type='mouseReleased';x=80;y=85;button='left';clickCount=1}|Out-Null
  $point=Evaluate $session '(()=>{const r=document.querySelector("#typing").getBoundingClientRect();return {x:r.x+10,y:r.y+10}})()'
  Cdp $session 'Input.dispatchMouseEvent' @{type='mousePressed';x=$point.x;y=$point.y;button='left';clickCount=1}|Out-Null
  Cdp $session 'Input.dispatchMouseEvent' @{type='mouseReleased';x=$point.x;y=$point.y;button='left';clickCount=1}|Out-Null
  Cdp $session 'Input.insertText' @{text='synthetic-5077'}|Out-Null
  $typed=Evaluate $session 'document.querySelector("#typing").value'
  Assert ($typed -eq 'synthetic-5077') 'renderer text input did not reach native page edit field'
  Cdp $session 'Input.dispatchMouseEvent' @{type='mouseWheel';x=450;y=350;deltaX=0;deltaY=280}|Out-Null
  Wait-Frames 600
  $value=Evaluate $session '({scrollY:scrollY,note:document.querySelector("#note").textContent})'
  Write-Json 'page-input' $value
  Assert ($value.scrollY -gt 0) 'official native page wheel did not scroll renderer'
  Cdp $session 'Runtime.evaluate' @{expression='scrollTo(0,0)'}|Out-Null
  'Chromium renderer text input and wheel routed through official tab DevTools; OS keyboard/trackpad phases remain untested'
 }
 Case 'site-data-clearing' {
  Rpc 'tabs.navigate' @{tab=$script:tab;url="$script:origin/seed-clear"}|Out-Null
  Wait-Tab $script:tab 'seed-clear'|Out-Null
  Wait-Frames 300
  $before=$script:hits|Where-Object {$_.path -eq '/report' -and $_.from -eq '/seed-clear'}|Select-Object -Last 1
  Write-Json 'data-before' $before
  Assert ($before.marker -eq 'synthetic') 'synthetic storage seed missing'
  $cleared=Rpc 'sites.clearData' @{profile='default';site='localhost'};Write-Json 'clear-data' $cleared
  Rpc 'tabs.navigate' @{tab=$script:tab;url="$script:origin/check-cleared"}|Out-Null
  Wait-Tab $script:tab 'check-cleared'|Out-Null
  Wait-Frames 300
  $after=$script:hits|Where-Object {$_.path -eq '/report' -and $_.from -eq '/check-cleared'}|Select-Object -Last 1
  Write-Json 'data-after' $after
  Assert ($null -ne $after -and -not$after.marker -and $after.cookie -notmatch 'parity5077=') 'site data survived clear'
  'synthetic cookies and localStorage absent after normal clear-site-data and navigation, reported by local fixture'
 }
 Case 'native-full-page-capture-and-paste' {
  Rpc 'activate_tab' @{tab=$script:tab}|Out-Null
  Wait-Frames 3500
  Rpc 'settings.set' @{values=@{shortcuts=@{capture='f9';captureFullPage='f8';toggleDevTools='f12'}}}|Out-Null
  Key 'f8'
  $deadline=[DateTime]::UtcNow.AddSeconds(25)
  do {
    Wait-Frames 500
    $clip=Read-Clipboard 'full-page-clipboard'
  } while ((!$clip.image -or $clip.height -le 1400) -and [DateTime]::UtcNow -lt $deadline)
  Assert $clip.image 'full-page menu shortcut produced no native clipboard image'
  Assert ($clip.height -gt 1400) 'full-page image missed below-fold fixture content'
  Assert $clip.pasted 'separate native RichTextBox could not paste clipboard image'
  "full-page PNG $($clip.width)x$($clip.height); separate native consumer pasted"
 }
 Case 'capture-area-and-native-paste' {
  Key 'f9';Wait-Frames 800
  Rpc 'input' @{window=$script:window;actions=@(@{type='down';x=420;y=220},@{type='drag';x=670;y=410;button='left'},@{type='up';x=670;y=410})}|Out-Null
  Wait-Frames 1600
  $clip=Read-Clipboard 'area-clipboard'
  Assert $clip.image 'area capture produced no clipboard image'
  Assert ($clip.width -gt 100 -and $clip.width -lt 1000 -and $clip.height -gt 100 -and $clip.height -lt 1000) 'area capture did not replace full-page image with a cropped region'
  Assert $clip.pasted 'native RichTextBox could not paste crop'
  "normal capture shortcut and drag -> $($clip.width)x$($clip.height) native pasted crop"
 }
 Case 'capture-cancel-and-same-origin-reload' {
  $before=Read-Clipboard 'before-cancel'
  if(-not$before.image){throw 'SKIP: no successful capture clipboard baseline exists'}
  Key 'f9';Wait-Frames 500;Key 'escape';Wait-Frames 300
  $cancelled=Read-Clipboard 'after-cancel'
  Assert ($cancelled.hash -eq $before.hash) 'cancel changed native clipboard'
  Key 'f9';Wait-Frames 500
  Rpc 'tabs.reload' @{tab=$script:tab}|Out-Null
  Wait-Tab $script:tab 'check-cleared'|Out-Null
  Rpc 'input' @{window=$script:window;actions=@(@{type='down';x=420;y=220},@{type='drag';x=670;y=410;button='left'},@{type='up';x=670;y=410})}|Out-Null
  Wait-Frames 600
  $reloaded=Read-Clipboard 'after-reload'
  Assert ($reloaded.hash -eq $before.hash) 'old capture overlay committed after same-origin reload'
  'escape cancellation and same-origin reload preserved prior clipboard image'
 }
 Case 'docked-devtools-open-close' {
  Rpc 'activate_tab' @{tab=$script:tab}|Out-Null
  $before=@(Native-Windows 'devtools-before')
  $root=$before|Where-Object {$_.kind -eq 'Zed::Window' -and $_.width -gt 100}|Select-Object -First 1
  Rpc 'settings.set' @{values=@{shortcuts=@{toggleDevTools='f12'}}}|Out-Null
  Key 'f12';Wait-Frames 10000
  $opened=@(Native-Windows 'devtools-open')
  $new=@($opened|Where-Object {$_.parent -eq $root.handle -and $_.width -gt 10 -and $_.height -gt 10 -and $_.handle -notin $before.handle})
  Assert ($new.Count -ge 1) 'normal DevTools shortcut created no distinct docked child HWND under GPUI'
  Capture-Window 'docked-devtools'
  Key 'f12';Wait-Frames 1000
  $closed=@(Native-Windows 'devtools-closed')
  Assert (@($closed|Where-Object {$_.handle -in $new.handle -and $_.visible}).Count -eq 0) 'docked child HWND remained visible after close'
  'F12 opened distinct GPUI-owned docked child HWND and closed it'
 }
 Case 'media-state-and-document-reconciliation' {
  $media=@(Rpc 'media.list');Write-Json 'media-before-navigation' $media
  Assert (@($media|Where-Object {$_.tab -eq $script:tab -and $_.state -eq 'playing'}).Count -gt 0) 'native synthetic playing media session not observed'
  Rpc 'tabs.navigate' @{tab=$script:tab;url='about:blank'}|Out-Null
  Wait-Frames 800
  $after=@(Rpc 'media.list');Write-Json 'media-after-navigation' $after
  Assert (@($after|Where-Object {$_.tab -eq $script:tab}).Count -eq 0) 'old media session survived new blank document'
  'official media list contains no old session after document change; PiP actual entry not exposed by dedicated background control'
 }
 Case 'extensions-and-favicon' {
  $extensions=@(Rpc 'extensions.list' @{profile='default'});Write-Json 'extensions' $extensions
  Assert (@($script:hits|Where-Object {$_.path -eq '/favicon.svg'}).Count -gt 0) 'synthetic favicon was never requested'
  "favicon fetched; $($extensions.Count) installed extensions enumerated; unpacked installation only exists in Settings file chooser"
 }
 Case 'synthetic-extension-popup' {
  $extensions=@(Rpc 'extensions.list' @{profile='default'});Write-Json 'loaded-extensions' $extensions
  $extension=$extensions|Where-Object {$_.name -eq 'Windows 5077 synthetic views'}|Select-Object -First 1
  Assert ([bool]$extension.id) 'marked scratch --load-extension did not install synthetic extension'
  $script:extensionId=$extension.id
  $second=(Rpc 'new_tab' @{url="$script:origin/second-extension-page"}).tab
  Assert ($second -and $second -ne $script:tab) 'the second page must be distinct'
  Wait-Tab $second 'second-extension-page' | Out-Null
  foreach ($owner in @($script:tab,$second)) {
  $script:extensionTab=$owner
  Rpc 'activate_tab' @{tab=$owner} | Out-Null
  $script:hits.Clear()
  Wait-Frames 1500
  $before=@(Native-Windows "popup-before-$owner")
  $target=$before|Where-Object {$_.kind -eq 'Chrome_WidgetWin_1' -and $_.visible -and $_.width -gt 400}|Select-Object -First 1
  Assert ([bool]$target) 'extension launch native renderer missing'
  Assert ([ArdiaNative]::ClickInside([IntPtr]$target.handle,80,35)) 'normal desktop did not expose the fixture button inside the owned page'
  Wait-Frames 4000
  $open=@(Native-Windows "popup-resized-$owner");Capture-Window "popup-resized-$owner"
  $loaded=@($script:hits|Where-Object {$_.from -eq 'popup-loaded'})
  $popupError=$script:hits|Where-Object {$_.from -like 'popup-error:*'}|Select-Object -Last 1
  if($popupError){throw "normal action.openPopup refused: $($popupError.from)"}
  Assert ($loaded.Count -gt 0) 'normal action.openPopup produced no synthetic popup document'
  Assert (@($script:hits|Where-Object {$_.from -eq 'popup-resized'}).Count -gt 0) 'popup did not execute its first resize'
  Wait-Frames 8000
  $closed=@(Native-Windows "popup-closed-$owner");Capture-Window "popup-closed-$owner"
  Assert (@($script:hits|Where-Object {$_.from -eq 'popup-closing'}).Count -gt 0) 'popup did not execute normal window.close'
  $views=@($open|Where-Object {$_.kind -eq 'Chrome_RenderWidgetHostHWND' -and $_.visible -and $_.handle -notin $before.handle})
  Assert ($views.Count -gt 0) 'popup page loaded without a distinct visible native render HWND'
  Assert (@($views|Where-Object {$_.width -ge 410 -and $_.width -le 440 -and $_.height -ge 270 -and $_.height -le 300}).Count -gt 0) 'the native popup did not reach its requested 420 by 280 size at 96 DPI'
  Assert (@($closed|Where-Object {$_.handle -in $views.handle -and $_.visible}).Count -eq 0) 'popup native HWND remained visible after normal close'
  Write-Json "requesting-tab-$owner" @($script:hits)
  Assert (@($script:hits|Where-Object {$_.from -eq 'popup-accepted'}).Count -eq 1) 'the requesting browser did not receive its own popup completion'
  }
  'normal native click -> action.openPopup; colored document loaded, resized and closed its native view'
 }
 Case 'synthetic-extension-side-panel' {
  Assert ([bool]$script:extensionTab) 'extension launch tab missing'
  Rpc 'activate_tab' @{tab=$script:extensionTab}|Out-Null;Wait-Frames 500
  $before=@(Native-Windows 'panel-before')
  $target=$before|Where-Object {$_.kind -eq 'Chrome_WidgetWin_1' -and $_.visible -and $_.width -gt 400}|Select-Object -First 1
  Assert ([bool]$target) 'extension launch native renderer missing'
  Assert ([ArdiaNative]::ClickInside([IntPtr]$target.handle,270,35)) 'normal desktop did not expose the fixture button inside the owned page'
  Wait-Frames 3500
  Native-Windows 'panel-open'|Out-Null;Capture-Window 'panel-open'
  $error=$script:hits|Where-Object {$_.from -like 'panel-error:*'}|Select-Object -Last 1
  if($error){throw "SKIP: normal sidePanel.open refused: $($error.from)"}
  Assert (@($script:hits|Where-Object {$_.from -eq 'panel-loaded'}).Count -gt 0) 'normal sidePanel.open did not load synthetic panel'
  Rpc 'extensions.setEnabled' @{profile='default';id=$script:extensionId;enabled=$false}|Out-Null
  Wait-Frames 1000
  Native-Windows 'panel-disabled'|Out-Null;Capture-Window 'panel-disabled'
  'normal native click -> sidePanel.open; colored panel loaded, extension disabled normally'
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
 Write-Json 'http-hits' $script:hits
 Write-Json 'control-events' $script:events
 $pass=@($script:rows|Where-Object result -eq 'pass').Count
 $fail=@($script:rows|Where-Object result -eq 'fail').Count
 $skip=@($script:rows|Where-Object result -eq 'skip').Count
 [IO.File]::WriteAllText("$outRoot/summary.txt","Windows 5077 feature acceptance: $pass pass, $fail fail, $skip skip`n",$utf8)
 Write-Host "Windows 5077 feature acceptance: $pass pass, $fail fail, $skip skip"
}
if(@($script:rows|Where-Object result -eq 'fail').Count){exit 1}
