#Requires -Version 5.1
# Native UI + libmpv + local range requests. The temporary clip has no audio.
$ErrorActionPreference = 'Stop'
Push-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
try {
    $bin = (cargo test --release --no-run --locked --message-format=json | ConvertFrom-Json | Where-Object { $_.profile.test -and $_.executable -and $_.target.name -eq 'RustFlix' } | Select-Object -First 1).executable
    if ($LASTEXITCODE -ne 0 -or !$bin) {throw 'Compilation des essais impossible.'}
    $dir = Join-Path (Get-Location) 'target\qa\mesure-lecture'
    $folder = Join-Path $dir 'luma-media-1'
    New-Item -ItemType Directory -Force -Path $folder | Out-Null
    $movie = Join-Path $folder 'content.bin'
    ffmpeg -nostdin -loglevel error -y -f lavfi -i 'testsrc2=size=1920x1080:rate=24' -t 40 -an -c:v libx264 -preset veryfast -b:v 5M -pix_fmt yuv420p -g 48 -threads 3 -movflags +faststart -f mp4 $movie
    if ($LASTEXITCODE) {throw 'Echec de la generation de la mire 1080p.'}
    $record = [ordered]@{
        schema='luma/offline/1'; added=1; id='1'; kind='movie'; title='Mesure locale 1080p';
        show=''; quality='1080p'; year=$null; season=$null; episode=$null
        duration=40000; offset=0; bytes=(Get-Item -LiteralPath $movie).Length
    }
    [IO.File]::WriteAllText((Join-Path $folder 'media.json'), ($record | ConvertTo-Json -Compress), [Text.UTF8Encoding]::new($false))
    $log = Join-Path $dir 'test.log'
    $errors = Join-Path $dir 'error.log'
    $saved = $env:LUMA_QA_MESURE
    try {
        $env:LUMA_QA_MESURE = '1080p'
        $p = Start-Process -FilePath ([IO.Path]::GetFullPath($bin)) -ArgumentList '--exact window::screens::visual_check --ignored --nocapture' -RedirectStandardOutput $log -RedirectStandardError $errors -PassThru
    } finally { $env:LUMA_QA_MESURE = $saved }
    Write-Output "Processus $($p.Id)"
    $result = & .\qa\Mesurer.ps1 -ProcessId $p.Id -Warmup 8 -Samples 12 -Label 'RustFlix H264 1080p'
    $modules = (Get-Process -Id $p.Id).Modules | Where-Object ModuleName -Match 'libmpv|webview|chrome|opengl32'
    $modules | ForEach-Object ModuleName
    if ($modules.ModuleName -notcontains 'libmpv-2.dll') {throw 'Moteur non charge.'}
    if (!$p.WaitForExit(48000)) {throw 'Le test ne se termine pas.'}
    $p.WaitForExit()
    Get-Content -LiteralPath $log
    if ($p.ExitCode -ne 0 -or !(Select-String -LiteralPath $log -SimpleMatch '1 passed' -Quiet)) {
        Get-Content -LiteralPath $errors
        throw 'Lecture incomplete.'
    }
    $result | Tee-Object -FilePath 'target\qa\v03-1080p.csv'
} finally {
    Pop-Location
}
