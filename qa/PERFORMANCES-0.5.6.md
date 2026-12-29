# RustFlix 0.5.6 · Mesures locales du 29 décembre 2026

## Périmètre

Référence 0.5.5 (`2da33dd`) et code optimisé de la 0.5.6, compilés en mode
`release` sur Windows x64, build 26200, Ryzen 5 5600X, 32 Gio de RAM, Rust
1.101.0 et egui 0.31.1. Les essais utilisent des données fictives, des fichiers
temporaires et des serveurs sur la boucle locale. Aucun compte Plex ni aucune
fenêtre du bureau ne sont nécessaires.

Les limites de cache, les dimensions des images, les réglages de lecture et les
formats de stockage restent inchangés. Les mesures portent sur les opérations
indiquées. Elles ne donnent ni la consommation totale de RustFlix, ni le temps
GPU, ni la cadence vidéo, ni le débit du serveur de l’utilisateur.

## Affichage d’une saison

Le test `bench_season_layout` mesure la durée de `Context::run` et de la mise
en page du catalogue en mémoire, à 1 280 × 810 points avec un pixel par point.
Seul le dernier épisode est en cours de lecture. Les 50 premières passes servent
à chauffer les caches. Trois comparaisons avant/après de 1 000 passes par cas
ont été alternées sur la même machine. Le tableau donne la médiane des trois
séries pour chaque percentile, en microsecondes.

| Épisodes | p50 avant | p50 après | p95 avant | p95 après | p99 avant | p99 après |
|---:|---:|---:|---:|---:|---:|---:|
| 24 | 75,9 | 72,7 | 291,9 | 199,0 | 668,8 | 674,7 |
| 480 | 168,9 | 68,5 | 650,4 | 140,1 | 2 436,5 | 544,1 |
| 2 400 | 736,8 | 67,9 | 2 241,2 | 176,0 | 6 998,4 | 532,4 |

Dans `src/catalog.rs` et `src/window.rs`, le résumé est maintenant associé
à la page immuable. Reprise, nombre d’épisodes vus, lien vers la série et
disponibilité de la lecture en file sont calculés une fois. Le cache ne garde
aucune copie d’un épisode. Les changements de page et les modifications de
données invalident le résumé.

Pour 2 400 épisodes, les médianes de chaque essai vont de 665,8 à 778,1 µs
avant et de 63,5 à 70,0 µs après. D’autres compilations étaient en cours.
Les maxima tous cas confondus atteignent 519,54 ms avant et 4,08 ms après.
Ces extrêmes sont sensibles à l’ordonnancement de Windows. Le faible écart sur
24 épisodes ne permet pas de conclure à un gain perceptible pour ce cas.

## Chargement du catalogue

Le test `season_round_trips` compte les appels au fournisseur de pages et
vérifie l’ordre et le nombre des épisodes renvoyés.

| Épisodes disponibles | Appels avant | Appels après |
|---:|---:|---:|
| 24 | 1 | 1 |
| 96 | 2 | 2 |
| 240 | 5 | 2 |
| 1 000 | 21 | 6 |

Dans `src/library.rs`, la première page reste limitée à 48 entrées. Quand
le serveur confirme la pagination et le total, les suivantes peuvent contenir
jusqu’à 192 entrées. La réponse brute peut donc être plus grande, dans la
limite de 16 Mio par réponse de `src/server.rs`. Le client revient à 48 si le
serveur plafonne la taille ou si une grande réponse est illisible. Un refus
d’accès demeure une erreur. Les économies dépendent du serveur.

Lorsque l’utilisateur change de page, `src/app.rs` empêche la poursuite de
la pagination des saisons et séries récentes devenues inutiles. Une requête
déjà transmise peut finir. La lecture automatique utilise sa propre file.

## Images et téléchargements

Sur `src/art.rs`, le banc isolé a alterné trois paires de séries, avec 15
passes de chauffe. Les JPEG de qualité 85 ont été préparés à partir de
`assets/nocturne.jpg` avant le chronométrage. Les octets ci-dessous sont
les allocations cumulées par opération, mesurées avec un compteur d’allocations.

