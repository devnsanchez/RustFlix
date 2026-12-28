#requires -Version 7.0
# Les fichiers à distribuer sont énumérés dans le manifeste WiX.
[CmdletBinding()]
param(
    [string]$Dist = (Join-Path $PSScriptRoot '..\update-out'),
    [string]$Output = (Join-Path $PSScriptRoot '..'),
    [string]$Wix,
    [string]$Archive
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$root = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$Dist = (Resolve-Path -LiteralPath $Dist).Path
$version = (Select-String -Path "$root\Cargo.toml" -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
if ($version -notmatch '^\d{1,3}\.\d{1,3}\.\d{1,5}$') { throw 'Version MSI invalide.' }
$target = Join-Path $root 'target'
$null = [IO.Directory]::CreateDirectory($Output)
$msi = Join-Path $Output "RustPilot-luma-$version-windows-x64.msi"
if (!(Test-Path -LiteralPath "$Dist\RustFlix.exe" -PathType Leaf)) { throw 'Programme absent.' }
& "$PSScriptRoot\Assert-PublicExe.ps1" -Path "$Dist\RustFlix.exe"
if (!$Wix) {
    # Utiliser la version validée de WiX sans modifier les outils globaux de la machine.
    $tools = Join-Path $target ("wix-ci-" + [guid]::NewGuid().ToString('N'))
    [void][IO.Directory]::CreateDirectory($tools)
    $zip = Join-Path $tools 'wix.nupkg'
    $url = 'https://api.nuget.org/v3-flatcontainer/wix/5.0.2/wix.5.0.2.nupkg'
    $sha256 = 'f30ef0c74e2a986126539c5780be93ac24e8136eaf723b1937b26272703ae173'
    Invoke-WebRequest -Uri $url -OutFile $zip -MaximumRetryCount 3
    if ((Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash -ne $sha256) {
        throw 'Empreinte du paquet NuGet WiX incorrecte.'
    }
    [IO.Compression.ZipFile]::ExtractToDirectory($zip, $tools)
    $wix = Join-Path $tools 'tools\net6.0\any\wix.dll'
    if (!(Test-Path -LiteralPath $wix -PathType Leaf)) { throw 'WiX absent du paquet.' }
}
# Seules les dépendances épinglées sont reprises, jamais le programme amont.
if (!$Archive) {
    $Archive = Join-Path $target 'runtime-8e5f7743.zip'
    if (!(Test-Path -LiteralPath $Archive)) {
        Invoke-WebRequest -Uri 'https://github.com/mpv-player/mpv/releases/download/v0.42.0/libmpv-v0.42.0-x86_64-w64-mingw32-lgpl.zip' -OutFile $Archive -MaximumRetryCount 3
    }
}
if ((Get-FileHash -LiteralPath $Archive).Hash -ne '8e5f77430efc53ef175804ba6618527e3af0448a0dcabf04d3cc72659d1a6fce') { throw 'Archive de dépendances incorrecte.' }
$zipFile = [IO.Compression.ZipFile]::OpenRead($Archive)
try {
    $engine = Join-Path $Dist 'moteur'
    $null = [IO.Directory]::CreateDirectory($engine)
    $files = @($zipFile.Entries | Where-Object Name -eq 'libmpv-2.dll')
    if ($files.Count -ne 1) { throw 'DLL manquante ou ambiguë.' }
    [IO.Compression.ZipFileExtensions]::ExtractToFile($files[0], "$engine\libmpv-2.dll", $true)
    if ((Get-FileHash -LiteralPath "$engine\libmpv-2.dll").Hash -ne '94fb87247732c59915cd59808bc582e843a71c22214b7b6c1e5563aa8149cef4') { throw 'Moteur non reconnu.' }
    Copy-Item -LiteralPath "$root\packaging\ORIGINE.txt","$root\packaging\LICENSE.LGPL" -Destination $engine
} finally { $zipFile.Dispose() }
$icon = Join-Path $target 'release\rustflix.ico'
if (!(Test-Path -LiteralPath $icon -PathType Leaf)) { throw "Construisez d’abord RustFlix avec Build-Public.ps1." }
& dotnet $Wix build "$PSScriptRoot\Windows.wxs" -arch x64 -d "Version=$version" -d "Root=$root" -d "Dist=$Dist" -d "Icon=$icon" -pdbtype none -o $msi
if ($LASTEXITCODE -or !(Test-Path -LiteralPath $msi)) { throw 'Échec de création du MSI.' }
& "$root\qa\WindowsPackage.ps1" -Msi $msi -Dist $Dist
Get-FileHash -LiteralPath $msi
