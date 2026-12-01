# Build on the distributor's machine so installation never invokes a C# compiler.
[CmdletBinding()]
param([Parameter(Mandatory = $true)][string]$OutputPath)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$assemblyPath = [IO.Path]::GetFullPath($OutputPath)
[IO.Directory]::CreateDirectory((Split-Path -Parent $assemblyPath)) | Out-Null
Add-Type -LiteralPath (Join-Path $PSScriptRoot 'WithTypeCredentialWriter.cs') -OutputAssembly $assemblyPath -OutputType Library
