$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "signing.ps1")

$failures = @()
$windows = $PSVersionTable.PSEdition -eq "Desktop" -or $IsWindows

function Check([string]$Name, $Expected, $Actual) {
  $want = @($Expected) -join "|"
  $got = @($Actual) -join "|"
  if ($want -ceq $got) { Write-Host "pass: $Name" } else { $script:failures += "$Name`: expected '$want', got '$got'" }
}

function Check-Throws([string]$Name, [string]$Pattern, [scriptblock]$Action) {
  try {
    & $Action | Out-Null
    $script:failures += "$Name`: nothing was thrown"
  } catch {
    if ($_.Exception.Message -match $Pattern) { Write-Host "pass: $Name" } else { $script:failures += "$Name`: threw '$($_.Exception.Message)'" }
  }
}

function Set-Credentials([hashtable]$Values) {
  foreach ($name in $script:SigningVariables) {
    $value = if ($Values.ContainsKey($name)) { $Values[$name] } else { $null }
    [Environment]::SetEnvironmentVariable($name, $value)
  }
}

$all = @{
  ARDIA_SIGN_ENDPOINT = "https://eus.codesigning.azure.net"
  ARDIA_SIGN_ACCOUNT = "ardia"
  ARDIA_SIGN_PROFILE = "ardia-public"
  AZURE_TENANT_ID = "tenant"
  AZURE_CLIENT_ID = "client"
  AZURE_CLIENT_SECRET = "secret"
}
$saved = @{}
foreach ($name in $script:SigningVariables) { $saved[$name] = [Environment]::GetEnvironmentVariable($name) }
$scratch = Join-Path ([System.IO.Path]::GetTempPath()) ("ardia-signing-test-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $scratch | Out-Null
try {
  Set-Credentials @{}
  Check "no credential means no signing, the fork pull request case" $null (Get-SigningConfig)

  Set-Credentials @{ ARDIA_SIGN_ENDPOINT = "  "; AZURE_CLIENT_SECRET = "" }
  Check "empty secrets, which is what a workflow reads from a secret that isn't set, count as not set" $null (Get-SigningConfig)

  Set-Credentials $all
  $config = Get-SigningConfig
  Check "every credential means signing, with the account's endpoint" $all.ARDIA_SIGN_ENDPOINT $config.Endpoint
  Check "the account name is read" $all.ARDIA_SIGN_ACCOUNT $config.Account
  Check "the certificate profile is read" $all.ARDIA_SIGN_PROFILE $config.Profile

  $some = $all.Clone()
  $some.Remove("AZURE_CLIENT_SECRET")
  Check-Throws "a missing secret is an error, so a run meant to sign never ships unsigned" "half set up: AZURE_CLIENT_SECRET missing while .*ARDIA_SIGN_ENDPOINT" { Set-Credentials $some; Get-SigningConfig }
  Check-Throws "one secret alone is an error too" "half set up: ARDIA_SIGN_ACCOUNT, ARDIA_SIGN_PROFILE, AZURE_TENANT_ID, AZURE_CLIENT_ID, AZURE_CLIENT_SECRET missing" { Set-Credentials @{ ARDIA_SIGN_ENDPOINT = "https://eus.codesigning.azure.net" }; Get-SigningConfig }
} finally {
  foreach ($name in $script:SigningVariables) { [Environment]::SetEnvironmentVariable($name, $saved[$name]) }
}

try {
  Check "a word is left as it is" "/fd" (ConvertTo-InnoWord "/fd")
  Check "a path with a space is quoted the way Inno Setup reads a quote" '$qC:\Program Files (x86)\signtool.exe$q' (ConvertTo-InnoWord 'C:\Program Files (x86)\signtool.exe')
  Check "a dollar is doubled so Inno Setup doesn't read it as a constant" 'C:\a$$b\x.json' (ConvertTo-InnoWord 'C:\a$b\x.json')
  $tool = [pscustomobject]@{ Path = 'C:\Program Files (x86)\Windows Kits\10\bin\10.0.26100.0\x64\signtool.exe'; Arguments = @("sign", "/fd", "SHA256", "/dmdf", 'C:\Temp\ardia sign\metadata.json') }
  Check "the command ends with the file Inno Setup signs, one word per argument" ('$qC:\Program Files (x86)\Windows Kits\10\bin\10.0.26100.0\x64\signtool.exe$q sign /fd SHA256 /dmdf $qC:\Temp\ardia sign\metadata.json$q $f') (Get-InnoSignCommand $tool)

  Add-Type -AssemblyName System.IO.Compression.FileSystem
  function New-Package([string]$Path, [string[]]$Entries) {
    $zip = [System.IO.Compression.ZipFile]::Open($Path, "Create")
    try {
      foreach ($entry in $Entries) {
        $stream = $zip.CreateEntry($entry).Open()
        $bytes = [System.Text.Encoding]::UTF8.GetBytes($entry)
        $stream.Write($bytes, 0, $bytes.Length)
        $stream.Dispose()
      }
    } finally {
      $zip.Dispose()
    }
  }
  $package = Join-Path $scratch "client.zip"
  New-Package $package @("bin/x64/Azure.CodeSigning.Dlib.dll", "bin/x64/Azure.Core.dll", "bin/x64/runtimes/win/native/x.dll", "bin/arm64/Azure.CodeSigning.Dlib.dll", "lib/net8.0/Azure.CodeSigning.Client.dll", "[Content_Types].xml")
  $folder = Join-Path $scratch "client"
  $dlib = Expand-SigningClient $package $folder
  Check "the x64 client's plug-in is returned" (Join-Path $folder "Azure.CodeSigning.Dlib.dll") $dlib
  Check "its dependencies come with it, in their folders" $true ((Test-Path -LiteralPath (Join-Path $folder "Azure.Core.dll")) -and (Test-Path -LiteralPath (Join-Path (Join-Path (Join-Path (Join-Path $folder "runtimes") "win") "native") "x.dll")))
  Check "the plug-in is the x64 one" "bin/x64/Azure.CodeSigning.Dlib.dll" ([System.IO.File]::ReadAllText($dlib))
  Check "nothing else in the package is unpacked" @("Azure.CodeSigning.Dlib.dll", "Azure.Core.dll") @(Get-ChildItem -LiteralPath $folder -File | ForEach-Object { $_.Name } | Sort-Object)

  $bare = Join-Path $scratch "bare.zip"
  New-Package $bare @("bin/arm64/Azure.CodeSigning.Dlib.dll")
  Check-Throws "a package without the x64 client is refused" "holds no bin/x64/Azure.CodeSigning.Dlib.dll" { Expand-SigningClient $bare (Join-Path $scratch "bare") }

  $stand = Join-Path $scratch "stand-in.ps1"
  $log = Join-Path $scratch "calls.txt"
  [System.IO.File]::WriteAllText($stand, 'param([string]$Log, [int]$Code, [Parameter(ValueFromRemainingArguments = $true)][string[]]$Files)' + "`n" + 'Add-Content -LiteralPath $Log -Value "$($Files.Count): $($Files -join '','')"' + "`n" + 'exit $Code' + "`n")
  $pwsh = (Get-Process -Id $PID).Path
  $files = @(1..45 | ForEach-Object { "f$_.dll" })
  $runner = [pscustomobject]@{ Path = $pwsh; Arguments = @("-NoProfile", "-File", $stand, $log, "0") }
  Invoke-Signing $runner $files
  $calls = @(Get-Content -LiteralPath $log)
  Check "45 files go to signtool in three calls" 3 $calls.Count
  Check "the first call has 20 files" "20: f1.dll,f2.dll,f3.dll,f4.dll,f5.dll,f6.dll,f7.dll,f8.dll,f9.dll,f10.dll,f11.dll,f12.dll,f13.dll,f14.dll,f15.dll,f16.dll,f17.dll,f18.dll,f19.dll,f20.dll" $calls[0]
  Check "the last call has the rest" "5: f41.dll,f42.dll,f43.dll,f44.dll,f45.dll" $calls[2]
  Remove-Item -LiteralPath $log
  Invoke-Signing $runner @("only.dll")
  Check "one file is one call" "1: only.dll" (Get-Content -LiteralPath $log)
  Remove-Item -LiteralPath $log
  $failing = [pscustomobject]@{ Path = $pwsh; Arguments = @("-NoProfile", "-File", $stand, $log, "3") }
  Check-Throws "a signtool failure stops the signing and names the files" "signtool exited with 3 signing f1.dll, f2.dll" { Invoke-Signing $failing @("f1.dll", "f2.dll") }

  if ($windows) {
    $text = Join-Path $scratch "unsigned.txt"
    Set-Content -LiteralPath $text -Value "not a program"
    Check-Throws "a file without a valid signature is refused" "is not signed: its Authenticode status is" { Assert-Signed $text }
  }
} finally {
  Remove-Item -LiteralPath $scratch -Recurse -Force -ErrorAction SilentlyContinue
}

if ($failures.Count) {
  $failures | ForEach-Object { Write-Host "FAIL: $_" }
  exit 1
}
Write-Host "signing tests passed"
