param(
  [Parameter(Mandatory = $true)][string]$Path
)

$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "signing.ps1")
. (Join-Path $PSScriptRoot "pe-imports.ps1")

$root = (Resolve-Path -LiteralPath $Path).Path
$config = Get-SigningConfig
if (-not $config) {
  Write-Host "sign-build: no signing credentials in this run ($($script:SigningVariables -join ', ') are not set), so the build in $root stays unsigned"
  return
}

$programs = @(Get-PeFiles $root)
if (-not $programs.Count) { throw "'$root' has no programs to sign" }
$unsigned = @($programs | Where-Object { (Get-AuthenticodeSignature -LiteralPath $_.Path).Status -eq "NotSigned" })
Write-Host "sign-build: $($unsigned.Count) of $($programs.Count) programs in $root have no signature; the rest keep the one they have"

$scratch = Join-Path ([System.IO.Path]::GetTempPath()) ("ardia-signing-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $scratch | Out-Null
try {
  if ($unsigned.Count) {
    $tool = Get-SigningTool $config $scratch
    Write-Host "sign-build: signing with $($tool.Path)"
    Invoke-Signing $tool @($unsigned | ForEach-Object { $_.Path })
  }
} finally {
  Remove-Item -LiteralPath $scratch -Recurse -Force -ErrorAction SilentlyContinue
}

$problems = @($programs | ForEach-Object {
  $status = (Get-AuthenticodeSignature -LiteralPath $_.Path).Status
  if ($status -ne "Valid") { "$($_.Relative) ($status)" }
})
if ($problems.Count) { throw "The build in '$root' is not signed: $($problems.Count) of $($programs.Count) programs are not valid: $($problems -join ', ')" }
Write-Host "sign-build: all $($programs.Count) programs in $root have a valid signature"
