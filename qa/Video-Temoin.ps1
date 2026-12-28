#Requires -Version 5.1
# Produit une vidéo locale silencieuse, sans compte Plex ni flux réseau.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$dir = Join-Path $root 'target\qa\lecteur'
New-Item -ItemType Directory -Force -Path $dir | Out-Null
$clip = Join-Path $dir 'minute.mp4'
$chapters = Join-Path $dir 'chapitres.ffmeta'
$captions = Join-Path $dir 'fr.srt'
$movie = Join-Path $dir 'horizon.mkv'
$utf8 = [System.Text.UTF8Encoding]::new($false)
[System.IO.File]::WriteAllText($chapters, @'
;FFMETADATA1
title=Horizon
[CHAPTER]
TIMEBASE=1/1000
START=0
END=672000
title=La veille
[CHAPTER]
TIMEBASE=1/1000
START=672000
END=1854000
title=Les premières lueurs
[CHAPTER]
TIMEBASE=1/1000
START=1854000
END=3020000
title=Au-delà des crêtes
[CHAPTER]
TIMEBASE=1/1000
START=3020000
END=4938000
title=La traversée
[CHAPTER]
TIMEBASE=1/1000
START=4938000
END=5400000
title=Le retour
'@, $utf8)
[System.IO.File]::WriteAllText($captions, @'
1
00:00:08,000 --> 00:00:13,000
Il reste encore un peu de nuit.

2
00:30:55,000 --> 00:31:00,000
Nous sommes presque au sommet.

3
01:22:20,000 --> 01:22:25,000
Voilà le chemin du retour.
'@, $utf8)

# Encoder une seule minute puis recopier les paquets pour limiter le coût.
ffmpeg -nostdin -v error -y -framerate 2 -i (Join-Path $root 'assets\horizon.jpg') `
    -vf 'crop=1280:720,format=yuv420p,loop=loop=-1:size=1:start=0' -t 60 `
    -c:v libx264 -preset veryfast -crf 18 -g 120 -bf 0 -threads 2 $clip
if ($LASTEXITCODE) { throw 'Échec de la création de la séquence.' }
ffmpeg -nostdin -v error -y -stream_loop 89 -i $clip `
    -f lavfi -i 'anullsrc=channel_layout=mono:sample_rate=24000' `
    -i $captions -f ffmetadata -i $chapters -map_metadata 3 -map_chapters 3 `
    -map 0:v -map 1:a -map 1:a -map 2:s -t 5400 -c:v copy -c:s srt `
    -c:a flac -frame_size 4608 -metadata:s:a:0 language=fra -metadata:s:a:1 language=eng `
    -metadata:s:s:0 language=fra -disposition:a:0 default -disposition:a:1 original `
    -disposition:s:0 0 $movie
if ($LASTEXITCODE) { throw 'Échec de la création du film témoin.' }
ffmpeg -nostdin -v error -y -i $movie -t 60 -map 0:a:0 -c:a flac (Join-Path $dir 'silence.flac')
if ($LASTEXITCODE) { throw 'Échec de la création de la piste silencieuse.' }
Get-Item -LiteralPath $movie
