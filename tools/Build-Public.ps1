#requires -Version 7.0
# Compile every crate with neutral source paths, including generated bindings.
[CmdletBinding()]
param([switch]$Test)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path
$previous = $env:CARGO_ENCODED_RUSTFLAGS
Push-Location -LiteralPath $root
try {
    # CARGO_ENCODED_RUSTFLAGS keeps paths containing spaces in one argument.
    $flags = @()
    if ($previous) {
        $flags += $previous.Split([char]31)
    } elseif ($env:RUSTFLAGS) {
        $flags += $env:RUSTFLAGS.Trim() -split '\s+'
    }
    # rustc applies the last matching prefix. The specific paths come last.
    $prefixes = [ordered]@{}
    $prefixes[$HOME] = '/profile'
    if ($env:USERPROFILE) { $prefixes[$env:USERPROFILE] = '/profile' }
    $cargoHome = $env:CARGO_HOME ?? (Join-Path $HOME '.cargo')
    $rustupHome = $env:RUSTUP_HOME ?? (Join-Path $HOME '.rustup')
    $prefixes[[IO.Path]::GetFullPath($cargoHome, $root)] = '/cargo'
    $prefixes[[IO.Path]::GetFullPath($rustupHome, $root)] = '/rustup'
    $prefixes[$root] = '/luma'
    foreach ($path in $prefixes.Keys) {
        foreach ($form in @($path, $path.Replace('\','/'), "\\?\$path")) {
            $flags += "--remap-path-prefix=$form=$($prefixes[$path])"
        }
    }
    $env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
    $target = Join-Path $root 'target'
    if ($Test) {
        cargo test --release --locked --target-dir $target -- --skip window::screens::visual_check --skip player::controls::tests:: --skip playback::
        if ($LASTEXITCODE) { throw 'Tests de RustFlix en échec.' }
    }
    # Use the icon from this exact Cargo invocation, even with multiple
    # profiles, toolchains or cached OUT_DIRs on the same machine.
    $build = cargo build --release --locked --target-dir $target --bin RustFlix --message-format=json-render-diagnostics
    if ($LASTEXITCODE) { throw 'Compilation de RustFlix en échec.' }
    $icon = @($build | ForEach-Object { ConvertFrom-Json -InputObject $_ } |
        Where-Object { $_.reason -eq 'build-script-executed' } |
        ForEach-Object { Join-Path $_.out_dir 'rustflix.ico' } |
        Where-Object { Test-Path -LiteralPath $_ -PathType Leaf })
    if ($icon.Count -ne 1) { throw 'Icône RustFlix introuvable ou ambiguë.' }
    Copy-Item -LiteralPath $icon[0] -Destination "$target\release\rustflix.ico" -Force
    & "$PSScriptRoot\Assert-PublicExe.ps1" -Path "$target\release\RustFlix.exe"
} finally {
    $env:CARGO_ENCODED_RUSTFLAGS = $previous
    Pop-Location
}
