# Helpers shared by Windows packaging steps. Only remove a named direct child.
function Get-Sha256Hex([string]$Path) {
    $stream = [IO.File]::OpenRead($Path)
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        return [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-', '')
    } finally { $sha.Dispose(); $stream.Dispose() }
}

function Remove-GeneratedDirectory([string]$Path, [string]$Parent) {
    $fullPath = [IO.Path]::GetFullPath($Path).TrimEnd('\', '/')
    $fullParent = [IO.Path]::GetFullPath($Parent).TrimEnd('\', '/')
    if ([IO.Path]::GetDirectoryName($fullPath) -ne $fullParent) { throw "Refusing cleanup outside expected parent: $fullPath" }
    if (-not (Test-Path -LiteralPath $fullPath)) { return }
    $items = @((Get-Item -LiteralPath $fullPath)) + @(Get-ChildItem -LiteralPath $fullPath -Force -Recurse)
    if (@($items | Where-Object { $_.Attributes -band [IO.FileAttributes]::ReparsePoint }).Count) {
        throw "Refusing cleanup containing a junction or symbolic link: $fullPath"
    }
    Remove-Item -LiteralPath $fullPath -Recurse -Force
}

function New-VerifiedArchive([string[]]$Members, [string]$Destination) {
    Compress-Archive -LiteralPath $Members -DestinationPath $Destination -Force
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $zip = [IO.Compression.ZipFile]::OpenRead($Destination)
    try {
        if ($zip.Entries.Count -ne $Members.Count) { throw 'Unexpected ZIP contents.' }
        foreach ($member in $Members) {
            $entry = $zip.GetEntry([IO.Path]::GetFileName($member))
            if ($null -eq $entry) { throw 'ZIP is missing a required member.' }
            $stream = $entry.Open()
            $sha = [Security.Cryptography.SHA256]::Create()
            try {
                $actual = [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-', '')
                if ($actual -ne (Get-Sha256Hex $member)) { throw 'ZIP checksum mismatch.' }
            } finally { $sha.Dispose(); $stream.Dispose() }
        }
    } finally { $zip.Dispose() }
    $hash = (Get-Sha256Hex $Destination).ToLowerInvariant()
    [IO.File]::WriteAllText("$Destination.sha256", "$hash  $([IO.Path]::GetFileName($Destination))`r`n", [Text.Encoding]::ASCII)
}