| Opération | Mesures par série | Temps médian avant → après | Octets avant → après |
|---|---:|---:|---:|
| Consultation de 48 affiches en cache | 30 000 | 7,0 → 3,7 µs | 1 766 → 0 |
| Décodage JPEG 300 × 450 | 300 | 1,47 → 0,97 ms | 1 633 418 → 1 093 418 |
| Décodage JPEG 1 280 × 720 | 100 | 10,88 → 5,84 ms | 10 419 933 → 6 733 533 |

Les chemins sont consultés par référence. Les images RGB8 sont converties
directement en pixels egui. Les tests comparent les pixels au résultat de la
conversion précédente et vérifient la transparence et le budget commun des
affiches et bannières.

Dans `src/offline.rs`, le lecteur réseau transmet ses tampons au thread qui
écrit les fichiers et les récupère ensuite. Pour 67 108 981 octets synthétiques
en fragments de 8 ou 64 Kio, la nouvelle boucle a utilisé quatre tampons de
données contre respectivement 8 193 et 1 025 allocations de fragments.
Elle évite de recopier les 67 108 981 octets entre les deux threads. Le budget
est de 256 Kio par transfert pour ces tampons, deux blocs au plus en attente.
Les contrôles couvrent les derniers blocs incomplets et l’annulation du lecteur.

## Relais de lecture

Dans `src/relay.rs`, `src/stream.rs`, `src/offline_stream.rs` et
`src/transcode.rs`, les relais attendent une connexion ou un signal d’arrêt
avec Mio. Un essai isolé a comparé les anciennes attentes de 15 et 20 ms au
nouvel écouteur. Sur trois intervalles d’une seconde sans client après 100 ms
de stabilisation, l’ancienne boucle a retenté 11, 34 et 38 acceptations.
La nouvelle en a retenté zéro sur chacun des trois intervalles. Cette mesure
concerne uniquement l’écouteur local.

Le test complémentaire `bench_relay_range` valide les réponses HTTP 206
sur deux connexions locales successives par requête. Après dix essais de
chauffe, les médianes sur 100 requêtes allaient de 33,6 à 78,0 ms avant, et
valaient 53,1 ms sur la première série après. Le p95 approche 760 ms dans
les deux versions, proche du délai de fermeture du serveur simulé.
Le gain sur le temps complet de recherche dans une vidéo reste indéterminé.

## Reproduction et décision

Depuis la racine du dépôt, ces commandes exécutent les contrôles sans lancer
l’interface. Les deux bancs de temps sont exclus des tests ordinaires. Pour
la référence, reprendre uniquement les fonctions de mesure et les mêmes
données sur la version 0.5.5.

```powershell
cargo test --locked --release -- --skip window::screens::visual_check --skip player::controls::tests:: --skip playback::
cargo test --locked --release bench_season_layout -- --ignored --nocapture --test-threads=1
cargo test --locked --release bench_relay_range -- --ignored --nocapture --test-threads=1
cargo test --locked --release ffmpeg_decodes_progressive_loopback -- --ignored --test-threads=1
cargo clippy --locked --release --all-targets -- -D warnings
```

Sur la version 0.5.6, la sélection de tests du script de compilation a donné
181 réussites et aucun échec. Trois contrôles supplémentaires ont réussi.
Deux vérifient en mémoire les dimensions des commandes de lecture et les
bornes du curseur. Le troisième décode avec FFmpeg les 12 images attendues
d’un flux MKV local, sans fenêtre. Le formatage et Clippy strict ont réussi.

Les critères de conservation sont la réduction du travail mesuré, l’identité
des résultats et la réussite des tests fonctionnels. Aucun seuil de temps
absolu n’est imposé sur une machine chargée. Les tests de non-régression
portent sur les quantités déterministes. Les changements de présentation, de
pagination, de décodage, de transfert et de relais sont indépendants. Le
retour aux sources de référence ne nécessite pas de migration des données.
