#requires -Version 7.4
[CmdletBinding()]
param([string]$OutputDirectory = (Join-Path $PSScriptRoot '../target/windows-preflight'))

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-StrictMode -Version Latest
if (!$IsLinux) { throw 'This experimental cross-link check is for Linux. On Windows run windows-build.ps1.' }

$cc = (Get-Command clang -CommandType Application | Select-Object -First 1).Source
$null = Get-Command ld.lld, llvm-readobj, x86_64-w64-mingw32-windres -CommandType Application
$gccLib = Split-Path -Parent (& x86_64-w64-mingw32-gcc -print-libgcc-file-name)
$flags = @('--target=x86_64-w64-windows-gnu', '-march=x86-64-v3', '-O1', '-ffp-contract=off')
$out = (New-Item -ItemType Directory -Force -Path $OutputDirectory).FullName
$temp = (New-Item -ItemType Directory -Path (Join-Path $out "cross-$([guid]::NewGuid())")).FullName

function Test-Link([string]$Entry, [string]$Name, [string[]]$Libraries) {
    $ir = Join-Path $temp $Entry
    & blood build $Entry --release --emit ir --target windows-x64 -o $ir
    Push-Location -LiteralPath $ir
    try {
        $manifest = Get-Content -LiteralPath MANIFEST.txt
        if ($manifest -notcontains 'target: x86_64-pc-windows-msvc') { throw "Unexpected target for $Entry" }
        $shards = @(Get-ChildItem -File -Filter '*.ll' | Select-Object -ExpandProperty Name)
        & $cc @flags -Wno-override-module -c @shards

        $defines = @()
        $index = 0
        foreach ($line in $manifest) {
            if ($line -match '^native-cflags: (.+)$') {
                $defines = @(($Matches[1] -split ' ') -match '^-D')
            } elseif ($line -match '^native-src: (\S+) ') {
                $src = $Matches[1]
                $extra = @()
                if ($src.EndsWith('/d3d12_win.c')) { $extra = @('-include', (Join-Path $temp 'd3d12-mingw.h')) }
                $index++
                & $cc @flags @defines @extra -std=c23 -D_WIN32_WINNT=0x0A00 -c $src -o "native-$index.o"
            }
        }
        & x86_64-w64-mingw32-windres -J res -O coff blood0.res manifest.o
        $objects = @(Get-ChildItem -File -Filter '*.o' | Select-Object -ExpandProperty Name)
        $exe = Join-Path $temp $Name
        & $cc @flags -fuse-ld=lld "-L$gccLib" '-Wl,--stack,8388608' -o $exe @objects @Libraries `
            -lkernel32 -lsynchronization -lbcrypt -lws2_32 -lucrt
        $headers = & llvm-readobj --file-headers --coff-imports $exe
        if (!($headers -match 'Machine: IMAGE_FILE_MACHINE_AMD64\b')) { throw "Not x64: $Name" }
        Write-Host "$Name linked from $($shards.Count) IR shards and $index native sources."
        $headers -match '^\s*Name: .+\.dll$' | Write-Host
    } finally {
        Pop-Location
    }
}

Push-Location -LiteralPath (Join-Path $PSScriptRoot '..')
try {
    $adapter = @'
#include <windows.h>
#include <d3d12.h>
#include <d3d12sdklayers.h>
#undef ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart
#undef ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart
#define ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap,p) (heap)->lpVtbl->GetCPUDescriptorHandleForHeapStart((heap),(p))
#define ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(heap,p) (heap)->lpVtbl->GetGPUDescriptorHandleForHeapStart((heap),(p))
'@
    Set-Content -LiteralPath (Join-Path $temp 'd3d12-mingw.h') -Value $adapter
    Test-Link grab.main cue-helper.exe @('-luser32','-lshcore','-ldwmapi')
    Test-Link app.main blood-studio.exe @(
        '-ld3d12','-ldxgi','-ldwrite','-ldcomp','-ldwmapi','-limm32','-lole32','-loleaut32',
        '-ldxguid','-luser32','-lgdi32','-lshell32','-luuid','-lshcore'
    )
    foreach ($file in 'blood-studio.exe','cue-helper.exe') {
        [IO.File]::Move((Join-Path $temp $file), (Join-Path $out $file), $true)
    }
    Write-Host "Cross-link check only: $out. Use a native Windows build for distribution."
} finally {
    Pop-Location
    Remove-Item -LiteralPath $temp -Recurse -Force
}
