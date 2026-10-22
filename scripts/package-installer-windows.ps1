# Internal step. Public and private installers always use the same release EXE.
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$ReleaseDir,
    [Parameter(Mandatory = $true)][ValidateSet('public', 'private')][string]$Edition,
    [Parameter(Mandatory = $true)][string]$OutputDir,
    [string]$ProfilePath,
    [string]$Target = 'x86_64-pc-windows-gnu'
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'release-files.ps1')
$repoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$config = Get-Content -LiteralPath (Join-Path $repoRoot 'src-tauri/tauri.conf.json') -Raw -Encoding UTF8 | ConvertFrom-Json
if ($config.bundle.windows.nsis.installMode -ne 'currentUser') { throw 'Model provisioning requires currentUser installation.' }
if ($config.identifier -ne 'app.typefree.windows.unofficial') { throw 'Application identifier does not match the model importer.' }
if ($Target -notin @('x86_64-pc-windows-gnu', 'x86_64-pc-windows-msvc')) { throw 'Only Windows x64 release artifacts are supported.' }
$exePath = Join-Path (Resolve-Path -LiteralPath $ReleaseDir).Path 'withtype.exe'
$exe = Get-Item -LiteralPath $exePath
if ($exe.VersionInfo.ProductName -ne $config.productName -or $exe.VersionInfo.ProductVersion -ne $config.version) {
    throw 'Release executable product/version does not match tauri.conf.json.'
}
$sourceHash = (Get-FileHash -LiteralPath $exePath -Algorithm SHA256).Hash
$importer = Join-Path $PSScriptRoot 'provision-withtype-models.ps1'
$profileFile = $null
$hook = $null
if ($Edition -eq 'private') {
    $profileFile = (Resolve-Path -LiteralPath $ProfilePath).Path
    $hook = Join-Path $PSScriptRoot 'private-models.nsh'
    try {
        $null = & (Join-Path $env:SystemRoot 'System32/WindowsPowerShell/v1.0/powershell.exe') -NoProfile -NonInteractive -ExecutionPolicy Bypass -File $importer -ProfilePath $profileFile -DryRun 2>&1
        if ($LASTEXITCODE -ne 0) { throw 'Invalid profile.' }
    } catch { throw 'Private profile validation failed. No secrets were printed.' }
}

$null = New-Item -ItemType Directory -Force -Path $OutputDir
$outputPath = (Resolve-Path -LiteralPath $OutputDir).Path
$buildPath = Join-Path $outputPath '.bundle-work'
$targetPath = Join-Path $buildPath 'target'
$stagedRelease = Join-Path $targetPath "$Target/release"
$previousPath = $env:PATH
$previousTarget = $env:CARGO_TARGET_DIR
$previousProfile = $env:WITHTYPE_PRIVATE_PROFILE
$previousImporter = $env:WITHTYPE_PRIVATE_IMPORTER
$previousCredentialWriter = $env:WITHTYPE_PRIVATE_CREDENTIAL_WRITER
try {
    Remove-GeneratedDirectory $buildPath $outputPath
    $null = New-Item -ItemType Directory -Force -Path $stagedRelease
    Copy-Item -LiteralPath $exePath -Destination (Join-Path $stagedRelease 'withtype.exe')
    Copy-Item -LiteralPath (Join-Path $repoRoot 'src-tauri/WebView2Loader.dll') -Destination (Join-Path $stagedRelease 'WebView2Loader.dll')
    $overridePath = Join-Path $buildPath 'bundle.tauri.conf.json'
    $override = @{ bundle = @{ windows = @{ nsis = @{ installerHooks = $hook } } } } | ConvertTo-Json -Depth 8
    [IO.File]::WriteAllText($overridePath, $override, [Text.UTF8Encoding]::new($false))
    $env:PATH = (Join-Path ([Environment]::GetFolderPath('UserProfile')) '.cargo/bin') + ';' + $env:PATH
    $env:CARGO_TARGET_DIR = $targetPath
    # Explicitly clear private inputs when bundling the public edition.
    $env:WITHTYPE_PRIVATE_PROFILE = $profileFile
    $env:WITHTYPE_PRIVATE_IMPORTER = if ($Edition -eq 'private') { $importer } else { $null }
    $env:WITHTYPE_PRIVATE_CREDENTIAL_WRITER = $null
    if ($Edition -eq 'private') {
        $credentialWriter = Join-Path $buildPath 'WithTypeCredentialWriter.dll'
        & (Join-Path $PSScriptRoot 'build-credential-writer.ps1') -OutputPath $credentialWriter
        $env:WITHTYPE_PRIVATE_CREDENTIAL_WRITER = $credentialWriter
    }
    Push-Location $repoRoot
    try {
        & node (Join-Path $repoRoot 'node_modules/@tauri-apps/cli/tauri.js') bundle --target $Target --bundles nsis --config $overridePath --ci
        if ($LASTEXITCODE -ne 0) { throw "$Edition NSIS bundling failed." }
    } finally { Pop-Location }

    $bundles = @(Get-ChildItem -LiteralPath (Join-Path $stagedRelease 'bundle/nsis') -Filter '*-setup.exe' -File)
    if ($bundles.Count -ne 1) { throw 'Expected exactly one NSIS installer.' }
    $installerPath = Join-Path $outputPath "WithType-$Edition-setup.exe"
    Copy-Item -LiteralPath $bundles[0].FullName -Destination $installerPath -Force
    $readmePath = Join-Path $outputPath 'README.txt'
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot "$Edition-installer-readme.txt") -Destination $readmePath -Force
    $archivePath = Join-Path $outputPath "withtype-$Edition-windows-x64.zip"
    New-VerifiedArchive @($installerPath, $readmePath) $archivePath
    $receipt = @{
        edition = $Edition
        version = $config.version
        sourceExecutableSha256 = $sourceHash
        installerSha256 = (Get-FileHash -LiteralPath $installerPath -Algorithm SHA256).Hash
        archiveSha256 = (Get-FileHash -LiteralPath $archivePath -Algorithm SHA256).Hash
    } | ConvertTo-Json
    [IO.File]::WriteAllText((Join-Path $outputPath 'build-receipt.json'), $receipt, [Text.UTF8Encoding]::new($false))
    Write-Host "Verified $Edition installer and ZIP."
} finally {
    $env:PATH = $previousPath
    $env:CARGO_TARGET_DIR = $previousTarget
    $env:WITHTYPE_PRIVATE_PROFILE = $previousProfile
    $env:WITHTYPE_PRIVATE_IMPORTER = $previousImporter
    $env:WITHTYPE_PRIVATE_CREDENTIAL_WRITER = $previousCredentialWriter
    Remove-GeneratedDirectory $buildPath $outputPath
}
