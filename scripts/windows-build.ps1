#requires -Version 7.2
[CmdletBinding()]
param(
    [string]$OutputDirectory = (Join-Path $PSScriptRoot '../target'),
    [string]$BinaryDir,
    [string]$FFmpegBin,
    [string]$VoskBin,
    [string]$VoskModel,
    [ValidatePattern('^[A-Za-z]{2,3}([-_][A-Za-z0-9]{2,8})*$')]
    [string]$VoskLocale,
    [string]$VCRuntimeDir
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

function Invoke-Blood {
    & blood @args
    if ($LASTEXITCODE) { throw "blood $args failed ($LASTEXITCODE)" }
}

function Resolve-Directory([string]$Path) {
    $dir = Get-Item -LiteralPath $Path
    if (!$dir.PSIsContainer) { throw "Expected a directory: $Path" }
    return $dir.FullName
}

function Copy-Image([string]$Source, [string]$Destination) {
    $image = Get-Item -LiteralPath $Source
    $target = Join-Path $Destination $image.Name
    if (Test-Path -LiteralPath $target) { return }

    $headers = & llvm-readobj --file-headers --coff-imports $image.FullName
    if ($LASTEXITCODE -or !($headers -match 'Machine: IMAGE_FILE_MACHINE_AMD64\b') -or
        !($headers -match 'IMAGE_FILE_EXECUTABLE_IMAGE\b') -or !($headers -match 'Magic: 0x20B\b') -or
        [bool]($headers -match 'IMAGE_FILE_DLL\b') -ne ($image.Extension -eq '.dll')) {
        throw "Expected a Windows x64 PE image: $Source"
    }
    Copy-Item -LiteralPath $image.FullName -Destination $target
    foreach ($line in $headers) {
        if ($line -notmatch '^\s*Name: (.+\.dll)\s*$') { continue }
        $name = $Matches[1]
        if ($name -notmatch '^[A-Za-z0-9_+.-]+\.dll$') { throw "Unexpected import '$name' in $Source" }
        if ($name -match '^(api|ext)-ms-win-' -or $systemDlls -contains $name) { continue }
        $dll = Join-Path $image.DirectoryName $name
        if ($name -match '^(vcruntime|msvcp|concrt|vcomp)\d+') {
            if ($VCRuntimeDir) { $dll = Join-Path $VCRuntimeDir $name }
            if (!(Test-Path -LiteralPath $dll)) { throw "Missing $name. Supply the x64 release CRT directory via -VCRuntimeDir." }
        } elseif ($IsWindows -and (Test-Path -LiteralPath (Join-Path ([Environment]::SystemDirectory) $name))) {
            continue
        }
        if (!(Test-Path -LiteralPath $dll)) { throw "Unresolved import $name for $Source" }
        Copy-Image $dll $Destination
    }
}

$systemDlls = @(
    'advapi32.dll','bcrypt.dll','comctl32.dll','comdlg32.dll','crypt32.dll','d3d12.dll',
    'dcomp.dll','dwmapi.dll','dwrite.dll','dxgi.dll','gdi32.dll','imm32.dll','kernel32.dll',
    'msvcrt.dll','ntdll.dll','ole32.dll','oleaut32.dll','shell32.dll','shcore.dll',
    'shlwapi.dll','ucrtbase.dll','user32.dll','version.dll','winmm.dll','ws2_32.dll'
)

$null = Get-Command llvm-readobj -CommandType Application
if ($BinaryDir) {
    $BinaryDir = Resolve-Directory $BinaryDir
} elseif (!$IsWindows) {
    throw 'Build in an x64 Windows Developer PowerShell, or supply -BinaryDir with the two Windows executables.'
}
if ($FFmpegBin) { $FFmpegBin = Resolve-Directory $FFmpegBin }
if ($VoskBin) { $VoskBin = Resolve-Directory $VoskBin }
if ($VoskModel) {
    $VoskModel = Resolve-Directory $VoskModel
    if (!(Test-Path -LiteralPath (Join-Path $VoskModel 'am/final.mdl') -PathType Leaf) -and
        !(Test-Path -LiteralPath (Join-Path $VoskModel 'final.mdl') -PathType Leaf)) {
        throw 'Point -VoskModel at an extracted Vosk model, not its parent directory.'
    }
}
if ($VCRuntimeDir) {
    $VCRuntimeDir = Resolve-Directory $VCRuntimeDir
} elseif ($env:VCToolsRedistDir) {
    $VCRuntimeDir = Get-ChildItem -LiteralPath (Join-Path $env:VCToolsRedistDir 'x64') -Directory -Filter 'Microsoft.VC*.CRT' |
        Sort-Object Name -Descending | Select-Object -First 1 -ExpandProperty FullName
}

$out = (New-Item -ItemType Directory -Force -Path $OutputDirectory).FullName
$stage = (New-Item -ItemType Directory -Path (Join-Path $out "studio-$([guid]::NewGuid())")).FullName
Push-Location -LiteralPath (Join-Path $PSScriptRoot '..')
try {
    if (!$BinaryDir) {
        $cc = if ($env:BLOOD_CC) { $env:BLOOD_CC } else { 'clang.exe' }
        $version = (& $cc --version | Select-Object -First 1)
        if ($version -notmatch 'clang version (\d+)' -or [int]$Matches[1] -lt 19) {
            throw 'Blood UI uses C23; select Clang 19 or newer via BLOOD_CC.'
        }
        $null = Get-Command lld-link.exe -CommandType Application
        $bloodVersion = Invoke-Blood --version
        if ($bloodVersion -notmatch '^blood 0\.0\.22\b') { throw "Expected Blood 0.0.22; got $bloodVersion" }
        Invoke-Blood pkg fetch
        $BinaryDir = (New-Item -ItemType Directory -Path (Join-Path $stage 'bin')).FullName
        Invoke-Blood build app.main --release --target windows-x64 -o (Join-Path $BinaryDir 'blood-studio.exe')
        Invoke-Blood build grab.main --release --target windows-x64 -o (Join-Path $BinaryDir 'cue-helper.exe')
    }

    $bundle = (New-Item -ItemType Directory -Path (Join-Path $stage 'Blood Studio')).FullName
    Copy-Image (Join-Path $BinaryDir 'blood-studio.exe') $bundle
    Copy-Image (Join-Path $BinaryDir 'cue-helper.exe') $bundle
    Copy-Item -LiteralPath 'assets' -Destination $bundle -Recurse -Force
    if (!(Test-Path -LiteralPath (Join-Path $bundle 'assets/ui/wallpaper-001.jpg'))) { throw 'Missing UI assets.' }

    $launcher = @('@echo off', 'setlocal DisableDelayedExpansion', 'set "BLOOD_STUDIO_ASSETS=%~dp0assets"', 'set "CUE_HELPER=%~dp0cue-helper.exe"')
    if ($FFmpegBin) {
        $tools = (New-Item -ItemType Directory -Path (Join-Path $bundle 'tools')).FullName
        foreach ($name in 'ffmpeg.exe','ffprobe.exe','ffplay.exe') {
            Copy-Image (Join-Path $FFmpegBin $name) $tools
        }
        $launcher += 'set "PATH=%~dp0tools;%PATH%"'
    } else {
        Write-Warning 'The package requires ffmpeg, ffprobe and ffplay on PATH. Supply -FFmpegBin to bundle them.'
    }
    if ($VoskBin) {
        $speech = (New-Item -ItemType Directory -Path (Join-Path $bundle 'speech')).FullName
        Copy-Image (Join-Path $VoskBin 'libvosk.dll') $speech
        $launcher += 'set "BLOOD_VOSK_LIBRARY=%~dp0speech\libvosk.dll"'
    }
    if ($VoskModel) {
        Copy-Item -LiteralPath $VoskModel -Destination (Join-Path $bundle 'model') -Recurse -Force
        $launcher += 'set "BLOOD_VOSK_MODEL=%~dp0model"'
    }
    if ($VoskLocale) { $launcher += "set `"BLOOD_VOSK_LOCALE=$VoskLocale`"" }
    $launcher += 'start "" "%~dp0blood-studio.exe" %*'
    [IO.File]::WriteAllText((Join-Path $bundle 'Start Blood Studio.cmd'), ($launcher -join "`r`n") + "`r`n", [Text.Encoding]::ASCII)

    $archive = Join-Path $out 'Blood-Studio-windows-x64.zip'
    $pending = Join-Path $stage 'bundle.zip'
    [IO.Compression.ZipFile]::CreateFromDirectory($bundle, $pending, [IO.Compression.CompressionLevel]::Optimal, $true)
    [IO.File]::Move($pending, $archive, $true)
    Write-Host "Built $archive"
} finally {
    Pop-Location
    Remove-Item -LiteralPath $stage -Recurse -Force
}
