param(
  [Parameter(Mandatory = $true)][string]$App,
  [Parameter(Mandatory = $true)][string]$Out,
  [int]$TimeoutSeconds = 90
)

$ErrorActionPreference = "Stop"

$exe = Join-Path (Resolve-Path -LiteralPath $App).Path "Ardia.exe"
if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) { throw "'$App' has no Ardia.exe" }

Add-Type -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class PeekInput {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int Left, Top, Right, Bottom; }
  [StructLayout(LayoutKind.Sequential)] struct MOUSEINPUT { public int dx, dy; public uint mouseData, dwFlags, time; public IntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Sequential)] struct KEYBDINPUT { public ushort wVk, wScan; public uint dwFlags, time; public IntPtr dwExtraInfo; }
  [StructLayout(LayoutKind.Explicit)] struct INPUTUNION { [FieldOffset(0)] public MOUSEINPUT mi; [FieldOffset(0)] public KEYBDINPUT ki; }
  [StructLayout(LayoutKind.Sequential)] struct INPUT { public uint type; public INPUTUNION u; }
  delegate bool EnumProc(IntPtr hwnd, IntPtr lparam);

  [DllImport("user32.dll", SetLastError = true)] static extern uint SendInput(uint count, INPUT[] inputs, int size);
  [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc proc, IntPtr lparam);
  [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr parent, EnumProc proc, IntPtr lparam);
  [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr hwnd, StringBuilder name, int size);
  [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
  [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr hwnd, out RECT rect);
  [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr hwnd, uint flags);
  [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr hwnd);
  [DllImport("user32.dll")] static extern bool SetProcessDPIAware();

  public static void DpiAware() { SetProcessDPIAware(); }

  public static RECT PageRect(int pid) {
    var best = new RECT();
    long bestArea = 0;
    var found = IntPtr.Zero;
    EnumWindows((top, _) => {
      uint owner;
      GetWindowThreadProcessId(top, out owner);
      if (owner != pid || !IsWindowVisible(top)) return true;
      EnumChildWindows(top, (child, __) => {
        var name = new StringBuilder(64);
        GetClassNameW(child, name, name.Capacity);
        if (name.ToString() != "Chrome_RenderWidgetHostHWND" || !IsWindowVisible(child)) return true;
        RECT rect;
        GetWindowRect(child, out rect);
        long area = (long)(rect.Right - rect.Left) * (rect.Bottom - rect.Top);
        if (area > bestArea) { bestArea = area; best = rect; found = child; }
        return true;
      }, IntPtr.Zero);
      return true;
    }, IntPtr.Zero);
    if (found != IntPtr.Zero) SetForegroundWindow(GetAncestor(found, 3));
    return best;
  }

  static INPUT Key(ushort vk, bool up) {
    var input = new INPUT { type = 1 };
    input.u.ki = new KEYBDINPUT { wVk = vk, dwFlags = up ? 2u : 0u };
    return input;
  }

  static INPUT Button(bool up) {
    var input = new INPUT { type = 0 };
    input.u.mi = new MOUSEINPUT { dwFlags = up ? 4u : 2u };
    return input;
  }

  public static uint Click(int x, int y, ushort[] keys) {
    SetCursorPos(x, y);
    System.Threading.Thread.Sleep(60);
    var inputs = new List<INPUT>();
    foreach (var key in keys) inputs.Add(Key(key, false));
    inputs.Add(Button(false));
    inputs.Add(Button(true));
    for (int i = keys.Length - 1; i >= 0; i--) inputs.Add(Key(keys[i], true));
    uint sent = 0;
    foreach (var input in inputs) {
      sent += SendInput(1, new[] { input }, Marshal.SizeOf(typeof(INPUT)));
      System.Threading.Thread.Sleep(40);
    }
    return sent;
  }
}
"@

[PeekInput]::DpiAware()

New-Item -ItemType Directory -Force -Path $Out | Out-Null
$outRoot = (Resolve-Path -LiteralPath $Out).Path
$dataDir = Join-Path $outRoot "scratch-data"
New-Item -ItemType Directory -Force -Path $dataDir | Out-Null

