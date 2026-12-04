param(
  [Parameter(Mandatory = $true)][string]$Source,
  [Parameter(Mandatory = $true)][string]$Out,
  [Parameter(Mandatory = $true)][ValidateSet("x64", "arm64")][string]$Cpu,
  [string]$Version = ""
)

$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "gpui-layout.ps1")

$compiler = @{
  Version = "6.7.4"
  Url = "https://github.com/jrsoftware/issrc/releases/download/is-6_7_4/innosetup-6.7.4.exe"
  Sha256 = "a549929319f9120716677c685535ca4671e4b937b5fdc87e2585f32d8eb30e8c"
}
$allowed = @{ x64 = "x64compatible"; arm64 = "arm64" }
$repository = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)

$oldestCompiler = [version]"6.3.0"

function Get-CompilerVersion([string]$path) {
  $text = (Get-Item -LiteralPath $path).VersionInfo.FileVersion
  if ($text -match '^\s*(\d+)\.(\d+)(?:\.(\d+))?') {
    $patch = if ($Matches[3]) { [int]$Matches[3] } else { 0 }
    return [version]::new([int]$Matches[1], [int]$Matches[2], $patch)
  }
  return $null
}

function Find-Compiler([string]$installed) {
  $candidates = @()
  $onPath = Get-Command ISCC.exe -ErrorAction SilentlyContinue | Select-Object -First 1
  if ($onPath) { $candidates += $onPath.Source }
  $folders = @($installed)
  foreach ($programs in ${env:ProgramFiles(x86)}, $env:ProgramFiles) {
    if ($programs) { $folders += (Join-Path $programs "Inno Setup 6") }
  }
  if ($env:LOCALAPPDATA) { $folders += (Join-Path $env:LOCALAPPDATA "Programs\Inno Setup 6") }
  foreach ($folder in $folders) { $candidates += (Join-Path $folder "ISCC.exe") }
  foreach ($candidate in $candidates) {
    if (-not (Test-Path -LiteralPath $candidate -PathType Leaf)) { continue }
    $found = Get-CompilerVersion $candidate
    if ($found -and $found -ge $oldestCompiler) { return $candidate }
    Write-Host "make-installer: skipping $candidate (version '$found'), which predates Inno Setup $oldestCompiler and its x64compatible"
  }
  return $null
}

function Install-Compiler([string]$installed, [string]$scratch) {
  $setup = Join-Path $scratch "innosetup.exe"
  Invoke-WebRequest -UseBasicParsing -Uri $compiler.Url -OutFile $setup
  $hash = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($hash -ne $compiler.Sha256) { throw "Inno Setup $($compiler.Version) has SHA-256 $hash, not $($compiler.Sha256)" }
  $run = Start-Process -FilePath $setup -ArgumentList "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CURRENTUSER", "/NOICONS", "/PORTABLE=1", "/DIR=`"$installed`"" -Wait -PassThru
  if ($run.ExitCode -ne 0) { throw "Inno Setup's installer exited with $($run.ExitCode)" }
}

if (-not (Test-Path -LiteralPath (Join-Path $Source "Ardia.exe") -PathType Leaf)) { throw "'$Source' has no Ardia.exe" }
if (-not (Test-Path -LiteralPath (Join-Path $Source "ArdiaApp.dll") -PathType Leaf)) { throw "'$Source' has no ArdiaApp.dll" }
if (-not (Test-Path -LiteralPath (Join-Path $Source "chrome.dll") -PathType Leaf)) { throw "'$Source' has no chrome.dll: the installer ships the app assembled with the engine" }
$sourceRoot = (Resolve-Path -LiteralPath $Source).Path
if (Get-ChildItem -LiteralPath $sourceRoot -Recurse -File -Force -Filter "Ardia.test-build" | Select-Object -First 1) { throw "'$Source' holds an Ardia.test-build marker" }
$problems = Get-GpuiLayoutProblems $sourceRoot
if ($problems.Count) { throw "'$Source' is not a shippable GPUI build: $($problems -join '; ')" }
New-Item -ItemType Directory -Force -Path $Out | Out-Null
$outRoot = (Resolve-Path -LiteralPath $Out).Path
if (-not $Version) { $Version = & (Join-Path $PSScriptRoot "project-version.ps1") }
$icon = Join-Path $repository "scripts\windows\engine\inputs\Ardia.ico"
$script = Join-Path $PSScriptRoot "installer\Ardia.iss"

$scratch = Join-Path ([System.IO.Path]::GetTempPath()) ("ardia-installer-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $scratch | Out-Null
try {
  $installed = Join-Path $scratch "inno"
  $iscc = Find-Compiler $installed
  if (-not $iscc) {
    Install-Compiler $installed $scratch
    $iscc = Find-Compiler $installed
    if (-not $iscc) { throw "Inno Setup installed without an ISCC.exe" }
  }
  Write-Host "make-installer: using $iscc"
  $retired = Join-Path $scratch "retired-shell.txt"
  Write-RetiredLegacyList $retired
  $kept = Join-Path $scratch "kept-files.txt"
  Write-KeptFileList $kept
  $manifest = Join-Path $scratch $GpuiLayout.Manifest
  Write-GpuiManifest $sourceRoot $manifest
  Write-Host "make-installer: GPUI ships $(@(Get-Content -LiteralPath $manifest | Where-Object { $_ }).Count) files of its own, listed in $($GpuiLayout.Manifest)"
  & $iscc "/Q" "/DSource=$sourceRoot" "/DOut=$outRoot" "/DCpu=$Cpu" "/DAllowed=$($allowed[$Cpu])" "/DVersion=$Version" "/DIcon=$icon" "/DRetiredList=$retired" "/DKeptList=$kept" "/DShellManifest=$manifest" $script
  if ($LASTEXITCODE -ne 0) { throw "ISCC exited with $LASTEXITCODE" }
  $setup = Join-Path $outRoot "Ardia-Setup-$Cpu.exe"
  if (-not (Test-Path -LiteralPath $setup -PathType Leaf)) { throw "ISCC wrote no $setup" }
  $size = [Math]::Round((Get-Item -LiteralPath $setup).Length / 1MB)
  Write-Host "make-installer: Ardia $Version for $Cpu (GPUI) is $setup ($size MB)"
} finally {
  Remove-Item -LiteralPath $scratch -Recurse -Force -ErrorAction SilentlyContinue
}
