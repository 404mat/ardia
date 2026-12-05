param([int]$AppPid,[string]$Action='dump',[string]$Node='',[string]$Out='',[int]$X=0,[int]$Y=0,[string]$Key='')
$ErrorActionPreference='Stop'
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -AssemblyName System.Drawing
if($Action -eq 'shot') {
 Add-Type -AssemblyName System.Windows.Forms
 $r=[Windows.Forms.SystemInformation]::VirtualScreen
 $b=[Drawing.Bitmap]::new($r.Width,$r.Height)
 $g=[Drawing.Graphics]::FromImage($b)
 $g.CopyFromScreen($r.Left,$r.Top,0,0,$b.Size)
 $b.Save($Out,[Drawing.Imaging.ImageFormat]::Png)
 $g.Dispose();$b.Dispose();exit
}
$c=[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ProcessIdProperty,$AppPid)
$roots=[Windows.Automation.AutomationElement]::RootElement.FindAll([Windows.Automation.TreeScope]::Children,$c)
if($Action -in @('click','clickscreen','key','close')) {
 Add-Type -TypeDefinition 'using System; using System.Runtime.InteropServices; public static class FeaturePointer { [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h,int m,IntPtr w,IntPtr l); [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow(); [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window); [DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y); [DllImport("user32.dll")] public static extern void mouse_event(uint flags,uint x,uint y,uint data,UIntPtr extra); [DllImport("user32.dll")] public static extern void keybd_event(byte key,byte scan,uint flags,UIntPtr extra); }'
 if(-not $env:ARDIA_FEATURE_PRIVATE_DESKTOP){throw 'Native input requires the private test desktop'}
 $target=@(foreach($root in $roots){$root.FindAll([Windows.Automation.TreeScope]::Subtree,[Windows.Automation.Condition]::TrueCondition) | Where-Object {$_.Current.Name -eq $Node -and $_.Current.ControlType -eq [Windows.Automation.ControlType]::Window -and $_.Current.NativeWindowHandle -ne 0}})
 if($target.Count -ne 1){throw 'Expected one native utility window'}
 $h=[IntPtr]$target[0].Current.NativeWindowHandle
 if($Action -eq 'close'){
  [void][FeaturePointer]::PostMessage($h,0x10,[IntPtr]::Zero,[IntPtr]::Zero)
  exit
 }
 if($Action -eq 'key'){
  $codes=@{escape=27;tab=9;space=32;enter=13;f6=117}
  if([FeaturePointer]::GetForegroundWindow() -ne $h){
   [void][FeaturePointer]::SetForegroundWindow($h)
   if([FeaturePointer]::GetForegroundWindow() -ne $h){throw 'Private native keyboard owner could not become foreground'}
  }
  if($Key -eq 'ctrl-shift-q'){
   if([FeaturePointer]::GetForegroundWindow() -ne $h){throw 'Physical chord owner is not foreground'}
   foreach($k in @(17,16,81)){[FeaturePointer]::keybd_event([byte]$k,0,0,[UIntPtr]::Zero)}
   foreach($k in @(81,16,17)){[FeaturePointer]::keybd_event([byte]$k,0,2,[UIntPtr]::Zero)}
   exit
  }
  if(-not $codes.ContainsKey($Key)){throw 'Unsupported ordinary utility key'}
  if([FeaturePointer]::GetForegroundWindow() -ne $h){throw 'Native keyboard owner is not foreground'}
  [FeaturePointer]::keybd_event([byte]$codes[$Key],0,0,[UIntPtr]::Zero)
  [FeaturePointer]::keybd_event([byte]$codes[$Key],0,2,[UIntPtr]::Zero)
  exit
 }
 if($Action -eq 'clickscreen'){
  $r=$target[0].Current.BoundingRectangle
  [void][FeaturePointer]::SetCursorPos([int]($r.X+$X),[int]($r.Y+$Y))
  [FeaturePointer]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
  [FeaturePointer]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
  exit
 }
 $point=[IntPtr](($Y -shl 16) -bor $X)
 [void][FeaturePointer]::PostMessage($h,0x200,[IntPtr]::Zero,$point)
 [void][FeaturePointer]::PostMessage($h,0x201,[IntPtr]1,$point)
 [void][FeaturePointer]::PostMessage($h,0x202,[IntPtr]::Zero,$point)
 exit
}
$rows=[Collections.Generic.List[object]]::new()
foreach($root in $roots) {
 $items=$root.FindAll([Windows.Automation.TreeScope]::Subtree,[Windows.Automation.Condition]::TrueCondition)
 foreach($e in $items) {
  $id=$e.GetRuntimeId() -join '.'
  if($Action -eq 'act' -and $id -eq $Node) {
   $p=$null
   foreach($kind in @([Windows.Automation.InvokePattern]::Pattern,[Windows.Automation.SelectionItemPattern]::Pattern,[Windows.Automation.TogglePattern]::Pattern)) {
    if($e.TryGetCurrentPattern($kind,[ref]$p)) {
     if($p -is [Windows.Automation.InvokePattern]){$p.Invoke()}
     elseif($p -is [Windows.Automation.SelectionItemPattern]){$p.Select()}
     else{$p.Toggle()}
     Write-Output '{"acted":true}';exit
    }
   }
   throw "UI node has no ordinary action: $($e.Current.Name)"
  }
  $toggle=$null;$checked=$null
  if($e.TryGetCurrentPattern([Windows.Automation.TogglePattern]::Pattern,[ref]$toggle)){$checked=$toggle.Current.ToggleState -eq [Windows.Automation.ToggleState]::On}
  $parent=[Windows.Automation.TreeWalker]::ControlViewWalker.GetParent($e)
  $r=$e.Current.BoundingRectangle
  $rows.Add(@{id=$id;parent=if($parent){$parent.GetRuntimeId() -join '.'}else{''};name=$e.Current.Name;role=$e.Current.ControlType.ProgrammaticName;enabled=$e.Current.IsEnabled;checked=$checked;focused=$e.Current.HasKeyboardFocus;bounds=@($r.X,$r.Y,$r.Width,$r.Height);window=$root.Current.Name})
 }
}
if($Action -eq 'act'){throw 'UI node disappeared'}
ConvertTo-Json -Depth 8 -InputObject @($rows.ToArray()) -Compress
