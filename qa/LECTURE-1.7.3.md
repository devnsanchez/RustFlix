# RustFlix 1.7.3 et les longues lectures à distance

Le 2 janvier 2027, une interruption de 50 secondes sur une vidéo 4K a immobilisé la lecture pendant **8,87 secondes en 1.7.2 et 0 seconde en 1.7.3** dans les essais comparables. Sur une deuxième vidéo lue à vitesse accélérée, les six reprises ont abouti au bon octet, y compris après une heure de contenu.

Ces résultats concernent un serveur HTTP de test sur la même machine. Une coupure plus longue que la réserve, une machine saturée ou un débit durablement trop faible peuvent encore provoquer une pause. Les essais ne permettent pas d’identifier la cause d’une interruption sur un serveur Plex particulier.

## Vidéo 4K à vitesse normale

| Mesure | 1.7.2 | 1.7.3 |
| --- | ---: | ---: |
| Avance au début de la coupure | 41,125 s | 90,000 s |
| Immobilité de la position de lecture | 8,867 s | 0 s |
| Pause signalée par le moteur pour remplir le tampon | 8,785 s | 0 s |
| Pic des paquets en avance | 128,29 Mio | 281,10 Mio |
| Pic du cache de paquets, retour arrière compris | 136,05 Mio | 288,91 Mio |

La mire HEVC 3 840 × 2 160 à 24 images/s et 25,86 Mbit/s inclut une piste silencieuse. Le serveur a servi la même vidéo à un débit maximal de 18 Mio/s, avec une fenêtre de 2 Mio au-delà des données en cache. À 23 secondes de lecture, il a suspendu l’envoi pendant 50 secondes, sans fermer la connexion et sans fournir de validateur HTTP. Chaque essai a utilisé une seule requête et a dépassé 94 secondes de vidéo.

Le banc mesure la position et l’indicateur de remplissage de libmpv 0.42.0. Il compte comme gel un intervalle sans progression d’au moins 350 ms. Le plus grand intervalle entre deux mesures a été de 59 ms en 1.7.2 et de 44 ms en 1.7.3. Les pics concernent les paquets compressés. Ils ne mesurent pas la mémoire totale du processus ou de la carte graphique.

Un premier passage en 1.7.3 pendant plusieurs compilations a donné un résultat défavorable. Au début de la coupure, la réserve n’atteignait que 6,17 secondes. Le banc a mesuré 57,68 secondes de gel cumulé, dont 44,30 secondes pendant cette interruption. L’intervalle entre deux mesures a atteint 1,33 seconde. Le tableau utilise la répétition sans ces compilations.

## Six coupures sur 1 h 04 min 50 s de contenu

La mire H.264 de 160 × 90 à 8 images/s et 193,4 kbit/s permet de tester la durée de la réserve à vitesse ×24. Les délais réseau restent en temps réel. Le parcours a pris environ 162 secondes sur la version 1.7.3. Il ne reproduit donc pas une heure de connexion réelle. Le serveur limite le débit à 3 Mio/s et l’avance supplémentaire à 128 Kio. Les deux versions utilisent la même source avec un ETag fort et des plages HTTP.

Le serveur ferme le flux à 500, 1 200, 2 050, 2 800, 3 600 et 3 780 secondes de vidéo. Chaque fermeture entraîne une seconde d’interruption, sauf la cinquième qui dure 3,5 secondes, soit 84 secondes de vidéo à cette vitesse.

| Mesure | 1.7.2 | 1.7.3 |
| --- | ---: | ---: |
| Avance juste avant la cinquième coupure | 60,032 s | 90,112 s |
| Reprises du relais avec contrôle If-Range | 5 sur 6 | 6 sur 6 |
| Pause de remplissage cumulée en temps réel | 0,554 s | 0 s |
| Plus grand intervalle entre mesures | 64,6 ms | 114 ms |

En 1.7.2, la cinquième fermeture a épuisé les reprises du relais. Le moteur a rouvert la demande au bon octet, mais la réserve s’est vidée. En 1.7.3, seules les reprises des 60 dernières secondes comptent pour une même requête de lecture directe distante. La plage, la taille et la révision du fichier doivent correspondre et chaque réponse doit avoir fourni de nouvelles données. Les tests couvrent aussi le franchissement de la limite de 4 Gio.

Un deuxième parcours en 1.7.3 à vitesse ×12 a duré 324,35 secondes. La suspension à une heure de vidéo a duré sept secondes réelles, les cinq autres deux secondes chacune. Les six reprises ont demandé le bon octet avec contrôle de révision. Sur 15 837 mesures, aucune pause de remplissage ni aucun gel n’a été observé. L’intervalle maximal entre mesures a été de 27,3 ms.

Dans un essai séparé avec cinq coupures en moins de 17 secondes, le relais a limité les reprises à quatre puis le moteur a rouvert la demande au bon octet, sans pause mesurée. Une première exécution sous charge a subi une pause de 25,925 secondes et un écart de 5 709 octets entre les données envoyées par le serveur et la position demandée. Le banc ne permet pas de confirmer combien d’octets le relais avait reçus. La cause de cet écart reste inconnue.

## Quand le tampon finit par se vider

Un essai distinct a sollicité la boucle de lecture complète en mode mémoire réduite, avec une vidéo H.264 de 640 × 360 et une coupure de 54 secondes. Avec 4,56 secondes d’avance au moment de la coupure, la pause de remplissage a duré 49,61 secondes. Le lecteur a repris tout seul sur la même connexion et a dépassé 17 secondes de vidéo avant l’arrêt volontaire du test.

Le lecteur conserve la limite habituelle de 45 secondes sans mouvement. Lorsqu’il attend des données pour une vidéo à la demande distante, il peut laisser jusqu’à 70 secondes au moteur pour reprendre. Une fois la lecture repartie, le délai habituel s’applique de nouveau.

## Portée

Les essais utilisent des vidéos synthétiques, le décodage logiciel et des sorties audio et vidéo nulles. Deux épisodes fictifs de quatre et cinq secondes se sont enchaînés sur le même moteur, avec progression finale transmise pour chacun. Le rendu à l’écran, l’accélération matérielle et les conditions du réseau d’un serveur distant restent à vérifier.
