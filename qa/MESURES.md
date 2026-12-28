# Luma 0.3 sous Windows

## Consommation observée

Le 27 décembre 2026, sur Windows 11 avec un Ryzen 5 5600X et une GeForce RTX 3080 Ti. Chaque ligne présente 12 intervalles après 8 secondes de stabilisation. La mémoire est la médiane des relevés et le CPU la moyenne du pourcentage de l’ensemble des 12 processeurs logiques.

| Essai | Processus | WebView2 | Résidente privée | Engagée privée | CPU moyen |
| --- | ---: | ---: | ---: | ---: | ---: |
| [Connexion, exécutable livré](mesures/v03-livraison.csv) | 1 | 0 | 56,31 Mio | 127,32 Mio | 0,00 % |
| [Connexion, premier essai 0.3](mesures/v03.csv) | 1 | 0 | 58,29 Mio | 115,19 Mio | 0,13 % |
| [Connexion, deuxième essai 0.3](mesures/v03-deuxieme.csv) | 1 | 0 | 108,96 Mio | 175,54 Mio | 0,00 % |
| [Lecture locale 1080p, essai 0.3](mesures/v03-1080p.csv) | 1 | 0 | 203,66 Mio | 430,54 Mio | 0,28 % |

Le compteur Windows `WorkingSetPrivate` mesure la mémoire privée présente en RAM. La mémoire privée engagée peut être plus élevée. Les relevés excluent la mémoire vidéo, le travail du serveur et les autres applications. La résolution du compteur CPU explique les intervalles à zéro. L’écart entre les démarrages n’a pas été isolé. Aucun plafond mémoire ne peut être déduit de ces quelques séries.

Le lancement `--mesure` présente la fenêtre native de connexion pendant 40 secondes, sans restaurer le compte ni contacter le serveur. Le contrôle des modules a trouvé OpenGL et aucun libmpv ou WebView2. Les deux premiers essais proviennent de compilations intermédiaires de la 0.3, pendant les modifications des commandes du lecteur.

La vidéo est une mire animée H.264 de 40 secondes à 1 920 × 1 080, 24 images/s et environ 5 Mbit/s, sans piste audio. [Mesurer-Lecture.ps1](Mesurer-Lecture.ps1) génère le fichier avant le relevé. Le binaire de test Rust optimisé affiche l’interface et utilise le lecteur, le relais et le stockage hors ligne de la 0.3 en mode mémoire réduit. Le processus charge OpenGL et libmpv. Cet essai précède les derniers ajustements visuels du lecteur. Les mesures portent sur 12 intervalles durant la lecture, avec une mémoire résidente privée de 164,34 à 218,96 Mio. Les performances sur le NAS, avec transcodage, sous-titres ou un film 4K complet restent à mesurer.

## Reproduire les mesures de la 0.3

Depuis la racine du projet, une fois la version compilée et le moteur disponible dans `dist\moteur`, lancer ces commandes dans PowerShell. FFmpeg est requis pour créer la mire.

```powershell
$client = Start-Process -FilePath (Resolve-Path 'dist\0.3.0\Luma.exe').Path -ArgumentList '--mesure' -PassThru
.\qa\Mesurer.ps1 -ProcessId $client.Id -Samples 12 -Warmup 8 -Label 'Luma 0.3 repos'
$client.WaitForExit()
.\qa\Mesurer-Lecture.ps1
```

## Lecture des séries en 0.3.2

