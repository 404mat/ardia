param([int]$AppPid,[string]$Action='dump',[string]$Node='',[string]$Out='')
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
  $parent=[Windows.Automation.TreeWalker]::ControlViewWalker.GetParent($e)
  $rows.Add(@{id=$id;parent=if($parent){$parent.GetRuntimeId() -join '.'}else{''};name=$e.Current.Name;role=$e.Current.ControlType.ProgrammaticName;enabled=$e.Current.IsEnabled;window=$root.Current.Name})
 }
}
if($Action -eq 'act'){throw 'UI node disappeared'}
ConvertTo-Json -Depth 8 -InputObject @($rows.ToArray()) -Compress
