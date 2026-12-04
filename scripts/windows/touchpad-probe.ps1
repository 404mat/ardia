param([string]$Out)
$ErrorActionPreference='Stop'
New-Item -ItemType Directory -Force $Out|Out-Null
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class TouchpadCapability {
 [DllImport("user32.dll",SetLastError=true)] public static extern IntPtr CreateSyntheticPointerDevice(uint pointerType,uint maxCount,uint mode);
 [DllImport("user32.dll",SetLastError=true)] public static extern void DestroySyntheticPointerDevice(IntPtr device);
 [DllImport("user32.dll",SetLastError=true)] public static extern bool GetPointerDevices(ref uint count,IntPtr devices);
 [StructLayout(LayoutKind.Sequential,CharSet=CharSet.Unicode)] public struct Device {
  public uint displayOrientation;
  public IntPtr device;
  public uint pointerDeviceType;
  public IntPtr monitor;
  public uint startingCursorId;
  public ushort maxActiveContacts;
  [MarshalAs(UnmanagedType.ByValTStr,SizeConst=520)] public string productString;
 }
}
'@
$rows=[Collections.Generic.List[object]]::new()
foreach($type in @(@{name='PT_TOUCH';value=2;contacts=2},@{name='PT_PEN';value=3;contacts=1},@{name='PT_TOUCHPAD';value=5;contacts=2})){
 $handle=[TouchpadCapability]::CreateSyntheticPointerDevice($type.value,$type.contacts,3)
 $code=if($handle -eq [IntPtr]::Zero){[Runtime.InteropServices.Marshal]::GetLastWin32Error()}else{0}
 try{$rows.Add(@{api='CreateSyntheticPointerDevice';type=$type.name;typeValue=$type.value;created=($handle -ne [IntPtr]::Zero);error=$code;errorText=([ComponentModel.Win32Exception]::new($code)).Message;injectedEvents=0})}finally{if($handle -ne [IntPtr]::Zero){[TouchpadCapability]::DestroySyntheticPointerDevice($handle)}}
}
[uint32]$count=0
$queried=[TouchpadCapability]::GetPointerDevices([ref]$count,[IntPtr]::Zero)
$queryError=if($queried){0}else{[Runtime.InteropServices.Marshal]::GetLastWin32Error()}
$devices=[Collections.Generic.List[object]]::new()
if($count -gt 0){
 $size=[Runtime.InteropServices.Marshal]::SizeOf([type][TouchpadCapability+Device])
 $buffer=[Runtime.InteropServices.Marshal]::AllocHGlobal([int]($count*$size))
 try{
  if([TouchpadCapability]::GetPointerDevices([ref]$count,$buffer)){
   for($i=0;$i -lt $count;$i++){
    $device=[Runtime.InteropServices.Marshal]::PtrToStructure([IntPtr]::Add($buffer,$i*$size),[type][TouchpadCapability+Device])
    $devices.Add(@{type=$device.pointerDeviceType;maxContacts=$device.maxActiveContacts;product=$device.productString})
   }
  }
 }finally{[Runtime.InteropServices.Marshal]::FreeHGlobal($buffer)}
}
$result=@{os=[Environment]::OSVersion.VersionString;process64=[Environment]::Is64BitProcess;apiResults=$rows;pointerDeviceQuery=@{succeeded=$queried;error=$queryError;count=$count;devices=$devices};securityOrPermissionChanges=$false}
$result|ConvertTo-Json -Depth 12|Set-Content "$Out/windows-capability.json"
$result|ConvertTo-Json -Depth 12
$root=Join-Path ${env:ProgramFiles(x86)} 'Windows Kits/10/Include'
$headers=@(Get-ChildItem "$root/*/um/WinUser.h" -ErrorAction SilentlyContinue)
if($headers.Count){Select-String -Path $headers[-1].FullName -Pattern 'PT_TOUCHPAD|CreateSyntheticPointerDevice|InjectSyntheticPointerInput' -Context 1,3|Out-String|Set-Content "$Out/sdk-pointer-api.txt"}