$utf8 = New-Object System.Text.UTF8Encoding $false
$seedSession = [ordered]@{
  version = 2
  profiles = @{ default = @{ id = "default"; name = "Personal"; color = "#007AFF"; icon = $null; createdAt = 1 } }
  profileOrder = @("default")
  windows = @(
    @{
      id = "peek-w1"
      profileId = "default"
      incognito = $false
      sidebarOpen = $true
      frame = @(0, 0, 1000, 700)
      createdAt = 1
      tabIds = @()
      activeTabIds = @{}
    }
  )
  windowOrder = @("peek-w1")
  focusedWindowId = "peek-w1"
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
    restoreSession = $false
    warnBeforeQuitting = $false
    warnBeforeClosingWindow = $false
    warnBeforeClosingLastTab = $false
  }
} | ConvertTo-Json -Depth 10
[System.IO.File]::WriteAllText((Join-Path $dataDir "session.json"), $seedSession, $utf8)

$listener = New-Object System.Net.Sockets.TcpListener([System.Net.IPAddress]::Loopback, 0)
$listener.Start()
$httpPort = ([System.Net.IPEndPoint]$listener.LocalEndpoint).Port
$listener.Stop()
$base = "http://127.0.0.1:$httpPort"

$http = New-Object System.Net.HttpListener
$http.Prefixes.Add("$base/")
$http.Start()
$httpTask = $http.GetContextAsync()
$linksPage = "<!doctype html><html><head><title>Peek Links</title><style>html,body{margin:0;height:100%;background:#fff}a{display:block;height:50vh;background:#cde}</style></head><body><a href=`"/target`">target</a></body></html>"
$targetPage = "<!doctype html><html><head><title>Peek Target</title></head><body>target</body></html>"

function Pump-Http {
  while ($script:httpTask -and $script:httpTask.IsCompleted) {
    try {
      $ctx = $script:httpTask.GetAwaiter().GetResult()
      $page = if ($ctx.Request.Url.AbsolutePath -eq "/target") { $targetPage } else { $linksPage }
      $body = [System.Text.Encoding]::UTF8.GetBytes($page)
      $ctx.Response.StatusCode = 200
      $ctx.Response.ContentType = "text/html; charset=utf-8"
      $ctx.Response.ContentLength64 = $body.Length
      $ctx.Response.OutputStream.Write($body, 0, $body.Length)
      $ctx.Response.OutputStream.Close()
    } catch {}
    $script:httpTask = if ($script:http.IsListening) { $script:http.GetContextAsync() } else { $null }
  }
}

function Wait-Pumping([int]$milliseconds) {
  $until = (Get-Date).AddMilliseconds($milliseconds)
  while ((Get-Date) -lt $until) {
    Pump-Http
    Start-Sleep -Milliseconds 50
  }
}

function Find-ControlPipe([string]$dir, [string]$sid) {
  $pipesFile = Join-Path $dir "ardia.pipes"
  if (-not (Test-Path -LiteralPath $pipesFile -PathType Leaf)) { return $null }
  $slot = (Get-Content -LiteralPath $pipesFile -ErrorAction SilentlyContinue | Where-Object { $_.Trim().Length -eq 32 } | Select-Object -First 1)
  if (-not $slot) { return $null }
  $slot = $slot.Trim()
  $prefix = "\\.\pipe\ardia-control-$sid-"
  $suffix = "-$slot"
  $match = [System.IO.Directory]::GetFiles("\\.\pipe\") | Where-Object {
    $_.StartsWith($prefix, [System.StringComparison]::OrdinalIgnoreCase) -and $_.EndsWith($suffix, [System.StringComparison]::OrdinalIgnoreCase)
  } | Select-Object -First 1
  if (-not $match) { return $null }
  return $match.Substring("\\.\pipe\".Length)
}

$script:requestId = 0
function Invoke-Control([string]$method, [hashtable]$params) {
  $script:requestId += 1
  $req = [ordered]@{ id = $script:requestId; method = $method; params = $params } | ConvertTo-Json -Depth 10 -Compress
  $script:writer.WriteLine($req)
  $script:writer.Flush()
  $readTask = $script:reader.ReadLineAsync()
  $deadline = (Get-Date).AddSeconds(20)
  while (-not $readTask.IsCompleted) {
    Pump-Http
    if ((Get-Date) -gt $deadline) { throw "control pipe timed out waiting for reply to $method" }
    Start-Sleep -Milliseconds 50
  }
  $line = $readTask.GetAwaiter().GetResult()
  if (-not $line) { throw "control pipe closed while waiting for reply to $method" }
  $reply = $line | ConvertFrom-Json
  if ($reply.error) { throw "control method $method failed: $($reply.error.code) - $($reply.error.message)" }
  return $reply.result
}

function Find-Tab([string]$id) {
  return @(Invoke-Control "list_tabs" @{}) | Where-Object { $_.id -eq $id } | Select-Object -First 1
}

function Peek-Over([string]$tab) {
  return @(Invoke-Control "peek.list" @{}) | Where-Object { $_.source -eq $tab } | Select-Object -First 1
}

function Open-Links {
  $opened = Invoke-Control "new_tab" @{ url = "$base/links?n=$([guid]::NewGuid().ToString('N'))" }
  if (-not $opened.tab) { throw "new_tab returned no tab id" }
  $deadline = (Get-Date).AddSeconds(30)
  while ((Get-Date) -lt $deadline) {
    if ($script:proc.HasExited) { throw "Ardia.exe exited with code $($script:proc.ExitCode)" }
    $tab = Find-Tab $opened.tab
    if ($tab -and $tab.title -eq "Peek Links" -and -not $tab.loading) {
      Wait-Pumping 1200
      return $opened.tab
    }
    Wait-Pumping 150
  }
  throw "tab $($opened.tab) did not load the links page"
}

$keyCodes = @{ shift = [uint16]0x10; ctrl = [uint16]0x11; alt = [uint16]0x12 }

function Send-Click([string[]]$keys, [string]$where) {
  $rect = [PeekInput]::PageRect($script:proc.Id)
  $width = $rect.Right - $rect.Left
  $height = $rect.Bottom - $rect.Top
  if ($width -lt 100 -or $height -lt 100) { throw "no visible page to click (page rect $($rect.Left),$($rect.Top),$($rect.Right),$($rect.Bottom))" }
  $x = $rect.Left + [int]($width / 2)
  $y = if ($where -eq "link") { $rect.Top + [int]($height / 4) } else { $rect.Top + [int]($height * 0.85) }
  $codes = [uint16[]]@($keys | ForEach-Object { $keyCodes[$_] })
  $sent = [PeekInput]::Click($x, $y, $codes)
  $expected = 2 + 2 * $codes.Count
  if ($sent -ne $expected) { throw "SendInput sent $sent of $expected events" }
}

function Run-Case([string]$modifier, [string[]]$keys, [string]$expect) {
  $label = "peek=$modifier, $(if ($keys.Count) { $keys -join '+' } else { 'plain' }) click"
  Invoke-Control "settings.set" @{ values = @{ peekModifier = $modifier } } | Out-Null
  $tab = Open-Links
  Send-Click @() "blank"
  Wait-Pumping 400
  Send-Click $keys "link"
  $deadline = (Get-Date).AddSeconds($(if ($expect -eq "peek" -or $expect -eq "navigate") { 10 } else { 4 }))
  $peek = $null
  $page = $null
  while ((Get-Date) -lt $deadline) {
    $peek = Peek-Over $tab
    $page = Find-Tab $tab
    if ($expect -eq "peek" -and $peek) { break }
    if ($expect -eq "navigate" -and $page -and $page.url -like "*/target") { break }
    Wait-Pumping 200
  }
  $peek = Peek-Over $tab
  $page = Find-Tab $tab
  $shown = "peek=$(if ($peek) { $peek.url } else { 'none' }), tab url=$(if ($page) { $page.url } else { 'gone' })"
  switch ($expect) {
    "peek" {
      if (-not $peek -or $peek.url -notlike "*/target") { throw "$label opened no peek of /target ($shown)" }
      if ($page.url -like "*/target") { throw "$label navigated the page as well as peeking ($shown)" }
    }
    "navigate" {
      if ($peek) { throw "$label opened a peek ($shown)" }
      if (-not $page -or $page.url -notlike "*/target") { throw "$label did not follow the link, so the click never landed ($shown)" }
    }
    "none" {
      if ($peek) { throw "$label opened a peek ($shown)" }
    }
  }
  $script:results.Add("PASS  $label -> $expect ($shown)")
  if ($peek) { Invoke-Control "peek.close" @{ tab = $tab } | Out-Null }
  if (Find-Tab $tab) { Invoke-Control "close_tab" @{ tab = $tab } | Out-Null }
  Wait-Pumping 300
}

$sid = [System.Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$stdoutPath = Join-Path $outRoot "stdout.log"
$stderrPath = Join-Path $outRoot "stderr.log"

$psi = New-Object System.Diagnostics.ProcessStartInfo
$psi.FileName = $exe
$psi.Arguments = "--no-onboarding"
$psi.WorkingDirectory = Split-Path -Parent $exe
$psi.UseShellExecute = $false
$psi.RedirectStandardOutput = $true
$psi.RedirectStandardError = $true
$psi.EnvironmentVariables["ARDIA_DATA_DIR"] = $dataDir
$psi.EnvironmentVariables["RUST_LOG"] = "info,ardia_app=debug"
$psi.EnvironmentVariables.Remove("ARDIA_BACKGROUND")
$psi.EnvironmentVariables.Remove("ARDIA_TEST_INPUT")

$proc = New-Object System.Diagnostics.Process
$proc.StartInfo = $psi
if (-not $proc.Start()) { throw "could not start $exe" }
$stdoutTask = $proc.StandardOutput.ReadToEndAsync()
$stderrTask = $proc.StandardError.ReadToEndAsync()

$results = [System.Collections.Generic.List[string]]::new()
$pipe = $null
$writer = $null
$reader = $null

try {
  $deadline = (Get-Date).AddSeconds($TimeoutSeconds)
  $pipeName = $null
  while ((Get-Date) -lt $deadline) {
    Pump-Http
    if ($proc.HasExited) { throw "Ardia.exe exited early with code $($proc.ExitCode)" }
    $pipeName = Find-ControlPipe $dataDir $sid
    if ($pipeName) { break }
    Start-Sleep -Milliseconds 250
  }
  if (-not $pipeName) { throw "Ardia.exe did not expose a control pipe within $TimeoutSeconds s" }

  $pipe = New-Object System.IO.Pipes.NamedPipeClientStream(".", $pipeName, [System.IO.Pipes.PipeDirection]::InOut, [System.IO.Pipes.PipeOptions]::Asynchronous)
  $pipe.Connect(10000)
  $writer = New-Object System.IO.StreamWriter($pipe, $utf8, 4096, $true)
  $writer.NewLine = "`n"
  $reader = New-Object System.IO.StreamReader($pipe, $utf8, $false, 4096, $true)

  $hello = Invoke-Control "hello" @{ protocol = 4 }
  if ($hello.app -ne "Ardia") { throw "hello returned app='$($hello.app)'" }
  $statusDeadline = (Get-Date).AddSeconds(30)
  $status = $null
  while ((Get-Date) -lt $statusDeadline) {
    $status = Invoke-Control "status" @{}
    if ($status.started -and $status.windows -ge 1) { break }
    Wait-Pumping 250
  }
  if (-not $status.started) { throw "status did not report a started window" }

  Run-Case "shift" @() "navigate"
  Run-Case "shift" @("shift") "peek"
  Run-Case "shift" @("ctrl") "none"
  Run-Case "alt" @("alt") "peek"
  Run-Case "alt" @() "navigate"
  Run-Case "off" @() "navigate"
  Run-Case "off" @("ctrl") "none"
  Run-Case "off" @("alt") "none"
  Run-Case "off" @("shift") "none"

  Invoke-Control "quit" @{} | Out-Null
  $exitDeadline = (Get-Date).AddSeconds(30)
  while (-not $proc.HasExited -and (Get-Date) -lt $exitDeadline) { Wait-Pumping 200 }
} catch {
  $results.Add("FAIL  $($_.Exception.Message)")
  throw
} finally {
  if ($writer) { try { $writer.Dispose() } catch {} }
  if ($reader) { try { $reader.Dispose() } catch {} }
  if ($pipe) { try { $pipe.Dispose() } catch {} }
  if ($http -and $http.IsListening) { try { $http.Stop(); $http.Close() } catch {} }
  if ($proc -and -not $proc.HasExited) {
    try { $proc.Kill($true) } catch {}
    try { $proc.WaitForExit(5000) | Out-Null } catch {}
  }
  try {
    if ($stdoutTask.Wait(3000)) { [System.IO.File]::WriteAllText($stdoutPath, $stdoutTask.Result, $utf8) }
    if ($stderrTask.Wait(3000)) { [System.IO.File]::WriteAllText($stderrPath, $stderrTask.Result, $utf8) }
  } catch {}
  $summary = @("### Windows GPUI Peek clicks", '```') + $results + @('```')
  [System.IO.File]::WriteAllText((Join-Path $outRoot "peek-clicks.md"), ($summary -join "`n") + "`n", $utf8)
  foreach ($line in $results) { Write-Host $line }
  foreach ($log in @($stderrPath, (Join-Path $dataDir "logs\launch.log"))) {
    if (Test-Path -LiteralPath $log -PathType Leaf) {
      $peekLines = @(Get-Content -LiteralPath $log | Where-Object { $_ -match "peek" } | Select-Object -Last 40)
      if ($peekLines.Count) {
        Write-Host "--- peek lines in $(Split-Path -Leaf $log) ---"
        $peekLines | ForEach-Object { Write-Host $_ }
      }
    }
  }
}
