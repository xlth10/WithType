# Internal promotion step: called only after both editions have been tested.
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$OutputRoot,
    [switch]$PublicOnly
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'release-files.ps1')
function Move-ReleaseDirectory([string]$Source, [string]$Destination) {
    for ($attempt = 0; $attempt -lt 20; $attempt++) {
        try {
            [IO.Directory]::Move($Source, $Destination)
            return
        } catch {
            $systemCode = $_.Exception.GetBaseException().HResult -band 0xffff
            if ($systemCode -notin @(5, 32, 33) -or $attempt -eq 19) { throw }
            if ($attempt -eq 0) { Write-Host 'Release directory is temporarily busy; retrying the switch.' }
            Start-Sleep -Milliseconds 500
        }
    }
}
$root = (Resolve-Path -LiteralPath $OutputRoot).Path
$candidate = Join-Path $root '.candidate'
$current = Join-Path $root 'current'
$previous = Join-Path $root '.previous'
foreach ($path in @($root, $candidate, $current, $previous)) {
    if ((Test-Path -LiteralPath $path) -and ((Get-Item -LiteralPath $path).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'Release directories must not be junctions or symbolic links.'
    }
}
# Recover an interruption between moving the old release and publishing the new one.
if ((Test-Path -LiteralPath $previous) -and -not (Test-Path -LiteralPath $current)) {
    Move-ReleaseDirectory $previous $current
}
$verification = Get-Content -LiteralPath (Join-Path $candidate 'verification.json') -Raw -Encoding UTF8 | ConvertFrom-Json
if ($verification.passed -ne $true) { throw 'Verification failed; current release is unchanged.' }
$receipts = @()
$editions = if ($PublicOnly) { @('public') } else { @('public', 'private') }
foreach ($edition in $editions) {
    $folder = Join-Path $candidate $edition
    $installer = Join-Path $folder "WithType-$edition-setup.exe"
    $archive = Join-Path $folder "withtype-$edition-windows-x64.zip"
    if (-not (Test-Path -LiteralPath $installer -PathType Leaf)) { throw "Missing $edition installer." }
    $receipt = Get-Content -LiteralPath (Join-Path $folder 'build-receipt.json') -Raw -Encoding UTF8 | ConvertFrom-Json
    if ($receipt.edition -ne $edition) { throw 'Release edition mismatch.' }
    if ((Get-Sha256Hex $installer) -ne $receipt.installerSha256 -or
        (Get-Sha256Hex $archive) -ne $receipt.archiveSha256) {
        throw 'Release checksum mismatch; current release is unchanged.'
    }
    $receipts += $receipt
}
if ($receipts.Count -gt 1 -and ($receipts[0].sourceExecutableSha256 -ne $receipts[1].sourceExecutableSha256 -or $receipts[0].version -ne $receipts[1].version)) {
    throw 'Cannot publish editions from different executable builds.'
}
Remove-GeneratedDirectory $previous $root
if (Test-Path -LiteralPath $current) { Move-ReleaseDirectory $current $previous }
try {
    Move-ReleaseDirectory $candidate $current
} catch {
    if ((Test-Path -LiteralPath $previous) -and -not (Test-Path -LiteralPath $current)) {
        Move-ReleaseDirectory $previous $current
    }
    throw
}
Remove-GeneratedDirectory $previous $root
Write-Host "Published both editions: $current"
