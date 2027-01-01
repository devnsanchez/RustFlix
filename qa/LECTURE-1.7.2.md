# RustFlix 1.7.2 et les interruptions de lecture à distance

Le 1er janvier 2027, deux interruptions de 37 secondes ont causé **13,43 secondes de gel cumulé en 1.7.1 et aucun gel en 1.7.2** sur notre vidéo de test 4K HEVC. La vidéo a gardé sa qualité d’origine. Ce résultat suppose que le serveur retrouve un débit suffisant pour reconstituer la réserve avant la coupure suivante.

## Ce qui a changé

En lecture à distance, le lecteur peut prendre jusqu’à 60 secondes d’avance en mémoire, contre 30 auparavant. Le réglage du démultiplexeur reste à 128 Mio de paquets en avance. Sur la mire 4K à 25,9 Mbit/s, la mémoire disponible pour ces paquets permettait environ 41 secondes d’avance. Le démarrage ne nécessite pas de remplir le tampon.

Le relais ne pouvait reprendre qu’une fois une même requête de lecture directe. Il peut maintenant reprendre quatre fois, en vérifiant à chaque fois la plage, la taille et la révision du fichier. Il exige que chaque réponse ait fourni de nouveaux octets. Sans identifiant de révision fiable, une lecture distante qui a déjà reçu des données dispose d’un second délai de lecture sur la même connexion en cas d’expiration. Le délai réseau du lecteur passe de 35 à 65 secondes à distance. Les limites de démarrage et d’immobilité du lecteur restent en place.

## Comparaison

| Essai | Avance à la première coupure, en secondes | Gel cumulé, en secondes | Pic du cache de paquets, en Mio |
| --- | ---: | ---: | ---: |
| 4K HEVC, deux suspensions de 37 s sans validateur | 30,04 → 41,08 | 13,427 → 0 | 101,71 → 136,05 |
| H.264, trois suspensions de 37 s | 30,00 → 60,02 | 20,115 → 0 | 52,07 → 96,14 |
| H.264, une suspension de 37 s sans validateur | 30,00 → 60,02 | 6,594 → 0 | 52,07 → 96,14 |
| H.264, trois fermetures de connexion sans arrêt du service | 30,00 → 60,02 | 0 → 0 | 52,13 → 96,15 |
| H.264, mode réduit, trois suspensions de 9 s | 12,04 → 12,04 | 0 → 0 | 21,63 → 21,63 |

Chaque case compare la 1.7.1 à la 1.7.2 sur le même scénario. Le pic inclut les paquets pour le retour arrière, réglé à 8 Mio en mode normal et 4 Mio en mode réduit. Le démultiplexeur peut dépasser légèrement sa cible en ajoutant un paquet entier. Les 136,05 Mio comprennent un pic de 128,29 Mio en avance. La mémoire totale du processus et la mémoire graphique ne sont pas mesurées.

Sans validateur sur la mire 4K, trois requêtes étaient nécessaires avant la correction. Une seule suffit sur la nouvelle version. Sur les trois fermetures forcées du flux H.264, le nombre de reprises avec vérification HTTP If-Range passe de deux à trois, au bon octet. La version précédente laissait le moteur rouvrir le flux après la deuxième rupture.

## Connexion stable

Sur deux paires de lectures 4K de 65 secondes sans coupure, la première progression mesurée est intervenue après 164 et 165 ms en 1.7.1, puis 162 et 166 ms en 1.7.2. Aucune pause de remplissage dans les deux versions. Des intervalles de mesure irréguliers ont dépassé 350 ms dans une lecture de chaque version. Ces essais ne permettent pas de conclure à un gain de fluidité sur une connexion stable.

## Lecture prolongée

La 1.7.2 a parcouru 18 minutes de contenu H.264 à vitesse triple en 6 minutes. Le serveur a fermé la connexion à 220, 500, 780 et 995 secondes de contenu, puis suspendu l’envoi pendant 8 secondes réelles à chaque fois. Le relais a repris les quatre fois au bon octet avec contrôle de la révision. Aucun gel ni pause de remplissage mesurés. Pic du cache de paquets de 97,04 Mio. Cet essai utilise un débit maximal de 20 Mio/s et une fenêtre de transport de 4 Mio.

## Protocole et limites

- Windows 11 x64, Ryzen 5 5600X, 32 Gio, libmpv 0.42.0. Relais RustFlix sur serveur HTTP local simulant une connexion distante, avec prise en charge des plages. Décodage logiciel, sorties audio et vidéo nulles. Aucun média personnel ni accès à un compte Plex.
- Mire MP4 HEVC 3840 × 2160 à 24 images/s, audio AAC silencieux. Coupures aux positions 20 et 80 secondes pendant 130 secondes de contenu. Débit de service maximal de 18 Mio/s, envois limités à 2 Mio au-delà des données démultiplexées. Tampon d’envoi du serveur réglé à zéro pour la première paire. La répétition avec tampon réseau normal et TCP_NODELAY donne aussi deux pauses de remplissage puis aucune, soit 13,22 s puis 0 s de pause. Deux retards d’échantillonnage de la référence rendent son temps total de gel moins précis sur cette répétition.
- Mire MP4 H.264 640 × 360 à 25 images/s, environ 12 Mbit/s, audio AAC silencieux. Débit maximal de 12 Mio/s et fenêtre de transport de 1 Mio, tampon TCP par défaut et TCP_NODELAY. Coupures à 15, 68 et 121 secondes sur 170 secondes de contenu, puis essais distincts sans validateur à 15 s, avec fermetures aux positions 15, 24 et 33 s, et en mode réduit à 9, 29 et 49 s.
- Relevé de la position environ toutes les 20 ms. Un gel correspond à un intervalle sans progression d’au moins 350 ms après le démarrage. La pause de remplissage est mesurée séparément par la propriété paused-for-cache. Le pic du cache vient de demuxer-cache-state/total-bytes. Une paire par ligne, sans extrapolation à tous les réseaux.
- Lors d’essais H.264 avec tampon d’envoi forcé à zéro, le serveur a parfois rechargé trop lentement. Avec 18,22 s d’avance au deuxième incident de 37 s, la version corrigée a gelé 18,35 s. Un essai en mode réduit a expiré. Sur une connexion durablement trop lente, diminuer le débit depuis la fiche du titre peut rester nécessaire.

Les tests du relais vérifient aussi le refus d’une révision différente, d’une réponse sans progrès et d’une cinquième reprise. Les réglages de mémoire des copies hors connexion, du réseau local et du direct sont conservés. Le transcodage sur un serveur réel, le rendu matériel et le réseau de chaque utilisateur restent à vérifier.
