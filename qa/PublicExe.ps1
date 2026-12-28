#requires -Version 7.0
# Synthetic PE header and inert bytes only. No process or installer is started.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$guard = Join-Path $root 'tools\Assert-PublicExe.ps1'
$file = [IO.Path]::GetTempFileName()
try {
    function Test-PublicBytes([byte[]]$Data, [string]$Expected = '') {
        [IO.File]::WriteAllBytes($file, $Data)
        try {
            & $guard -Path $file
        } catch {
            if ($Expected -and $_.Exception.Message.StartsWith($Expected)) { return }
            throw
        }
        if ($Expected) { throw 'Le contrôle a accepté un exécutable de test non conforme.' }
    }
    $pe = [byte[]]::new(128)
    Test-PublicBytes $pe 'Exécutable Windows invalide'
    $pe[0] = 0x4D
    $pe[1] = 0x5A
    $pe[60] = 64
    Test-PublicBytes $pe 'Exécutable PE Windows x64 attendu'
    $pe[64] = 0x50
    $pe[65] = 0x45
    $pe[68] = 0x64
    $pe[69] = 0x86
    $pe[88] = 0x0B
    $pe[89] = 0x02
    $neutral = 'https://plex.tv/api/home/users /cargo/registry/src /luma/target/release \\.\pipe\sample'
    Test-PublicBytes ($pe + [Text.Encoding]::UTF8.GetBytes($neutral))
    # A table in the compiled graphics code contains four consecutive
    # backslashes. Its suffix is not the start of a UNC host.
    Test-PublicBytes ($pe + [Text.Encoding]::ASCII.GetBytes('\\\\5\[[\5\\\\'))
    foreach ($path in @(
        'X:\Users\Équipe de test\.cargo\registry\src',
        'x:/users/exemple/Documents/projet',
        'D:\a\projet\projet\target\build\source.rs',
        '\\serveur\partage\code\source.rs',
        '/home/exemple/build/project'
    )) {
        $wide = [Text.Encoding]::Unicode.GetBytes($path)
        Test-PublicBytes ($pe + [Text.Encoding]::UTF8.GetBytes($path)) 'Distribution refusée'
        Test-PublicBytes ($pe + $wide) 'Distribution refusée'
        Test-PublicBytes ($pe + [byte]0 + $wide) 'Distribution refusée'
    }
    Write-Output 'Contrôles des exécutables publics réussis.'
} finally {
    Remove-Item -LiteralPath $file -Force
}
