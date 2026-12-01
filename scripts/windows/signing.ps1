$script:SigningVariables = @("ARDIA_SIGN_ENDPOINT", "ARDIA_SIGN_ACCOUNT", "ARDIA_SIGN_PROFILE", "AZURE_TENANT_ID", "AZURE_CLIENT_ID", "AZURE_CLIENT_SECRET")

$script:SigningClient = @{
  Version = "1.0.128"
  Url = "https://api.nuget.org/v3-flatcontainer/microsoft.artifactsigning.client/1.0.128/microsoft.artifactsigning.client.1.0.128.nupkg"
  Sha256 = "74bd7d27e6ce1051409c38d9b46bc8df0400ecd643d51ffbf2ac00869061e40b"
  Folder = "bin/x64/"
  Dlib = "Azure.CodeSigning.Dlib.dll"
}
$script:SignToolMinimum = [version]"10.0.2261.755"

function Get-SigningConfig {
  $set = @($script:SigningVariables | Where-Object { -not [string]::IsNullOrWhiteSpace([Environment]::GetEnvironmentVariable($_)) })
  if ($set.Count -eq 0) { return $null }
  $missing = @($script:SigningVariables | Where-Object { $set -notcontains $_ })
  if ($missing.Count) { throw "Signing is half set up: $($missing -join ', ') missing while $($set -join ', ') set. Set all of $($script:SigningVariables -join ', '), or none to build unsigned." }
  return [pscustomobject]@{
    Endpoint = $env:ARDIA_SIGN_ENDPOINT
    Account = $env:ARDIA_SIGN_ACCOUNT
    Profile = $env:ARDIA_SIGN_PROFILE
  }
}

function Find-SignTool {
  $found = @()
  foreach ($programs in ${env:ProgramFiles(x86)}, $env:ProgramFiles) {
    if (-not $programs) { continue }
    $kits = Join-Path $programs "Windows Kits\10\bin"
    if (-not (Test-Path -LiteralPath $kits -PathType Container)) { continue }
    foreach ($sdk in Get-ChildItem -LiteralPath $kits -Directory | Where-Object { $_.Name -match '^10\.\d+\.\d+\.\d+$' }) {
      $candidate = Join-Path $sdk.FullName "x64\signtool.exe"
      if (Test-Path -LiteralPath $candidate -PathType Leaf) { $found += [pscustomobject]@{ Version = [version]$sdk.Name; Path = $candidate } }
    }
  }
  $newest = $found | Sort-Object -Property Version -Descending | Select-Object -First 1
  if (-not $newest) { throw "No x64 signtool.exe in a Windows SDK on this machine" }
  if ($newest.Version -lt $script:SignToolMinimum) { throw "The newest signtool.exe is from Windows SDK $($newest.Version); signing through Artifact Signing needs $($script:SignToolMinimum) or newer" }
  return $newest.Path
}

function Expand-SigningClient([string]$Package, [string]$Folder) {
  Add-Type -AssemblyName System.IO.Compression.FileSystem
  $prefix = $script:SigningClient.Folder
  $zip = [System.IO.Compression.ZipFile]::OpenRead($Package)
  try {
    foreach ($entry in $zip.Entries) {
      if (-not $entry.FullName.StartsWith($prefix) -or -not $entry.Name) { continue }
      $target = Join-Path $Folder ($entry.FullName.Substring($prefix.Length) -replace "/", [System.IO.Path]::DirectorySeparatorChar)
      New-Item -ItemType Directory -Force -Path (Split-Path -Parent $target) | Out-Null
      [System.IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $target, $true)
    }
  } finally {
    $zip.Dispose()
  }
  $dlib = Join-Path $Folder $script:SigningClient.Dlib
  if (-not (Test-Path -LiteralPath $dlib -PathType Leaf)) { throw "'$Package' holds no $($prefix)$($script:SigningClient.Dlib)" }
  return $dlib
}

function Install-SigningClient([string]$Scratch) {
  $package = Join-Path $Scratch "signing-client.zip"
  Invoke-WebRequest -UseBasicParsing -Uri $script:SigningClient.Url -OutFile $package
  $hash = (Get-FileHash -LiteralPath $package -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($hash -ne $script:SigningClient.Sha256) { throw "The Artifact Signing client $($script:SigningClient.Version) has SHA-256 $hash, not $($script:SigningClient.Sha256)" }
  return Expand-SigningClient $package (Join-Path $Scratch "signing-client")
}

function Get-SigningTool($Config, [string]$Scratch) {
  $dlib = Install-SigningClient $Scratch
  $metadata = Join-Path $Scratch "signing-metadata.json"
  $json = [ordered]@{ Endpoint = $Config.Endpoint; CodeSigningAccountName = $Config.Account; CertificateProfileName = $Config.Profile } | ConvertTo-Json
  [System.IO.File]::WriteAllText($metadata, $json, (New-Object System.Text.UTF8Encoding($false)))
  return [pscustomobject]@{
    Path = Find-SignTool
    Arguments = @("sign", "/v", "/fd", "SHA256", "/td", "SHA256", "/tr", "http://timestamp.acs.microsoft.com", "/dlib", $dlib, "/dmdf", $metadata)
  }
}

function Invoke-Signing($Tool, [string[]]$Files) {
  for ($at = 0; $at -lt $Files.Count; $at += 20) {
    $batch = @($Files[$at..([Math]::Min($at + 19, $Files.Count - 1))])
    $arguments = @($Tool.Arguments)
    & $Tool.Path @arguments @batch
    if ($LASTEXITCODE -ne 0) { throw "signtool exited with $LASTEXITCODE signing $($batch -join ', ')" }
  }
}

function ConvertTo-InnoWord([string]$Text) {
  $escaped = $Text.Replace('$', '$$')
  if ($escaped -match '\s') { return '$q' + $escaped + '$q' }
  return $escaped
}

function Get-InnoSignCommand($Tool) {
  return ((@($Tool.Path) + @($Tool.Arguments) | ForEach-Object { ConvertTo-InnoWord $_ }) -join " ") + ' $f'
}

function Assert-Signed([string[]]$Path) {
  foreach ($file in $Path) {
    $signature = Get-AuthenticodeSignature -LiteralPath $file
    if ($signature.Status -ne "Valid") { throw "'$file' is not signed: its Authenticode status is $($signature.Status), $($signature.StatusMessage)" }
    if (-not $signature.TimeStamperCertificate) { throw "'$file' is not signed with a timestamp, so its signature would stop being valid when the certificate expires" }
  }
}
