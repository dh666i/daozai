param([string]$OutputDirectory)
$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path $PSScriptRoot -Parent
if (-not $OutputDirectory) { $OutputDirectory = Join-Path $projectRoot 'target\recorder' }
$output = [IO.Directory]::CreateDirectory($OutputDirectory).FullName
$cache = [IO.Directory]::CreateDirectory((Join-Path $projectRoot 'target\recorder-dependencies')).FullName
# v1.3.4 and older updaters require these exact DLLs in the ZIP manifest.
$package = Join-Path $cache 'screenrecorderlib.7.0.1.nupkg'
$expected = '5032DB2821316391FE0322739D658BD8CE4EF059B02542E97B09FA1E47C04E84'
if (!(Test-Path -LiteralPath $package) -or (Get-FileHash -LiteralPath $package).Hash -ne $expected) {
    $temp = "$package.$([Guid]::NewGuid().ToString('N')).tmp"
    try {
        Invoke-WebRequest -UseBasicParsing -Uri 'https://api.nuget.org/v3-flatcontainer/screenrecorderlib/7.0.1/screenrecorderlib.7.0.1.nupkg' -OutFile $temp
        if ((Get-FileHash -LiteralPath $temp).Hash -ne $expected) { throw 'ScreenRecorderLib package checksum mismatch.' }
        Copy-Item -LiteralPath $temp -Destination $package -Force
    } finally {
        if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp }
    }
}

Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::OpenRead($package)
$library = Join-Path $output 'ScreenRecorderLib.dll'
try {
    [IO.Compression.ZipFileExtensions]::ExtractToFile($zip.GetEntry('build/x64/ScreenRecorderLib.dll'), $library, $true)
    [IO.Compression.ZipFileExtensions]::ExtractToFile($zip.GetEntry('LICENSE'), (Join-Path $output 'ScreenRecorderLib-LICENSE.txt'), $true)
} finally { $zip.Dispose() }

$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$vsRoot = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (!$vsRoot) { throw 'Visual C++ build tools are required to package the redistributable DLLs.' }
$crt = Get-ChildItem -Path (Join-Path $vsRoot 'VC\Redist\MSVC\*\x64\Microsoft.VC*.CRT') -Directory |
    Sort-Object { [version]$_.Parent.Parent.Name } -Descending | Select-Object -First 1
if (!$crt) { throw 'Visual C++ redistributable files are missing from the build tools.' }
foreach ($name in @('msvcp140.dll', 'concrt140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll')) {
    Copy-Item -LiteralPath (Join-Path $crt.FullName $name) -Destination $output -Force
}

# nvEncodeAPI.h is only used at build time. NVENC is supplied by the Windows driver.
$header = Join-Path $cache 'nvEncodeAPI.h'
$expectedHeader = '4677A397E3EC5300A6B38BF49CBA42BB63A922AB26F24BC63A05ED08857CBA16'
if (!(Test-Path -LiteralPath $header) -or (Get-FileHash -LiteralPath $header).Hash -ne $expectedHeader) {
    $temp = "$header.$([Guid]::NewGuid().ToString('N')).tmp"
    try {
        Invoke-WebRequest -UseBasicParsing -Uri 'https://raw.githubusercontent.com/FFmpeg/nv-codec-headers/n12.2.72.0/include/ffnvcodec/nvEncodeAPI.h' -OutFile $temp
        if ((Get-FileHash -LiteralPath $temp).Hash -ne $expectedHeader) { throw 'NVENC header checksum mismatch.' }
        Copy-Item -LiteralPath $temp -Destination $header -Force
    } finally {
        if (Test-Path -LiteralPath $temp) { Remove-Item -LiteralPath $temp }
    }
}

$source = Join-Path $projectRoot 'helpers\recorder'
$exe = Join-Path $output 'DaozaiRecorder.exe'
& (Join-Path $vsRoot 'Common7\Tools\Launch-VsDevShell.ps1') -Arch amd64 -HostArch amd64 -SkipAutomaticLocation | Out-Null
$shader = Join-Path $cache 'color_shader.h'
& fxc.exe /nologo /T cs_5_0 /E convert /O3 /Vn colorShader /Fh $shader (Join-Path $source 'color.hlsl')
if ($LASTEXITCODE -ne 0) { throw 'Failed to compile the recorder color shader.' }
$object = Join-Path $cache 'recorder.obj'
& cl.exe /nologo /O2 /MT /EHsc /utf-8 /std:c++17 "/I$cache" "/Fo$object" "/Fe$exe" (Join-Path $source 'main.cpp') d3d11.lib dxgi.lib windowsapp.lib user32.lib ole32.lib mf.lib mfplat.lib mfreadwrite.lib mfuuid.lib wmcodecdspuuid.lib /link /Brepro
if ($LASTEXITCODE -ne 0) { throw 'Failed to build DaozaiRecorder.exe.' }
& (Join-Path $PSScriptRoot 'check-runtime.ps1') -Executable $exe | Out-Null
Write-Output $exe
