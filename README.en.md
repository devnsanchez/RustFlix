# <img src="assets/rustflix.svg" width="40" height="40" alt="" align="absmiddle"> RustFlix

[Français](README.md) · [Official site](https://devnsanchez.github.io/RustApps/en/#RustFlix) · [Discussions](https://github.com/devnsanchez/RustApps/discussions) · [Report a bug](https://github.com/devnsanchez/RustFlix/issues/new?template=bug.md) · [Contribute](CONTRIBUTING.md)

RustFlix is an independent Plex client for Windows x64. Browse a server you can access, resume an episode and download eligible media for offline viewing.

> **Windows x64** · [Release notes and installers](https://github.com/devnsanchez/RustFlix/releases/latest)
>
> Use the Windows MSI on the release page. RustApps 1.2.36 cannot validate the unsigned 1.6.0 installer. Check the release notes and SHA-256 checksum before running it. A matching checksum alone does not establish publisher identity. If Windows warns you, stop and keep protection enabled.

![Fictional series Rivages with the second episode ready to resume at 15 minutes and 41 seconds.](docs/apercus/accueil.png)

## Live TV in 1.6.0

![All 37 free channels in RustFlix, including the search field and filters, before a server is selected](docs/apercus/television-sans-serveur.png)

With an unrestricted Plex profile, select **Parcourir → TV en direct** or open **TV en direct** from the server picker. The French-language channel list is built into RustFlix and works across servers without a DVR. Search by name, filter by category and select a channel to play it. Use the previous and next controls or **Ctrl + ←** and **Ctrl + →** to switch channels in catalogue order. Choose **Tuner Plex** for your server's existing DVR and guide.

Free channels stream directly from their providers over the Internet. Availability varies by region and programme. The selection covers part of French television and excludes subscription packages.

## New in 1.5.1

Select the red logo to return home or to your downloads when offline. Use the side buttons on your mouse to go back and forward across pages. During playback they skip back 10 seconds or ahead 30 seconds.

![Compact playback controls for a fictional episode of Rivages](docs/apercus/lecteur.png)

Select the gear icon to choose an audio track, subtitles, a chapter or playback speed, or download the title when available. The arrow at the top left of the video stops playback and returns to the catalogue.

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

## Remote playback in 1.3.1

For on-demand playback over a remote Plex connection, RustFlix buffers up to 30 seconds in the background, capped at 128 MiB of compressed packets. Reduced memory mode limits this to 12 seconds and 24 MiB. On a direct stream, the relay can retry the missing bytes once if the server confirms the file is unchanged. For sustained bandwidth issues, choose a lower bitrate on the title page.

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
