#Requires -Version 7.0
param([switch]$Versionnee)
$ErrorActionPreference = 'Stop'
Push-Location -LiteralPath $PSScriptRoot
try {
    & "$PSScriptRoot\tools\Build-Public.ps1"
    $dist = Join-Path $PSScriptRoot 'dist'
    $localDll = Join-Path $dist 'moteur\libmpv-2.dll'
    if ($Versionnee) {
        $manifest = cargo metadata --format-version 1 --no-deps --locked | ConvertFrom-Json
        $version = ($manifest.packages | Where-Object name -eq 'luma-plex').version
        if ($LASTEXITCODE -ne 0 -or $version -notmatch '^\d+\.\d+\.\d+$') { throw 'Version de RustFlix illisible.' }
        $dist = Join-Path $dist $version
    }
    $engine = Join-Path $dist 'moteur'
    $dll = Join-Path $engine 'libmpv-2.dll'
    $expectedDll = '94fb87247732c59915cd59808bc582e843a71c22214b7b6c1e5563aa8149cef4'
    New-Item -ItemType Directory -Force -Path $engine | Out-Null
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    if ($Versionnee -and !(Test-Path -LiteralPath $dll) -and (Test-Path -LiteralPath $localDll) -and (Get-FileHash -LiteralPath $localDll).Hash -eq $expectedDll) {
        Copy-Item -LiteralPath $localDll -Destination $dll
    }
    if (-not (Test-Path -LiteralPath $dll)) {
        $package = Join-Path $PSScriptRoot 'target\libmpv-0.42.0-lgpl.zip'
        $source = 'https://github.com/mpv-player/mpv/releases/download/v0.42.0/libmpv-v0.42.0-x86_64-w64-mingw32-lgpl.zip'
        Invoke-WebRequest -UseBasicParsing -Uri $source -OutFile $package
        if ((Get-FileHash -LiteralPath $package).Hash -ne '8e5f77430efc53ef175804ba6618527e3af0448a0dcabf04d3cc72659d1a6fce') {
            throw 'Archive libmpv incorrecte.'
        }
        $zip = [IO.Compression.ZipFile]::OpenRead($package)
        try {
            $files = @($zip.Entries | Where-Object Name -eq 'libmpv-2.dll')
            if ($files.Count -ne 1) { throw 'DLL introuvable dans le paquet libmpv.' }
            [IO.Compression.ZipFileExtensions]::ExtractToFile($files[0],$dll)
        } finally { $zip.Dispose() }
    }
    if ((Get-FileHash -LiteralPath $dll).Hash -ne $expectedDll) { throw 'Version de libmpv differente. Gardez une copie du moteur existant avant de le remplacer.' }
    $exe = Join-Path $dist 'RustFlix.exe'
    $binary = Join-Path $PSScriptRoot 'target\release\RustFlix.exe'
    if (-not (Test-Path -LiteralPath $exe) -or (Get-FileHash -LiteralPath $binary).Hash -ne (Get-FileHash -LiteralPath $exe).Hash) {
        Copy-Item -LiteralPath $binary -Destination $exe
    }
    Copy-Item -LiteralPath 'packaging\ORIGINE.txt','packaging\LICENSE.LGPL' -Destination $engine
    Copy-Item -LiteralPath 'packaging\DEMARRAGE.txt' -Destination $dist
    & "$PSScriptRoot\tools\Build-Installer.ps1" -Dist $dist -Output $dist
} finally {
    Pop-Location
}
