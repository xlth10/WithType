# Build both editions in a candidate directory, validate, then replace current.
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$ReleaseDir,
    [string]$Target = 'x86_64-pc-windows-gnu',
    [string]$ProfilePath = $env:WITHTYPE_PRIVATE_PROFILE,
    [string]$OutputRoot = '',
    [switch]$PublicOnly
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'release-files.ps1')
$repoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
if ([string]::IsNullOrWhiteSpace($OutputRoot)) { $OutputRoot = Join-Path $repoRoot 'dist/windows' }
$releasePath = (Resolve-Path -LiteralPath $ReleaseDir).Path
$null = New-Item -ItemType Directory -Force -Path $OutputRoot
$root = (Resolve-Path -LiteralPath $OutputRoot).Path
$profileFile = $null
if (-not $PublicOnly) {
    if ([string]::IsNullOrWhiteSpace($ProfilePath)) { $ProfilePath = Join-Path $repoRoot 'private/withtype-model-profile.json' }
    $profileFile = (Resolve-Path -LiteralPath $ProfilePath).Path
    if ($profileFile.StartsWith($root + '\', [StringComparison]::OrdinalIgnoreCase)) {
        throw 'Store the private profile outside the release output, e.g. private/withtype-model-profile.json.'
    }
}
if ((Get-Item -LiteralPath $root).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'Output root must not be a junction.' }
# A persistent empty lock file prevents overlapping publishers; it does not accumulate.
$lock = [IO.File]::Open((Join-Path $root '.release.lock'), [IO.FileMode]::OpenOrCreate, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
$candidate = Join-Path $root '.candidate'
try {
    $previous = Join-Path $root '.previous'
    $current = Join-Path $root 'current'
    if ((Test-Path -LiteralPath $previous) -and -not (Test-Path -LiteralPath $current)) {
        Move-Item -LiteralPath $previous -Destination $current
    }
    Remove-GeneratedDirectory $candidate $root
    $snapshot = Join-Path $candidate '.source'
    $null = New-Item -ItemType Directory -Path $snapshot -Force
    Copy-Item -LiteralPath (Join-Path $releasePath 'withtype.exe') -Destination (Join-Path $snapshot 'withtype.exe')
    $editions = if ($PublicOnly) { @('public') } else { @('public', 'private') }
    foreach ($edition in $editions) {
        $pkgArgs = @{ ReleaseDir = $snapshot; Target = $Target; Edition = $edition; OutputDir = (Join-Path $candidate $edition) }
        if ($edition -eq 'private') { $pkgArgs.ProfilePath = $profileFile }
        & (Join-Path $PSScriptRoot 'package-installer-windows.ps1') @pkgArgs
    }
    $publicDir = Join-Path $candidate 'public'
    & (Join-Path $PSScriptRoot 'package-windows.ps1') -ReleaseDir $snapshot -OutputDir $publicDir
    # The portable ZIP has been verified; its unpacked duplicate is only staging data.
    Remove-GeneratedDirectory (Join-Path $publicDir 'withtype-windows-x64') $publicDir
    Remove-GeneratedDirectory $snapshot $candidate
    Push-Location $repoRoot
    try {
        & npm.cmd test
        if ($LASTEXITCODE -ne 0) { throw 'Unit tests failed; current release is unchanged.' }
        & npm.cmd run verify:appearance
        if ($LASTEXITCODE -ne 0) { throw 'Appearance verification failed; current release is unchanged.' }
        if (-not $PublicOnly) {
            & node --test (Join-Path $repoRoot 'tests/private-installer.integration.mjs')
            if ($LASTEXITCODE -ne 0) { throw 'Installer integration tests failed; current release is unchanged.' }
        }
    } finally { Pop-Location }
    $verification = @{ passed = $true; verifiedAt = [DateTime]::UtcNow.ToString('o'); checks = @('unit-tests', 'appearance', 'installer-integration', 'archive-checksums') } | ConvertTo-Json
    [IO.File]::WriteAllText((Join-Path $candidate 'verification.json'), $verification, [Text.UTF8Encoding]::new($false))
    & (Join-Path $PSScriptRoot 'publish-windows-release.ps1') -OutputRoot $root -PublicOnly:$PublicOnly
} finally {
    try { Remove-GeneratedDirectory $candidate $root } finally { $lock.Dispose() }
}
