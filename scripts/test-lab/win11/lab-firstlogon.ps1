$ErrorActionPreference = 'Continue'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
Start-Transcript -Path 'C:\ardia-lab-firstlogon.log' -Append
Set-ExecutionPolicy -ExecutionPolicy RemoteSigned -Scope LocalMachine -Force
powercfg /change monitor-timeout-ac 0
powercfg /change standby-timeout-ac 0
reg add 'HKCU\Control Panel\Desktop' /v ScreenSaveActive /t REG_SZ /d 0 /f
Get-PSDrive -PSProvider FileSystem | ForEach-Object {
  $inf = Join-Path $_.Root 'NetKVM\w11\ARM64'
  if (Test-Path $inf) { pnputil /add-driver (Join-Path $inf '*.inf') /install }
}
$capability = Get-WindowsCapability -Online -Name 'OpenSSH.Server*' | Select-Object -First 1
if ($capability -and $capability.State -ne 'Installed') {
  for ($attempt = 1; $attempt -le 10; $attempt++) {
    try { Add-WindowsCapability -Online -Name $capability.Name -ErrorAction Stop | Out-Null; break } catch { Start-Sleep -Seconds 30 }
  }
}
Set-Service -Name sshd -StartupType Automatic
Start-Service sshd
if (-not (Get-NetFirewallRule -Name 'ArdiaLabSSH' -ErrorAction SilentlyContinue)) {
  New-NetFirewallRule -Name 'ArdiaLabSSH' -DisplayName 'Ardia test lab SSH' -Enabled True -Direction Inbound -Protocol TCP -Action Allow -LocalPort 22 | Out-Null
}
New-ItemProperty -Path 'HKLM:\SOFTWARE\OpenSSH' -Name DefaultShell -Value 'C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe' -PropertyType String -Force | Out-Null
$keys = Join-Path $root 'authorized_keys'
if (Test-Path $keys) {
  $target = 'C:\ProgramData\ssh\administrators_authorized_keys'
  Copy-Item $keys $target -Force
  icacls.exe $target /inheritance:r /grant 'Administrators:F' /grant 'SYSTEM:F' | Out-Null
}
$setup = Get-ChildItem -Path $root -Filter 'Ardia*Setup*arm64*.exe' -ErrorAction SilentlyContinue | Sort-Object LastWriteTime -Descending | Select-Object -First 1
if ($setup) { Start-Process -FilePath $setup.FullName -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/CURRENTUSER' -Wait }
New-Item -ItemType File -Force -Path 'C:\ardia-lab-ready' | Out-Null
Stop-Transcript
