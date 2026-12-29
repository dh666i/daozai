# Hardware-only WGC test. Default covers HDR and tone mapping. Use -SdrOnly on SDR displays.
param([switch]$SdrOnly)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$out = Join-Path $root 'target\recorder-capture-test'
& (Join-Path $root 'scripts\prepare-recorder.ps1') -OutputDirectory $out | Out-Null
$cache = Join-Path $root 'target\recorder-dependencies'
$exe = Join-Path $out 'test.exe'
& cl.exe /nologo /O2 /MT /EHsc /utf-8 /std:c++17 "/I$cache" "/Fo$out\test.obj" "/Fe$exe" (Join-Path $PSScriptRoot 'recorder_capture.cpp') d3d11.lib dxgi.lib windowsapp.lib user32.lib ole32.lib mf.lib mfplat.lib mfreadwrite.lib mfuuid.lib wmcodecdspuuid.lib
if ($LASTEXITCODE) { throw 'Cannot compile the capture test.' }
$options = @()
if ($SdrOnly) { $options += '--sdr-only' }
& python (Join-Path $PSScriptRoot 'recorder_capture.py') $exe @options
if ($LASTEXITCODE) { throw 'Recording verification failed.' }