- Luma.exe, SHA-256 `51A1230F92F4518DD0DC32B23C8863C8A1E46FC91E0FA403A63FED9A9BA6CC92`
- Luma-Windows-x64.zip, SHA-256 `0B772D685F01427218FB0F94CCA680455E6E06F1A76B50501F29276D448B692F`
- Le paquet de publication utilise `$env:CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$env:USERPROFILE=/build"` avant `.\Construire.ps1 -Versionnee` pour garder le nom du profil Windows hors des chemins de compilation intégrés à l’exécutable.
- Les cinq entrées du ZIP correspondent aux fichiers de `dist\0.3.2`. Formatage et Clippy strict validés. Les 104 tests lancés avec `cargo test --release --locked -- --include-ignored --skip check_unclaimed_pin --test-threads=1` ont réussi. La demande d’un nouveau code Plex a été exclue.
- Le [test de lecture automatique](playback.rs) a lancé l’épisode 2 d’une saison fictive puis l’épisode 3. Windows a fourni le même identifiant de fenêtre visible pour les deux vidéos silencieuses. Le serveur simulé a reçu une progression distincte jusqu’au bout de chaque épisode. Le [test du lecteur](lecteur.rs) a aussi vérifié le passage manuel au suivant après une pause, la conservation du plein écran et du volume, le retour au début du nouveau fichier et l’arrêt par la commande de sortie.
- Les [tests de navigation](screens.rs) couvrent l’ouverture de la saison depuis l’accueil et la fiche, le retour aux autres saisons et le défilement jusqu’au 62ᵉ épisode. Les essais de pagination, de transition entre saisons et de sélection des téléchargements utilisent des données fictives. Le NAS personnel et sa latence n’ont pas été testés.

## Validation audio de la version 0.3.1

- Luma.exe, SHA-256 `439D582E878EFAA50E0345474F9840FC2117E81710F74FA11A2825A244D787D3`
- Luma-Windows-x64.zip, SHA-256 `14822A5B7EBBDE0240A0D38A63F5C65F11FF27D0DB9300F186197053CEB7BB41`
- Les cinq entrées du ZIP correspondent aux fichiers de `dist\0.3.1`. Formatage et Clippy strict validés. 92 tests réussis avec `cargo test --release --locked -- --include-ignored --skip check_unclaimed_pin --test-threads=1`. Seule la demande d’un nouveau code Plex a été exclue.
- Le [test audio](audio.rs) mesure la sortie PCM de libmpv avec des signaux isolés. En AC3 5.1, le signal central de crête 4 095 atteint 5 791 à gauche et à droite, en phase. Les essais couvrent également le centre en AAC 5.1 et FLAC 7.1, une voie latérale en E-AC3, la séparation stéréo, le limiteur de crêtes et la sortie native à six canaux.
- Un essai silencieux sous Windows a confirmé la sortie WASAPI stéréo à 48 kHz à partir d’une piste AC3 5.1. Ces mesures sur des signaux de test ne permettent pas d’évaluer le mixage d’un film particulier.

## Validation de la version 0.3.0

- Luma.exe, SHA-256 `DBA527E648D78C587CB7F30A03BB16B1FC5C7391BC628DDE6734781A039B267F`
- Luma-Windows-x64.zip, SHA-256 `14042DF850E19EE4770B802D7E41346B3FD50E8309ECFB053EE4E2549E10DF33`
- Les cinq fichiers du ZIP ont été comparés aux fichiers de `dist\0.3.0` par SHA-256. Formatage, Clippy strict et 91 tests validés, y compris les essais facultatifs.
- Les simulations locales vérifient les opérations sur les listes, les permissions, le guide TV, les flux convertis et la reprise sur deux parties. Elles ne valident pas les droits du compte personnel ni un tuner physique.

---

# Historique des versions 0.1 et 0.2


## Résultats au repos

Mesures du 27 décembre 2026 sur l’écran de connexion local, avant l’association du compte. Les valeurs de mémoire sont les médianes de 12 relevés par série. Le CPU est la moyenne des pourcentages par intervalle, sur l’ensemble des 12 processeurs logiques.

| Exécutable et série | Processus | Dont WebView2 | Mémoire résidente privée | CPU moyen |
| --- | ---: | ---: | ---: | ---: |
| [Luma 0.1 de référence](mesures/avant.csv) | 19 | 18 | 218,68 Mio | 0,86 % |
| [Luma 0.2 livré, au démarrage après stabilisation](mesures/final.csv) | 1 | 0 | 58,47 Mio | 0,14 % |
| [Luma 0.2 livré, après interaction](mesures/final2.csv) | 1 | 0 | 60,56 Mio | 0,17 % |

Les deux séries de la version livrée proviennent du même lancement. Par rapport à la référence, les médianes de mémoire résidente privée ont baissé de 73,3 % et 72,3 %. Les chiffres décrivent cette machine et cet écran. Les valeurs CPU sont faibles et sensibles aux mouvements de souris, à la précision des compteurs et à l’activité des autres logiciels.

