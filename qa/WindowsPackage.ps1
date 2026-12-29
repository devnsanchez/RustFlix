#requires -Version 7.0
# Inspect the built files and MSI tables only. No installation or program launch.
param(
    [Parameter(Mandatory)][string]$Msi,
    [Parameter(Mandatory)][string]$Dist
)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$version = (Select-String -Path "$root\Cargo.toml" -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
$exe = Get-Item -LiteralPath (Join-Path $Dist 'RustFlix.exe')
$info = $exe.VersionInfo
if ($info.ProductName -cne 'RustFlix' -or $info.InternalName -cne 'RustFlix' -or
    $info.OriginalFilename -cne $exe.Name -or $info.ProductVersion -cne $version) {
    throw 'Identité Windows de RustFlix incorrecte.'
}
& "$root\tools\Assert-PublicExe.ps1" -Path $exe.FullName
$ico = [IO.File]::ReadAllBytes("$root\target\release\rustflix.ico")
$binary = [Text.Encoding]::Latin1.GetString([IO.File]::ReadAllBytes($exe.FullName))
$sizes = @(16,20,24,32,40,48,64,96,128,256)
if ([BitConverter]::ToUInt16($ico, 4) -ne $sizes.Count) { throw 'Icône Windows incomplète.' }
for ($i = 0; $i -lt $sizes.Count; $i++) {
    $entry = 6 + 16 * $i
    $size = [BitConverter]::ToInt32($ico, $entry+8)
    $offset = [BitConverter]::ToInt32($ico, $entry+12)
    $image = [Text.Encoding]::Latin1.GetString($ico, $offset, $size)
    if ($ico[$entry] -ne ($sizes[$i] % 256) -or $ico[$entry+1] -ne $ico[$entry] -or
        !$binary.Contains($image, [StringComparison]::Ordinal)) {
        throw "Image $($sizes[$i]) px absente de RustFlix.exe."
    }
}

$package = Get-Item -LiteralPath $Msi
if ($package.Name -cne "RustPilot-luma-$version-windows-x64.msi") { throw 'Nom MSI incompatible avec RustPilot.' }
$installer = New-Object -ComObject WindowsInstaller.Installer
$db = $null
try {
    $db = $installer.OpenDatabase($package.FullName, 0)
    function Assert-RustFlixTable([string]$Query, [string]$Expected) {
        $view = $db.OpenView($Query)
        try {
            $view.Execute()
            $row = $view.Fetch()
            if (!$row -or $row.StringData(1) -cne $Expected -or $view.Fetch()) {
                throw "Table MSI incorrecte pour $Query"
            }
        } finally {
            $view.Close()
            $null = [Runtime.InteropServices.Marshal]::FinalReleaseComObject($view)
        }
    }
    Assert-RustFlixTable 'SELECT `Value` FROM `Property` WHERE `Property` = ''ProductName''' 'RustFlix'
    Assert-RustFlixTable 'SELECT `Value` FROM `Property` WHERE `Property` = ''ProductVersion''' $version
    Assert-RustFlixTable 'SELECT `Value` FROM `Property` WHERE `Property` = ''UpgradeCode''' '{E046A193-0F9F-54B1-9125-036BF59A6140}'
    Assert-RustFlixTable 'SELECT `Value` FROM `Property` WHERE `Property` = ''ARPPRODUCTICON''' 'RustFlix.ico'
    Assert-RustFlixTable 'SELECT `DefaultDir` FROM `Directory` WHERE `Directory` = ''INSTALLFOLDER''' 'RustFlix'
    Assert-RustFlixTable 'SELECT `FileName` FROM `File` WHERE `File` = ''Exe1''' 'RustFlix.exe'
    function Assert-RustFlixNotice($Id, $Name, $Source, $Directory) {
        # Compare the source with the MSI's own record for each unversioned file.
        # FileHash is an integrity check for packaging, independent of signing.
        $reference = $installer.FileHash((Resolve-Path -LiteralPath $Source).Path, 0)
        $view = $db.OpenView(('SELECT `FileName`,`Component_` FROM `File` WHERE `File` = ''{0}''' -f $Id))
        try {
            $view.Execute()
            $row = $view.Fetch()
            if (!$row -or ($row.StringData(1) -split '\|')[-1] -cne $Name -or $view.Fetch()) {
                throw "Notice MSI absente ou mal nommée pour $Name"
            }
            $component = $row.StringData(2)
        } finally {
            $view.Close()
            $null = [Runtime.InteropServices.Marshal]::FinalReleaseComObject($view)
        }
        Assert-RustFlixTable ('SELECT `Directory_` FROM `Component` WHERE `Component` = ''{0}''' -f $component) $Directory
        Assert-RustFlixTable ('SELECT `Feature_` FROM `FeatureComponents` WHERE `Component_` = ''{0}''' -f $component) 'App'
        # Per-user component with a registry key path, removed on uninstall.
        Assert-RustFlixTable ('SELECT `Attributes` FROM `Component` WHERE `Component` = ''{0}''' -f $component) '260'
        foreach ($i in 1..4) {
            Assert-RustFlixTable ('SELECT `HashPart{0}` FROM `MsiFileHash` WHERE `File_` = ''{1}''' -f $i,$Id) $reference.IntegerData($i)
        }
    }
    Assert-RustFlixNotice 'OriginalCodeMIT' 'LICENCE-APPLICATION.txt' "$root\LICENSE" 'INSTALLFOLDER'
    Assert-RustFlixNotice 'OfflineLicenses' 'LICENCES.txt' "$root\packaging\LICENCES.txt" 'INSTALLFOLDER'
    Assert-RustFlixNotice 'Exe2' 'DEMARRAGE.txt' "$root\packaging\DEMARRAGE.txt" 'INSTALLFOLDER'
    Assert-RustFlixNotice 'Exe4' 'ORIGINE.txt' "$root\packaging\ORIGINE.txt" 'Moteur'
    Assert-RustFlixNotice 'Exe5' 'LICENSE.LGPL' "$root\packaging\LICENSE.LGPL" 'Moteur'
    Assert-RustFlixTable 'SELECT `Target` FROM `Shortcut` WHERE `Name` = ''RustFlix''' '[#Exe1]'
    Assert-RustFlixTable 'SELECT `Icon_` FROM `Shortcut` WHERE `Name` = ''RustFlix''' 'RustFlix.ico'
    Assert-RustFlixTable 'SELECT `Value` FROM `Registry` WHERE `Component_` = ''PreserveStartup''' '"[#Exe1]"'
    Assert-RustFlixTable 'SELECT `Name` FROM `Registry` WHERE `Component_` = ''PreserveStartup''' 'RustFlix'
    Assert-RustFlixTable 'SELECT `Name` FROM `RemoveRegistry` WHERE `Component_` = ''RetireLumaStartup''' 'Luma Plex'
} finally {
    if ($db) { $null = [Runtime.InteropServices.Marshal]::FinalReleaseComObject($db) }
    $null = [Runtime.InteropServices.Marshal]::FinalReleaseComObject($installer)
}
Write-Output "RustFlix $version – programme, 10 icônes, guide, licence MIT et notices tierces vérifiés dans le MSI."
