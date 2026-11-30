[CmdletBinding()]
param(
    # Directory holding the built release executables: versadown.exe,
    # vd-cli.exe and vd-mcp-server.exe.
    [Parameter(Mandatory)]
    [string]$TargetReleaseDir,

    # Built portable root launcher (versadown-launcher.exe).
    [Parameter(Mandatory)]
    [string]$LauncherExe,

    # Output ZIP path. Defaults to artifacts\portable\VersaDown-Portable-x86_64-<version>.zip
    [string]$OutputZip
)

$ErrorActionPreference = 'Stop'

$projectRoot = Split-Path -Parent $PSScriptRoot
$sidecarName = 'aria2-next-x86_64-pc-windows-msvc.exe'
$sidecarSource = Join-Path $projectRoot "src-tauri\binaries\$sidecarName"
$videoToolsSource = Join-Path $projectRoot 'src-tauri\binaries\video-windows'
$noticesSource = Join-Path $projectRoot 'src-tauri\video-tool-notices'

$tauriConfig = Get-Content -LiteralPath (Join-Path $projectRoot 'src-tauri\tauri.conf.json') -Raw | ConvertFrom-Json
$version = $tauriConfig.version
if (-not $OutputZip) {
    $OutputZip = Join-Path $projectRoot ("artifacts\portable\VersaDown-Portable-x86_64-v{0}.zip" -f $version)
}

$requiredInputs = @(
    (Join-Path $TargetReleaseDir 'versadown.exe'),
    $LauncherExe,
    $sidecarSource
)
foreach ($requiredPath in $requiredInputs) {
    if (-not (Test-Path -LiteralPath $requiredPath -PathType Leaf)) {
        throw "Portable packaging input was not found: $requiredPath"
    }
}

$stageRoot = Join-Path $projectRoot 'artifacts\portable-stage'
$stage = Join-Path $stageRoot 'VersaDown'
if (Test-Path -LiteralPath $stageRoot) {
    Remove-Item -LiteralPath $stageRoot -Recurse -Force
}
$program = Join-Path $stage 'Program'
New-Item -ItemType Directory -Force -Path $program | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $program 'binaries') | Out-Null

# Portable root: launcher executable, activation marker and (runtime-created) Data.
Copy-Item -LiteralPath $LauncherExe -Destination (Join-Path $stage 'VersaDown.exe')
Set-Content -LiteralPath (Join-Path $stage 'portable') -Value '' -NoNewline

# Program: everything the application needs to run.
Copy-Item -LiteralPath (Join-Path $TargetReleaseDir 'versadown.exe') -Destination (Join-Path $program 'VersaDown.exe')
foreach ($toolName in @('vd-cli.exe', 'vd-mcp-server.exe')) {
    $tool = Join-Path $TargetReleaseDir $toolName
    if (Test-Path -LiteralPath $tool -PathType Leaf) {
        Copy-Item -LiteralPath $tool -Destination (Join-Path $program $toolName)
    }
}
Copy-Item -LiteralPath $sidecarSource -Destination (Join-Path $program "binaries\$sidecarName")
if (Test-Path -LiteralPath $videoToolsSource) {
    Copy-Item -LiteralPath $videoToolsSource -Destination (Join-Path $program 'binaries\video-windows') -Recurse
}
if (Test-Path -LiteralPath $noticesSource) {
    Copy-Item -LiteralPath $noticesSource -Destination (Join-Path $program 'video-tool-notices') -Recurse
}

New-Item -ItemType Directory -Force -Path (Split-Path -Parent $OutputZip) | Out-Null
if (Test-Path -LiteralPath $OutputZip) {
    Remove-Item -LiteralPath $OutputZip -Force
}
Compress-Archive -Path $stage -DestinationPath $OutputZip -CompressionLevel Optimal

# Checksums beside the archive, matching the release SHA256SUMS convention.
function Get-FileSha256 {
    param([Parameter(Mandatory)][string]$Path)
    $stream = [System.IO.File]::OpenRead($Path)
    $hasher = [System.Security.Cryptography.SHA256]::Create()
    try {
        return -join ($hasher.ComputeHash($stream) | ForEach-Object { $_.ToString('x2') })
    } finally {
        $hasher.Dispose()
        $stream.Dispose()
    }
}

$zipHash = Get-FileSha256 -Path $OutputZip
$checksumsPath = "$OutputZip.sha256"
Set-Content -LiteralPath $checksumsPath -Value "$zipHash  $(Split-Path -Leaf $OutputZip)" -NoNewline

Remove-Item -LiteralPath $stageRoot -Recurse -Force

Write-Host "Portable package: $OutputZip (SHA-256: $zipHash)"
