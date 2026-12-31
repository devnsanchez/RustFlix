# RustFlix 1.3.1 sur connexion irrégulière

Le 31 décembre 2026, comparaison des réglages de RustFlix 1.3.0 et 1.3.1 avec le moteur libmpv 0.42.0 livré sous Windows x64. La vidéo MP4 synthétique utilise H.264 à 12 Mbit/s et une piste AAC silencieuse. Les sorties audio et vidéo sont nulles. Le décodage est logiciel. Aucun compte Plex ni média personnel n’intervient.

## Protocole

Le serveur HTTP local fournit jusqu’à 12 Mio/s. Pour éviter qu’une avance importante de la pile TCP locale ne masque la coupure, le serveur limite ses envois à 1 Mio au-delà des paquets lus par le démultiplexeur. La position de ces paquets provient d’un index du MP4 et du champ `cache-end` du moteur. La source suspend l’envoi à 6 s de lecture, puis reprend au même endroit. Les deux profils ont le même débit, la même fenêtre et le même point de coupure dans chaque paire.

Un gel correspond à un intervalle d’au moins 350 ms sans progression de `time-pos` après le démarrage. La pause de remplissage est mesurée séparément avec `paused-for-cache`. Le pic de cache correspond à `demuxer-cache-state/total-bytes`. Il comprend aussi les paquets conservés pour le retour arrière. Il exclut le reste de la mémoire du processus.

## Résultats

| Profil et scénario | Paires | Avance à la coupure, avant → après | Gel médian, avant → après | Pic de cache, avant → après |
| --- | ---: | ---: | ---: | ---: |
| Standard, coupure de 13,5 s | 3 | 10,04 → 30,00 s | 3,076 → 0 s | 22,69 → 52,13 Mio |
| Réduit, coupure de 9,5 s | 2 | 6,00 → 12,04 s | 3,030 → 0 s | 12,82 → 21,63 Mio |

En mode standard, les trois coupures déclenchent chacune une pause de remplissage avec les anciens réglages (médiane de 3,008 s). Aucune pause avec les nouveaux. Dans trois paires sans coupure, aucun gel dans les deux profils et une première progression médiane à 93 puis 96 ms.

Ces essais mesurent le lecteur avec une réserve déjà constituée. Le débit réel, le temps de conversion du serveur, les recherches dans la vidéo et le rendu graphique peuvent modifier les résultats. Sur la boucle locale sans limite de transport, la première comparaison ne montrait aucun gel dans les deux cas.

## Limites de mémoire

| Source | Standard | Réduit |
| --- | ---: | ---: |
| Vidéo à la demande à distance ou via le relais Plex | 30 s, 128 Mio | 12 s, 24 Mio |
| Réseau local, hors ligne et télévision en direct | 10 s, 64 Mio | 6 s, 24 Mio |
| Retour arrière | 8 Mio | 4 Mio |
| Affiches | 32 Mio | 16 Mio |

La lecture anticipée s’arrête quand le moteur atteint la durée cible ou son budget de paquets compressés. Un titre à débit élevé peut donc avoir moins de secondes en réserve. La qualité choisie reste inchangée.
