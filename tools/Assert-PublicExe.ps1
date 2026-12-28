#requires -Version 7.0
# Reject build-machine paths even when a crate or the linker bypasses rustc.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Path)
$ErrorActionPreference = 'Stop'
$bytes = [IO.File]::ReadAllBytes((Resolve-Path -LiteralPath $Path).Path)
if ($bytes.Length -lt 64 -or [BitConverter]::ToUInt16($bytes, 0) -ne 0x5A4D) {
    throw 'Exécutable Windows invalide.'
}
$pe = [BitConverter]::ToInt32($bytes, 60)
if ($pe -lt 64 -or $pe -gt $bytes.Length - 26 -or
    [BitConverter]::ToUInt32($bytes, $pe) -ne 0x4550 -or
    [BitConverter]::ToUInt16($bytes, $pe + 4) -ne 0x8664 -or
    [BitConverter]::ToUInt16($bytes, $pe + 24) -ne 0x20B) {
    throw 'Exécutable PE Windows x64 attendu.'
}

# Drive paths, UNC shares (except device paths such as named pipes) and
# Unix home directories. Do not copy matched private strings to the log.
$patterns = @(
    '[a-z]:[\\/](?![\\/])[^\\/\x00-\x1f]{1,255}[\\/]',
    '(?<!\\)\\\\[a-z0-9_-][a-z0-9._-]{0,253}\\[^\\\x00-\x1f]{1,255}\\',
    '(?<![\w./])/(?:home|users)/[^/\x00-\x1f]+/'
)
$pattern = [regex]::new(($patterns -join '|'), 'IgnoreCase,CultureInvariant')
function Assert-PublicStrings([string]$Text) {
    if ($pattern.IsMatch($Text)) {
        throw 'Distribution refusée. Chemin absolu de compilation ou de profil détecté dans le programme.'
    }
}

# ASCII covers the separators and drive prefixes of UTF-8 paths, including
# non-ASCII user names. Wide strings may start on either byte alignment.
Assert-PublicStrings ([Text.Encoding]::ASCII.GetString($bytes))
foreach ($offset in 0,1) {
    $count = $bytes.Length - $offset
    Assert-PublicStrings ([Text.Encoding]::Unicode.GetString($bytes, $offset, $count - ($count % 2)))
}
