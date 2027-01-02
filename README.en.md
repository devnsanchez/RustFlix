# <img src="assets/rustflix.svg" width="40" height="40" alt="" align="absmiddle"> RustFlix

[Français](README.md) · [Official site](https://devnsanchez.github.io/RustApps/en/#RustFlix) · [Discussions](https://github.com/devnsanchez/RustApps/discussions) · [Report a bug](https://github.com/devnsanchez/RustFlix/issues/new?template=bug.md) · [Contribute](CONTRIBUTING.md)

RustFlix is an independent Plex client for Windows x64. Browse a server you can access, resume an episode and download eligible media for offline viewing.

> **Windows x64** · [Release notes and installers](https://github.com/devnsanchez/RustFlix/releases/latest)
>
> Finish playback and transfers before updating. Use [RustApps](https://github.com/devnsanchez/RustApps/releases/tag/windows-87cbb5bc39df625fcf5f07f472d858b2e88d08e9) 1.2.39 or later to update RustFlix through its signed catalogue. The MSI has no Authenticode signature. Check each release’s SHA-256 checksum before running the MSI. A matching checksum alone does not establish publisher identity. If Windows warns you, stop and keep protection enabled.

![Fictional series Rivages with the second episode ready to resume at 15 minutes and 41 seconds.](docs/apercus/accueil.png)

## Switch videos during playback

![Rivages keeps playing below the episode list with playback controls and the Agrandir button](docs/apercus/bandeau-1280x810.png)

*Off-screen rendering with fictional data and an illustrative video frame. [View the narrow layout](docs/apercus/bandeau-820x566.png).*

Use the **top-left arrow** on the video to keep watching in the bottom bar while browsing or searching. In 1.7.1, start another film, episode, download or live channel from the catalogue. It replaces the queue and opens in the large player with your volume and mute settings intact. The previous and next buttons in the bar keep the player small. Pause, mute or change tracks in the queue, or select a position on the progress bar for seekable videos. Select the preview, the title or **Agrandir** to restore the large player. Use the **×** inside the player to stop playback, for example before switching profiles or servers.

## Live TV in 1.6.1

![All 37 free channels in RustFlix, including the search field and filters, before a server is selected](docs/apercus/television-sans-serveur.png)

With an unrestricted Plex profile, select **Parcourir → TV en direct** or open **TV en direct** from the server picker. The French-language channel list is built into RustFlix and works across servers without a DVR. Search by name, filter by category and select a channel to play it. Use the previous and next controls or **Ctrl + ←** and **Ctrl + →** to switch channels in catalogue order. Choose **Tuner Plex** for your server's existing DVR and guide.

Free channels stream directly from their providers over the Internet. Availability varies by region and programme. The selection covers part of French television and excludes subscription packages.

### Personal TNT playlist

![Example showing 25 TNT channel numbers from a fictional playlist. The counter shows recognized entries.](docs/apercus/television-tnt.png)

You can add any of the **25 free national channel numbers on mainland France’s TNT service**. Regional editions have no separate slots. The MSI does not include a TNT playlist. Only use streams your provider allows you to watch in a third-party player.

1. Create `%USERPROFILE%\Videos\RustFlix\TNT.m3u` as a UTF-8 file (up to 512 KiB). Put `#EXTM3U` on the first line.
2. For each channel, add a line such as `#EXTINF:-1 tvg-chno="1",TF1`. On the next line, enter the HTTPS address of the unencrypted HLS stream. It must end in `.m3u8` with no query parameters or credentials. RustFlix accepts only supported hosts. The number from 1 to 25 determines the displayed name.
3. After editing the file, reopen **TV en direct** or select **Actualiser** if visible. Recognised entries appear first in the grid and under **TNT**. Search by name or number and select a channel to open it in the native player.

The counter shows how many of the 25 slots are configured. Availability depends on the provider and is checked when playback starts. If the file is absent or no entries are recognised, RustFlix shows its 37 built-in channels.

## New in 1.5.1

Select the red logo to return home or to your downloads when offline. Use the side buttons on your mouse to go back and forward across pages, including when using the mini player. In the large player they skip back 10 seconds or ahead 30 seconds.

![Compact playback controls for a fictional episode of Rivages](docs/apercus/lecteur.png)

Select the gear icon to choose an audio track, subtitles, a chapter or playback speed, or download the title when available.

![Options menu showing the active tracks, chapter and speed](docs/apercus/options.png)

## New in 1.5.0

Use the arrows on the home page to choose what to resume. The play button below a thumbnail resumes the title directly. The image opens its details.

**Parcourir** brings together your libraries, viewing history, playlists and live TV. Choose the profile icon to switch profiles or servers.

![Browse menu with libraries and shortcuts on a fictional server](docs/apercus/parcourir.png)

**Réglages** has seven sections, including playback, audio and subtitles, and keyboard shortcuts. The player marks the active track and shows the remaining time at different playback speeds when the duration is known.

![Audio track selection and delay controls rendered off screen with fictional data](docs/apercus/audio.png)

## New in 1.4.0

Movie and series pages keep the whole poster in view and request a backdrop sized for your display. The page has a single Back button. Refresh sits next to Downloads at the top right.

Use **Ouvrir le dossier** on a completed download to select the file in Windows Explorer. Encrypted copies still require the authorized profile in RustFlix. Downloads of 16 MiB or more can use two connections when the server confirms both ranges belong to the same file revision.

The 3D logo plays once at startup for 1.5 seconds. Click or press a key to skip it. The animation follows the Windows motion setting.

## Remote playback in 1.7.3

For movies and shows on a remote Plex server, RustFlix buffers up to 90 seconds ahead, capped at 320 MiB of compressed packets. Playback starts before the buffer is full and keeps the selected quality. Reduced memory mode still limits the buffer to 12 seconds and 24 MiB.

For remote direct play, the relay can resume each request up to four times in any 60-second period. The server must confirm the byte range and file revision. Without a reliable validator, RustFlix can wait for more data on the same connection. The player allows up to 70 seconds for a remote refill. See the [playback tests](qa/LECTURE-1.7.3.md) in French. If available bandwidth stays below the video bitrate, choose a lower bitrate on the title page.

## Navigate the catalog in 1.3.0

Use the arrows on a home row to browse loaded titles. Choose **Tout voir** to open the full list. **Ctrl + F** and **Ctrl + K** select the search text. The cross clears it without leaving the current page.

Select a breadcrumb above a title to return directly to the series or search results. **…** shows earlier pages. On wide windows, **Haut de page** takes you back to the top of a long page.

## Explore a cast and crew

On a movie or episode page, scroll to **Distribution** (cast) or **Équipe** (crew). On a series page, choose **Distribution et détails** to jump past the seasons. Select a person to see their roles, biography and credits when Plex provides them. Use **Films**, **Séries** or **Mon serveur** to filter the filmography. Titles marked **Plex** open a catalog page where you can check your server or use the Watchlist. Restricted profiles only see server results in the filmography.

## Pick up an episode

1. Select **Mon serveur** (My server) to search your own libraries. **Tout Plex** (All Plex) also finds titles outside your server.
2. Open a season. In the example, **Reprendre l’épisode 2** resumes episode two at 15:41.
3. For an eligible download, check the local playback position when reconnecting. Comparing it with the server position is a manual step.

[See the narrow layout](docs/apercus/saison-compacte.png)

## Requirements and limits

You need a Plex account and access to a server. Remote resume and hardware decoding still need testing across configurations. On a shared PC, review offline copies before signing out.

## Give feedback without installing

In the [compact season view](docs/apercus/saison-compacte.png), where would playback resume? [Share your answer in RustApps Discussions](https://github.com/devnsanchez/RustApps/discussions) and mention **RustFlix**. English and French are both welcome.

Check the version in the release notes before testing an upgrade. For a code change, see the [build instructions in French](README.md#construire-et-vérifier) and the [contribution guide](CONTRIBUTING.md).

[Privacy](PRIVACY.md) · [Report a security issue privately](SECURITY.md) · [License](LICENSE)
