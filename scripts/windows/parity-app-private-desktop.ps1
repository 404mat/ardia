param([string]$App,[string]$Out,[string]$SourceLabel='portable-app-cc800aa82b724fd2e3ed7caf4fea25300c84faf1',[switch]$SettingsOnly,[switch]$FeaturesOnly,[switch]$ShortcutsOnly,[switch]$CorrectionsOnly)
$ErrorActionPreference='Stop'
New-Item -ItemType Directory -Path $Out -Force | Out-Null
$python=(Get-Command python).Source
$proof=Join-Path $PSScriptRoot '../ci/parity-app-features.py'
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class PrivateProofDesktop {
 [StructLayout(LayoutKind.Sequential,CharSet=CharSet.Unicode)] public struct Startup {
  public int cb; public string reserved; public string desktop; public string title;
  public int x,y,width,height,xChars,yChars,fill,flags; public short show,reservedBytes;
  public IntPtr reservedData,input,output,error;
 }
 [StructLayout(LayoutKind.Sequential)] public struct Process {
  public IntPtr process,thread; public int pid,tid;
 }
 public delegate bool WindowCallback(IntPtr window,IntPtr context);
 [DllImport("user32.dll",CharSet=CharSet.Unicode,SetLastError=true)] public static extern IntPtr CreateDesktop(string name,IntPtr device,IntPtr mode,int flags,uint access,IntPtr security);
 [DllImport("user32.dll",SetLastError=true)] public static extern IntPtr OpenInputDesktop(int flags,bool inherit,uint access);
 [DllImport("user32.dll",SetLastError=true)] public static extern bool SwitchDesktop(IntPtr desktop);
 [DllImport("user32.dll",SetLastError=true)] public static extern bool CloseDesktop(IntPtr desktop);
 [DllImport("user32.dll",SetLastError=true)] public static extern bool EnumDesktopWindows(IntPtr desktop,WindowCallback callback,IntPtr context);
 [DllImport("kernel32.dll",CharSet=CharSet.Unicode,SetLastError=true)] public static extern bool CreateProcess(string application,StringBuilder command,IntPtr processSecurity,IntPtr threadSecurity,bool inherit,uint flags,IntPtr environment,string directory,ref Startup startup,out Process process);
 [DllImport("kernel32.dll",SetLastError=true)] public static extern uint WaitForSingleObject(IntPtr handle,uint milliseconds);
 [DllImport("kernel32.dll",SetLastError=true)] public static extern bool GetExitCodeProcess(IntPtr process,out uint code);
 [DllImport("kernel32.dll",SetLastError=true)] public static extern bool CloseHandle(IntPtr handle);
 [DllImport("kernel32.dll")] static extern void SetLastError(uint error);
 [DllImport("user32.dll",CharSet=CharSet.Unicode,SetLastError=true)] static extern bool GetUserObjectInformation(IntPtr handle,int index,StringBuilder value,int length,out int needed);
 public static string DesktopName(IntPtr desktop) {
  var name=new StringBuilder(256); int needed;
  if(!GetUserObjectInformation(desktop,2,name,512,out needed)) throw new System.ComponentModel.Win32Exception(Marshal.GetLastWin32Error());
  return name.ToString();
 }
 public static int CountWindows(IntPtr desktop,out bool enumerated,out int error) {
  int count=0;
  SetLastError(0);
  enumerated=EnumDesktopWindows(desktop,(window,context)=>{count++;return true;},IntPtr.Zero);
  error=Marshal.GetLastWin32Error();
  return count;
 }
}
'@
$desktop=[IntPtr]::Zero
$original=[IntPtr]::Zero
$isolated=$false
$state=@{privateDesktop=$false;desktop=$null;initialWindows=$null;restored=$false;runs=@()}
$exitCode=0
function Invoke-Proof([string]$CaseOut,[bool]$SettingsOnly,[string]$Modal='') {
 $arguments=@($python,$proof,'--app',$App,'--out',$CaseOut,'--source-label',$SourceLabel)
 if($isolated){$arguments+='--visible-isolated'}
 if($SettingsOnly){$arguments+='--settings-only-shutdown'}
 else{$arguments+='--focused-prompts'}
 if($Modal){
  if($CorrectionsOnly){$arguments+=@('--correction',$Modal)}
  else{$arguments+=@('--modal',$Modal)}
 }
 if($ShortcutsOnly){$arguments+='--shortcuts-only'}
 if(-not $isolated){
  & $python @($arguments | Select-Object -Skip 1) | ForEach-Object {Write-Host $_}
  return [int]$LASTEXITCODE
 }
 $command=& $python -c 'import subprocess,sys; print(subprocess.list2cmdline(sys.argv[1:]))' @arguments
 $startup=[PrivateProofDesktop+Startup]::new()
 $startup.cb=[Runtime.InteropServices.Marshal]::SizeOf($startup)
 $startup.desktop='winsta0\'+$state.desktop
 $process=[PrivateProofDesktop+Process]::new()
 if(-not [PrivateProofDesktop]::CreateProcess($python,[Text.StringBuilder]::new($command),[IntPtr]::Zero,[IntPtr]::Zero,$true,0,[IntPtr]::Zero,$PWD.Path,[ref]$startup,[ref]$process)){
  throw "Private desktop process creation failed: $([Runtime.InteropServices.Marshal]::GetLastWin32Error())"
 }
 try {
  if([PrivateProofDesktop]::WaitForSingleObject($process.process,600000) -ne 0){
   taskkill /PID $process.pid /T /F | Out-Null
   throw 'Private desktop proof exceeded ten minutes'
  }
  [uint32]$code=0
  if(-not [PrivateProofDesktop]::GetExitCodeProcess($process.process,[ref]$code)){throw 'Private desktop proof exit code unavailable'}
  return [int]$code
 } finally {
  [void][PrivateProofDesktop]::CloseHandle($process.thread)
  [void][PrivateProofDesktop]::CloseHandle($process.process)
 }
}
try {
 try {
  $original=[PrivateProofDesktop]::OpenInputDesktop(0,$false,0x100)
  if($original -eq [IntPtr]::Zero){throw 'Original input desktop could not be opened'}
  $state.desktop='Ardia5077-'+[Guid]::NewGuid().ToString('N')
  $desktop=[PrivateProofDesktop]::CreateDesktop($state.desktop,[IntPtr]::Zero,[IntPtr]::Zero,0,0x1ff,[IntPtr]::Zero)
  if($desktop -eq [IntPtr]::Zero){throw 'Fresh private desktop could not be created'}
  $state.createdDesktop=[PrivateProofDesktop]::DesktopName($desktop)
  if($state.createdDesktop -ne $state.desktop){throw 'Created desktop identity does not match the fresh name'}
  $enumerated=$false;$enumError=0
  $state.initialWindows=[PrivateProofDesktop]::CountWindows($desktop,[ref]$enumerated,[ref]$enumError)
  $state.enumerated=$enumerated;$state.enumerationError=$enumError
  if(-not $enumerated -and $enumError -ne 0){throw "Fresh private desktop inspection failed: $enumError"}
  if($state.initialWindows -ne 0){throw 'Fresh private desktop contains another window'}
  if(-not [PrivateProofDesktop]::SwitchDesktop($desktop)){throw 'Fresh private desktop could not be made visible'}
  $isolated=$true
  $state.privateDesktop=$true
  $env:ARDIA_FEATURE_PRIVATE_DESKTOP=$state.desktop
 } catch {
  $state.isolationFailure=$_.Exception.Message
  Write-Output 'Private desktop unavailable; retaining background-only proof'
 }
 $cases=@(@{name='results';settings=$false},@{name='settings-shutdown';settings=$true})
 if($SettingsOnly){$cases=@(@{name='settings-shutdown';settings=$true})}
 if($FeaturesOnly){$cases=@('escape','escape-safe','space','replace','tab-space','tab-enter','close','close-window') | ForEach-Object {@{name="results/$_";settings=$false;modal=$_}}}
 if($ShortcutsOnly){$cases=@(@{name='results';settings=$false})}
 if($CorrectionsOnly){$cases=@('keys','disconnect') | ForEach-Object {@{name="results/$_";settings=$false;modal=$_}}}
 foreach($item in $cases){
  $code=Invoke-Proof (Join-Path $Out $item.name) $item.settings $item.modal
  $state.runs+=@{name=$item.name;exitCode=$code}
  if($code -ne 0){$exitCode=1}
 }
} finally {
 if($isolated){$state.restored=[PrivateProofDesktop]::SwitchDesktop($original)}
 if($desktop -ne [IntPtr]::Zero){[void][PrivateProofDesktop]::CloseDesktop($desktop)}
 if($original -ne [IntPtr]::Zero){[void][PrivateProofDesktop]::CloseDesktop($original)}
 $state | ConvertTo-Json -Depth 8 | Set-Content (Join-Path $Out 'desktop-isolation.json')
}
if($isolated -and -not $state.restored){throw 'Original desktop restoration failed'}
exit $exitCode