Le premier exécutable de développement natif avait donné [114,84 Mio](mesures/apres.csv) puis [114,60 Mio](mesures/apres2.csv) sur un autre lancement avant les dernières modifications. L’écart entre les deux lancements natifs n’a pas été isolé. Il serait imprudent de l’attribuer à un changement précis du code ou de garantir un plafond de 61 Mio.

## Protocole

- Windows 11 Professionnel 10.0.26200, Ryzen 5 5600X, 6 cœurs et 12 processeurs logiques, GeForce RTX 3080 Ti. Compilation Rust optimisée pour Windows x64, fenêtre de 1 280 × 810 points logiques.
- Référence interne au projet avec trois vues WebView2 créées par Luma 0.1. L’écran de connexion local était sélectionné, le volet du service distant pointait sur `about:blank` et la copie de mesure se fermait automatiquement. Aucun chargement de Plex Web. Le client officiel de Plex est hors du périmètre de cette comparaison.
- La version native utilise egui et OpenGL. Dans le processus livré, la vérification des modules avant lecture a retrouvé OpenGL sans WebView2 ni libmpv. Le moteur vidéo se charge à la première lecture et peut rester chargé ensuite.
- [Mesurer.ps1](Mesurer.ps1) additionne la mémoire résidente privée du processus et de ses descendants à partir du compteur Windows `WorkingSetPrivate`. Cela évite de compter plusieurs fois la mémoire partagée. La colonne distincte `PrivateMiB` des fichiers CSV correspond à la mémoire privée engagée. La mémoire vidéo n’est pas incluse.
- Chaque intervalle comprend une pause d’une seconde et le temps de collecte. La colonne `Seconds` indique sa durée réelle. La charge CPU est issue du delta de `TotalProcessorTime`, divisé par cette durée et le nombre de processeurs logiques. La série finale initiale démarre après 10 secondes. Le second relevé intervient après vérification de la fenêtre, avec 3 secondes d’attente supplémentaires.
- L’accès à un serveur personnel, la navigation dans une grande bibliothèque réelle et la consommation en lecture vidéo prolongée restent à mesurer. Les tests fonctionnels du moteur utilisent des fichiers synthétiques silencieux et un serveur local de test.

## Refaire une mesure de la 0.2

Depuis la racine du projet, en laissant Luma seul sur l’écran à étudier, sans déplacer la souris durant la mesure, lancer ces commandes dans PowerShell.

```powershell
$client = Get-Process -Name Luma | Where-Object Path -eq (Resolve-Path 'dist\Luma.exe').Path
.\qa\Mesurer.ps1 -ProcessId $client.Id -Samples 12 -Warmup 10 -Label 'Luma 0.2'
```

## Budgets de mémoire

| Poste | Standard | Réduit |
| --- | ---: | ---: |
| Cache d’illustrations du serveur | 32 Mio | 16 Mio |
| Taille maximale d’une affiche | 300 × 450 | 224 × 336 |
| Coût de 48 affiches en RGBA à la taille maximale | 24,72 Mio | 13,78 Mio |
| Lecture anticipée du flux compressé | 64 Mio | 24 Mio |
| Retour arrière en mémoire | 8 Mio | 4 Mio |

Les deux modes conservent le décodage matériel lorsqu’il est disponible et activé. Ces budgets ne comprennent ni les images vidéo décodées, ni le pilote graphique, ni les autres allocations du processus.

## Version 0.2 contrôlée

- Luma.exe 0.2.0, SHA-256 `28B62E1772CD16265B1F6E6AA8651C0571427DCBA770C6E567A333E87FDBD5E5`
- Luma-Windows-x64.zip, SHA-256 `145DCAA1D078666DE58609E6E55CB5EBBBDB19A1FEAA18E72E241D9066E50BBA`
- Les empreintes des cinq entrées du ZIP ont été comparées à celles des fichiers dans `dist`. Les 44 tests, dont la séquence de lecture et les captures natives avec données de démonstration, ont réussi. Le contrôle Clippy strict et le formatage ont réussi.
