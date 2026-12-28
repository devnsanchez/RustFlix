#requires -Version 7.0
$ErrorActionPreference = 'Stop'
Push-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
try {
    if (Test-Path -LiteralPath 'update-out') { throw 'Sortie déjà présente.' }
    & "$PSScriptRoot\Build-Public.ps1" -Test
    New-Item -ItemType Directory -Path 'update-out' | Out-Null
    Copy-Item -LiteralPath 'target/release/RustFlix.exe' -Destination 'update-out/RustFlix.exe'
    & "$PSScriptRoot\Assert-PublicExe.ps1" -Path 'update-out/RustFlix.exe'
    Copy-Item -LiteralPath 'packaging/DEMARRAGE.txt' -Destination 'update-out/DEMARRAGE.txt'
} finally {
    Pop-Location
}
