# <img src="assets/rustflix.svg" width="40" height="40" alt="" align="absmiddle"> RustFlix

<!-- rustapps-community -->
[English](README.en.md) · [Site officiel](https://devnsanchez.github.io/RustApps/#RustFlix) · [Discussions](https://github.com/devnsanchez/RustApps/discussions) · [Signaler un bug](https://github.com/devnsanchez/RustFlix/issues/new?template=bug.md) · [Contribuer](CONTRIBUTING.md)
<!-- /rustapps-community -->

RustFlix est un **client Plex indépendant pour Windows x64**. Parcourez les films et séries de votre serveur Plex, reprenez un épisode là où vous l’avez arrêté et téléchargez les épisodes disponibles pour les regarder hors ligne.

[Démarrer](#démarrer) · [TV en direct](#tv-en-direct-dans-la-version-161) · [Recommandations](#recommandations) · [Regarder une série](#regarder-une-série) · [Commandes du lecteur](#commandes-du-lecteur) · [Mode hors ligne](#hors-ligne-et-compte)

![Accueil de RustFlix avec la série fictive Rivages, à reprendre à 15 min 41 s](docs/apercus/accueil.png)

*Dans cet exemple, il reste 30 minutes à voir. **Reprendre à 15:41** relance l’épisode, **Détails** ouvre sa fiche et **Voir la saison** montre les autres épisodes.*

Pour lire vos médias, connectez votre compte Plex et sélectionnez un serveur auquel vous avez accès. **Mon serveur** limite la recherche à vos bibliothèques. **Tout Plex** permet aussi de trouver des titres à ajouter à la Watchlist, même si votre serveur ne les propose pas.

> **[Version stable 1.7.3 pour Windows x64](https://github.com/devnsanchez/RustFlix/releases/tag/windows-cd8a930f62e0feb2d0e818c46f9f1855efeca46a)** · Terminez vos lectures et transferts avant la mise à jour. Pour mettre à jour RustFlix depuis RustApps, utilisez [RustApps](https://github.com/devnsanchez/RustApps/releases/tag/windows-87cbb5bc39df625fcf5f07f472d858b2e88d08e9) 1.2.39 ou une version ultérieure. Le catalogue signé de RustApps valide ce MSI sans signature Authenticode. Vérifiez le SHA-256 de chaque MSI sur sa page de téléchargement. En cas d’alerte, arrêtez l’installation et gardez les protections Windows actives.
>
> Les [essais sur Windows Server 2025 x64](https://github.com/devnsanchez/RustFlix/actions/runs/53223128022) ont validé l’installation neuve et la mise à niveau depuis la 1.7.2 avec conservation d’un profil fictif. Les [mesures de mise en mémoire tampon](qa/LECTURE-1.7.3.md) utilisent un flux synthétique avec des interruptions contrôlées. La reprise sur serveur distant et le décodage matériel restent à vérifier. [Sécurité](SECURITY.md) · [Données personnelles](PRIVACY.md)

L’application utilise Rust, egui, OpenGL et libmpv. Elle communique directement avec Plex et le serveur, sans navigateur intégré. Le serveur peut être distant et le moteur de lecture est inclus.

### Changer de vidéo pendant la lecture

![Un épisode de Rivages reste visible au bas de la liste des épisodes, avec les commandes de lecture et le bouton Agrandir](docs/apercus/bandeau-1280x810.png)

*Rendu hors écran sur données fictives avec une image d’illustration dans le lecteur. [Voir le bandeau en petite fenêtre](docs/apercus/bandeau-820x566.png).*

Sélectionnez la **flèche en haut à gauche** de la vidéo pour afficher le lecteur en bas de RustFlix. Vous pouvez alors rechercher un film, parcourir une saison ou ouvrir les réglages pendant que la vidéo continue.

Depuis la version 1.7.1, choisissez **Lecture** ou **Reprendre** sur la fiche d’un autre film ou épisode, ouvrez une vidéo téléchargée ou lancez une chaîne. Le nouveau programme remplace la file en cours et s’ouvre dans le grand lecteur. Le volume et la sourdine sont conservés.

Dans le bandeau, **Précédent** et **Suivant** changent de titre ou de chaîne en gardant le lecteur réduit. Le bandeau permet aussi de mettre en pause et de couper le son. Sur une vidéo à la demande, sélectionnez un passage sur la barre de progression si le média le permet. Cliquez sur l’image, le titre ou **Agrandir** pour retrouver le grand lecteur. Utilisez la **croix du lecteur** pour arrêter la lecture, par exemple avant de changer de profil ou de serveur.

### TV en direct dans la version 1.6.1

![Les 37 chaînes gratuites de RustFlix, la recherche par nom, les catégories et le bouton Tuner Plex](docs/apercus/television.png)

Avec un profil Plex non restreint, ouvrez **Parcourir → TV en direct** ou cliquez sur **TV en direct** dans **Mes serveurs**. Retrouvez les mêmes chaînes sur tous vos serveurs, même si aucun tuner n’est configuré. Le catalogue est intégré à RustFlix. Seule la lecture nécessite une connexion au diffuseur.

Recherchez une chaîne par nom ou filtrez par catégorie. Sélectionnez sa carte pour la regarder dans le lecteur habituel. Utilisez les commandes précédente et suivante ou, dans le grand lecteur, **Ctrl + ←** et **Ctrl + →** pour changer de chaîne dans l’ordre du catalogue.

La [sélection de 37 chaînes francophones](docs/apercus/television-sans-serveur.png) comprend notamment France 24, BFMTV, TV5MONDE Info, Euronews et des télévisions locales. La disponibilité dépend du diffuseur, du pays et des droits de chaque programme. La sélection couvre une partie de la TNT et exclut les bouquets payants.

#### Liste TNT personnelle

![Exemple avec 25 numéros TNT dans une liste fictive. Le compteur indique les entrées reconnues.](docs/apercus/television-tnt.png)

Vous pouvez ajouter tout ou partie des **25 numéros nationaux de la TNT gratuite en France métropolitaine**. Les éditions régionales n’ont pas de numéro distinct. Le MSI ne fournit aucune liste TNT. Utilisez uniquement des flux que votre diffuseur vous autorise à lire dans un lecteur tiers.

1. Créez le fichier `%USERPROFILE%\Videos\RustFlix\TNT.m3u` en UTF-8 (512 Kio maximum). Écrivez `#EXTM3U` sur la première ligne.
2. Pour chaque chaîne, ajoutez une ligne comme `#EXTINF:-1 tvg-chno="1",TF1`, puis l’adresse HTTPS du flux HLS en clair sur la ligne suivante. L’adresse doit se terminer par `.m3u8`, sans paramètres ni identifiants. Seuls les hôtes pris en charge par RustFlix sont acceptés. Le numéro de 1 à 25 détermine le nom affiché.
3. Rouvrez **TV en direct** après chaque modification ou cliquez sur **Actualiser** si le bouton est visible. Les chaînes reconnues figurent en tête de grille et dans **TNT**. Recherchez un nom ou un numéro, puis sélectionnez la chaîne pour la lire dans le lecteur natif.

Le compteur indique combien de numéros sont configurés sur 25. La réception dépend du diffuseur et se vérifie à la lecture. Sans fichier ou si aucune entrée n’est reconnue, vous retrouvez les 37 chaînes intégrées.

### Navigation et lecteur dans la version 1.5.1

Cliquez sur le **logo rouge** en haut à gauche pour revenir en haut de l’accueil. Hors connexion, il ouvre les téléchargements. Les **boutons latéraux de la souris** permettent de revenir à la page précédente ou de retrouver la suivante, même si vous avez changé de rubrique.

![Commandes compactes du lecteur sur un épisode fictif de Rivages](docs/apercus/lecteur.png)

Dans le grand lecteur, les mêmes boutons permettent de **reculer de 10 secondes** ou **d’avancer de 30 secondes**. En mode réduit, ils parcourent de nouveau l’historique des pages. Les flèches de changement de titre s’affichent quand la file contient un titre précédent ou suivant.

![Menu Options du lecteur avec piste audio, sous-titres, chapitres, vitesse et téléchargement](docs/apercus/options.png)

La **roue dentée** ouvre les options disponibles pour le titre. La flèche de ce menu revient aux options.

### Nouveautés de la version 1.5.0

Pour **reprendre un épisode**, utilisez les flèches du grand bandeau pour choisir le titre, puis sélectionnez **Reprendre**. La barre de progression indique le temps restant. Dans **Continuer à regarder**, le bouton ▶ sous une vignette lance la lecture. La vignette ouvre la fiche.

**Parcourir** rassemble les bibliothèques, les reprises, l’historique, les listes de lecture et la TV. Les propriétaires peuvent aussi ouvrir l’activité du serveur. Le menu du profil affiche le serveur actif et permet de changer de profil ou de serveur.

![Menu Parcourir avec bibliothèques et accès rapides sur un serveur fictif](docs/apercus/parcourir.png)

Les **Réglages** se répartissent en sept rubriques. Pour retrouver les commandes du lecteur, ouvrez **Raccourcis**. **Retour** ramène à la page d’origine. La déconnexion se trouve dans **Compte et serveur**.

![Rubriques des réglages et options de lecture](docs/apercus/reglages.png)

**Pendant la lecture**, une coche indique la piste active. Les flèches permettent de parcourir les pistes, **Entrée** valide et **Échap** ferme le menu. Le menu de vitesse indique le temps de lecture restant à chaque vitesse lorsque la durée est connue.

![Pistes audio, audiodescription et réglage du décalage sur une vidéo fictive](docs/apercus/audio.png)

Les aperçus ont été rendus hors écran avec des données fictives.

### Nouveautés de la version 1.4.0

- Sur une fiche de film ou de série, la jaquette apparaît en entier. RustFlix adapte la résolution du fond à la taille de la fenêtre et à l’échelle de l’écran, selon les images fournies par Plex.
- **Retour** reste sur la fiche. **Actualiser** se trouve en haut à droite, près de **Téléchargements**.
- Dans **Téléchargements → Terminés**, **Ouvrir le dossier** sélectionne le fichier dans l’Explorateur Windows. Les copies chiffrées se lisent dans RustFlix avec le profil autorisé.
- Au démarrage, le logo s’anime en 3D pendant 1,5 seconde. Un clic ou une touche permet de passer l’animation. RustFlix respecte le réglage des animations de Windows.

### Naviguer dans la version 1.3.0

- **Accueil** · Les flèches d’une rangée parcourent les titres déjà chargés. **Tout voir** ou le nom de la rangée ouvre la liste complète. Survolez une affiche pour voir si elle mène à une fiche, aux saisons ou aux épisodes.
- **Recherche** · **Ctrl + F** et **Ctrl + K** sélectionnent le texte de la recherche. La croix l’efface sans quitter la page. Pour modifier la source, choisissez **Mon serveur** ou **Tout Plex**.
- **Retour** · Sélectionnez une étape du fil d’Ariane pour revenir directement à la série, aux résultats ou à la bibliothèque. **…** regroupe les étapes plus anciennes. Après avoir descendu une longue fiche, **Haut de page** apparaît si la largeur le permet.
- **Lecteur** · Sélectionnez la durée pour alterner entre durée totale et temps restant.

### Distribution et filmographies dans la version 1.2.0

Sur un film ou un épisode, descendez jusqu’à **Distribution** et **Équipe**. Sur une série, **Distribution et détails** mène directement au générique sous les saisons. Le générique d’un épisode peut différer de celui de la série. **Tout voir** déplie les noms supplémentaires.

Sélectionnez un portrait ou un nom pour ouvrir la filmographie. Filtrez les titres par **Films**, **Séries** ou **Mon serveur**. La liste indique les personnages ou les métiers connus, du titre le plus récent au plus ancien. **Biographie** apparaît lorsque Plex fournit un texte. **Retour** ramène à la fiche précédente.

Choisissez un titre **Mon serveur** pour ouvrir sa fiche ou ses saisons. Une ligne marquée **Plex** donne accès à la fiche publique, à la Watchlist et à la recherche d’une copie sur le serveur. La filmographie dépend des informations fournies par Plex. Les profils restreints consultent uniquement les titres du serveur dans cette vue.

### Nouveautés de la version 1.1.1

La page [Recommandations](#recommandations) propose des films et des séries même si votre serveur ne les possède pas. Les huit Top 10 se parcourent sur une seule page verticale. Les classements se mettent à jour toutes les 30 minutes sans déplacer la page.

### Version 1.0.0

La fiche de saison affiche en priorité le titre de l’épisode à reprendre et la position de lecture. En fenêtre étroite, la recherche passe sous les commandes. Une mémoire tampon de 32 lignes évite de recalculer les durées des épisodes visibles.

Pendant la lecture d’une copie locale, RustFlix enregistre la position en arrière-plan à la pause et par intervalles d’environ 30 secondes de progression. Après une erreur de lecture, la dernière position valide permet de reprendre. La comparaison avec Plex reste manuelle. [Notices des composants de protection](packaging/LICENCES.txt)

Depuis la 0.5.7, RustFlix facilite la reprise entre deux épisodes et charge les affiches même lors des changements rapides de page. Les [mesures sur les affiches](qa/PERFORMANCES-0.5.7.md) complètent les [essais sur les longues saisons et les téléchargements](qa/PERFORMANCES-0.5.6.md).

## Démarrer

Une seconde ouverture réutilise le lecteur de votre session Windows, y compris depuis la zone de notification. La lecture et les transferts continuent. Le mode de mesure isolé reste indépendant.

Installez le [MSI Windows x64](https://github.com/devnsanchez/RustFlix/releases/latest), puis ouvrez **RustFlix** depuis le menu Démarrer.

RustFlix succède à Luma Plex. Depuis la version 0.5.1, le MSI installe `%LOCALAPPDATA%\Programs\RustFlix\RustFlix.exe` et recrée le raccourci du menu Démarrer. Lors de la mise à niveau, il reprend le démarrage Windows si la commande enregistrée correspond exactement à l’ancienne installation de `Luma Plex\Luma.exe`. Une commande personnalisée reste intacte. Pensez à repointer vos raccourcis personnels vers le nouveau fichier.

Les profils, réglages et téléchargements conservent leurs emplacements. L’identifiant RustPilot reste `luma`. Le MSI de la version 1.7.3 est `RustPilot-luma-1.7.3-windows-x64.msi`.

1. Si nécessaire, cliquer sur **Associer mon compte** puis scanner le QR code ou saisir le code sur [plex.tv/link](https://plex.tv/link) depuis un téléphone. La page d’autorisation de Plex est la seule étape qui requiert un navigateur sur l’un des appareils.
2. Choisir le profil Plex Home. Pour ouvrir directement un profil protégé aux prochains démarrages, saisir son PIN, cocher **Mémoriser mon choix** et valider. Toute personne utilisant cette session Windows pourra alors ouvrir ce profil sans PIN.
3. Dans **Mes serveurs**, cocher **Mémoriser mon choix** avant de sélectionner un serveur accessible en HTTPS. Une fois la connexion réussie, RustFlix mémorise uniquement l’identifiant Plex de ce serveur pour le profil actif.

### Naviguer dans la barre du haut

- **Accueil** regroupe les reprises et les ajouts récents. L’icône **Personnaliser l’accueil** à droite permet d’organiser les rangées.
- **Films** et **Séries** restent visibles dès 820 px de largeur si le serveur propose une seule bibliothèque du type concerné.
- **Recommandations** (ou **Idées** en très petite largeur) affiche les sorties récentes et les classements en France à partir de la version 1.1.0.
- **Watchlist** ouvre les films et séries enregistrés sur le profil Plex actif.
- **Parcourir** donne accès à toutes les bibliothèques, à **Historique**, aux **Listes de lecture** et à la **TV en direct**. Le bas du menu affiche le serveur actif et le bouton **Changer de serveur**.
- À droite, les icônes donnent accès à l’actualisation, aux téléchargements, au changement de profil et aux réglages.

### Ouvrir directement l’accueil

RustFlix ouvre l’accueil au lancement si le profil est mémorisé ou automatique et si le serveur est mémorisé ou unique. Dans **Réglages → Compte et serveur**, cocher ou décocher **Ouvrir ce serveur au démarrage** permet de modifier ce choix sans quitter le serveur actuel.

**Changer de serveur** ouvre toujours la liste. **Changer de profil** désactive la connexion automatique au profil et conserve le serveur choisi pour chaque profil.

En cas d’erreur réseau, RustFlix actualise les adresses auprès de Plex et réessaie une fois sur le même serveur. Un refus d’accès ou une identité différente interrompt la tentative. Si le serveur mémorisé reste inaccessible, RustFlix affiche la liste et conserve le choix sans ouvrir un autre serveur.

### Démarrage et fermeture sous Windows

Ouvrir **Réglages → Windows** dans la bibliothèque ou **Réglages Windows** avant la connexion à Plex. Les deux options sont indépendantes et désactivées par défaut.

- **Fermer dans la zone de notification** masque RustFlix avec la croix et laisse la lecture et les téléchargements en cours. Cliquer sur l’icône pour retrouver la fenêtre. Un clic droit propose **Ouvrir RustFlix** et **Quitter RustFlix**. Pour terminer une mise à jour, choisir **Quitter RustFlix** une fois les transferts et la lecture terminés.
- **Démarrer avec Windows** ouvre RustFlix à l’ouverture de la session Windows du compte courant. Les choix de profil et de serveur restent inchangés.

## Mettre à jour RustFlix

Au démarrage normal puis toutes les six heures, RustFlix demande à RustPilot de vérifier en arrière-plan la dernière version Windows stable sur GitHub. Seule une version plus récente déclenche une notification. Un clic lance le téléchargement et la vérification du paquet. Une fois la mise à jour acceptée, RustPilot demande une fermeture normale et relance RustFlix après vérification de l’installation. Une lecture ou un transfert en cours peut différer cette opération. Le moteur et les téléchargements restent en place. Le mode hors ligne ne lance pas cette vérification.

Pour lancer la vérification manuellement, choisir **Réglages → Mises à jour → Mettre à jour** ou passer par RustApps. RustFlix utilise en priorité l’assistant livré avec RustApps, puis la CLI RustPilot du compte. Sans assistant, un lien ouvre la dernière version publique.

## Recommandations

Ouvrez **Recommandations** dans la barre du haut pour trouver des idées de films et de séries à ajouter à votre serveur. La sélection française de [JustWatch](https://www.justwatch.com/fr) inclut les titres absents de vos bibliothèques. Elle est disponible en ligne, sauf si Plex signale un profil restreint.

- **Dernières sorties** présente les films et séries récemment sortis parmi les tendances disponibles en France. Les dates correspondent aux premières sorties originales. Les flèches permettent de parcourir chaque rangée.
- **Populaires** sépare les films et les séries du moment.
- **Top 10 par plateforme** regroupe les huit classements sur une seule page verticale depuis la version 1.1.1. Faites défiler la page pour passer de Netflix à Disney+, Prime Video, HBO Max, Apple TV, Canal+, Paramount+ et Crunchyroll. Chaque en-tête indique la plateforme. Les rangs de 1 à 10 réunissent films et séries et reflètent les [tendances JustWatch](https://www.justwatch.com/fr/streaming-charts). Chaque service peut publier son propre classement selon d’autres critères.

Choisissez une affiche pour lire le résumé. Si Plex identifie le titre, RustFlix vérifie sa présence sur le serveur et permet de l’ajouter à la Watchlist même en l’absence de copie locale. Si l’identification échoue, utilisez **Rechercher sur Plex** pour choisir la bonne fiche. La Watchlist conserve vos idées sans transférer de fichier.

RustFlix actualise la sélection toutes les 30 minutes tant que la page reste ouverte. À votre retour, il la vérifie si le délai est écoulé. **Actualiser** demande immédiatement les dernières données. En cas de panne ou de classement incomplet, RustFlix conserve le dernier Top 10 complet en mémoire, indique sa date et réessaie après cinq minutes. Le format de l’interface publique de JustWatch peut évoluer.

## Rechercher un film et l’ajouter à la Watchlist Plex

1. Appuyer sur **Ctrl + F** ou **Ctrl + K** pour sélectionner la recherche en haut de la fenêtre. Le menu **Tout Plex**, sélectionné par défaut, interroge Plex Discover. Choisir **Mon serveur** pour limiter la recherche aux bibliothèques du serveur actif.
2. Saisir un titre et appuyer sur **Entrée** ou cliquer sur la loupe **Rechercher**.
3. Dans les résultats de **Tout Plex**, utiliser le bouton **+** sous l’affiche pour ajouter le titre directement à la Watchlist. Cliquer sur l’affiche ouvre une fiche avec le synopsis, l’année et les genres lorsque Plex les fournit. La fiche propose aussi **Ajouter à la Watchlist** ou **Retirer de la Watchlist**.
4. Choisir **Voir sur mon serveur** pour chercher une copie accessible sur le serveur actif. **Résultats** ramène à la recherche.

**Tout Plex** se limite aux films et séries que Plex Discover renvoie pour le profil connecté. La recherche et la Watchlist nécessitent une connexion à Plex. L’ajout d’un titre ne le télécharge pas et ne donne aucun droit de lecture.

### Retrouver ou retirer un titre

Ouvrir **Watchlist** dans la barre du haut pour retrouver les ajouts les plus récents en premier. La liste se recharge à chaque ouverture et avec **Actualiser**.

- Depuis la fiche d’un film ou la page des saisons, choisir **Ajouter à la Watchlist** ou **Retirer de la Watchlist**. Depuis un épisode, cette action concerne toute la série. Elle modifie directement la Watchlist du profil, indépendamment des listes de lecture du serveur.
- Dans **Watchlist**, sélectionner une affiche puis **Voir sur mon serveur**. RustFlix vérifie son identifiant Plex avant d’ouvrir le film ou les saisons. Si le titre est absent, il reste dans la Watchlist. **Retirer** sous une affiche le retire du profil sans toucher aux fichiers.
- Les médias sans identifiant Plex Movie ou Plex TV Series compatible ne peuvent pas être ajoutés. Les affiches publiques de Plex et de TMDB sont chargées sans identifiant de session.

## Organiser l’accueil

Par défaut, **Reprendre la lecture** et **Continuer à regarder** apparaissent en haut, avant les films et séries ajoutés récemment. Si Plex ne propose aucune reprise, l’accueil commence par les nouveautés disponibles.

1. Dans **Accueil**, choisir l’icône **Personnaliser l’accueil** près du bouton **Actualiser**. Faire glisser un bloc ou cliquer sur un bloc puis sur sa destination. Sur une case occupée, les deux blocs échangent leurs places.
2. Pour mettre les films et les séries côte à côte, choisir **Réduire** sur les films et déplacer les séries dans la case libre. **Élargir** rend toute la ligne à un bloc seul.
3. Choisir **Enregistrer** pour appliquer la grille, ou **Annuler** pour conserver la disposition précédente. **Réinitialiser** puis **Enregistrer** rétablit l’ordre par défaut.

Les quatre blocs restent disponibles dans l’éditeur. L’accueil masque les lignes vides et empile les colonnes de gauche à droite quand la fenêtre est étroite. La disposition est commune aux profils de la session Windows. Le fichier `%LOCALAPPDATA%\Luma-Plex\accueil.json` ne contient que les positions des blocs.

## Ajouts récents

**Films ajoutés récemment** et **Séries ajoutées récemment** ont chacun leur ligne et leur bouton **Tout voir**. Chaque série possède une seule carte, classée selon la date d’ajout de son dernier épisode. La carte ouvre ses saisons. L’identifiant Plex de la série permet de distinguer les séries homonymes. La reprise reste associée à un épisode précis.

L’aperçu conserve jusqu’à huit séries. Il examine au maximum deux lots de 256 épisodes avec des métadonnées allégées. **Tout voir** poursuit la recherche par pages de 48 séries, jusqu’à 128 lots pour limiter les requêtes. Les très grosses importations peuvent donc réduire le nombre de séries visibles.

## Regarder une série

![Saison 2 de Rivages dans RustFlix, avec la reprise du deuxième épisode à 15 min 41 s](docs/apercus/saison.png)

*Dans la série fictive **Rivages**, le premier épisode est terminé. **Reprendre l’épisode 2** relance la lecture à 15 min 41 s. Pour regarder les épisodes hors ligne, choisissez **Télécharger la saison** au-dessus de la liste.*

<details>
<summary>Voir la saison dans une fenêtre étroite</summary>

![Fiche de saison en fenêtre étroite avec recherche sur une deuxième ligne](docs/apercus/saison-compacte.png)

</details>

Depuis l’accueil ou la fiche d’un épisode, **Voir la saison** ouvre tous les épisodes disponibles sur Plex dans une liste déroulante. Les vignettes indiquent les épisodes déjà vus et les lectures en cours. **Autres saisons** revient à la série.

Le bandeau indique le nombre d’épisodes vus et leur proportion dans la saison. **Reprendre l’épisode** donne priorité à une lecture interrompue. Si vous avez terminé certains épisodes et qu’aucune lecture n’est en cours, **Lire l’épisode** propose le premier épisode disponible que Plex indique comme non vu.

- **Lire** ou **Reprendre** lance l’épisode choisi puis les suivants dans la même fenêtre. Le plein écran et le volume sont conservés. Les épisodes suivants démarrent au début. Après le dernier, RustFlix continue avec les saisons numérotées disponibles, en laissant les épisodes spéciaux à part.
- **Tout lire** et **Lecture aléatoire** restent dans la saison affichée. **Suivant** permet d’avancer manuellement. **Q** arrête la file.
- Hors ligne, seuls les épisodes téléchargés consécutifs de la même saison s’enchaînent. La lecture s’arrête si le numéro suivant manque ou apparaît en double.

## RustFlix en images

Ces aperçus de versions antérieures montrent la navigation avec des profils et des titres fictifs. Sur la fiche d’un épisode, **Voir la saison** ouvre la liste complète. Sélectionnez une image pour l’agrandir.

| Fiche d’un épisode | Saison complète |
|:---:|:---:|
| [![Fiche d’un épisode avec le bouton Voir la saison](docs/captures/episode.png)](docs/captures/episode.png) | [![Saison complète avec progression et lecture par épisode](docs/captures/saison.png)](docs/captures/saison.png) |

[![Fiche de La dernière séance avec reprise de la lecture, choix de la version et téléchargement](docs/captures/fiche.png)](docs/captures/fiche.png)

| Choix du profil | Accueil et reprise de lecture |
|:---:|:---:|
| [![Profils Salon et Famille, dont un protégé par code PIN](docs/captures/profils.png)](docs/captures/profils.png) | [![Accueil de RustFlix avec la série Rivages et les films en cours](docs/captures/accueil.png)](docs/captures/accueil.png) |

Les deux vues suivantes illustrent les commandes d’une version antérieure du lecteur.

| Commandes du lecteur | Réglage des sous-titres |
|:---:|:---:|
| [![Lecteur vidéo avec la barre de progression, les chapitres et le bouton Suivant](docs/captures/lecteur.png)](docs/captures/lecteur.png) | [![Sous-titres français avec réglage de la taille et du décalage](docs/captures/sous-titres.png)](docs/captures/sous-titres.png) |

## Bibliothèques et lecture

- Parcourir les films, séries, saisons, épisodes, artistes, albums, morceaux, photos, collections et listes. Les fiches permettent de noter les titres, de les marquer vus ou non vus et de les ajouter à des listes. Les commandes de création, de renommage, de suppression et de retrait d’un titre agissent sur Plex. Les listes intelligentes ne sont pas modifiables titre par titre.
- **Tout lire** enchaîne les titres lisibles d’une saison, d’un album, d’une collection ou d’une liste. Les pages suivantes se chargent à la demande. **Lecture aléatoire** mélange les titres en mémoire. Sur une liste paginée, **Mélanger la page** se limite à la page affichée. L’ordre enregistré reste inchangé.
- En **Qualité d’origine**, choisir la version sur la fiche. Les parties d’un même titre sont lues à la suite et les temps de reprise sont cumulés. La progression en ligne est envoyée au serveur pendant la lecture et à l’arrêt. Les pistes audio et les sous-titres intégrés passent par libmpv. Les sous-titres texte externes SRT, WebVTT, ASS et SSA fournis par le serveur sont chargés à la demande, dans la limite de 4 Mio par fichier. **J** et **Maj + J** changent la sélection. Les menus du lecteur proposent les pistes, chapitres et vitesses de lecture.
- Dans **Réglages → Lecture**, activer le saut des introductions pour les épisodes lus en qualité d’origine. L’option est désactivée par défaut. Elle exige un marqueur Plex valide compris dans une partie de durée connue. Un retour arrière manuel permet de revoir l’introduction.
- Pour réduire le débit, choisir sur la fiche **720p à 2 Mbit/s**, **1080p à 4 Mbit/s** ou **1080p à 8 Mbit/s**. Ces modes demandent une conversion MKV progressive au serveur. Sa configuration et sa capacité de calcul déterminent si la lecture aboutit. Les déplacements hors du tampon sont limités.
- **Historique** affiche les lectures visibles pour le profil. **Activité** et la demande d’analyse manuelle d’une bibliothèque sont réservées au propriétaire. **TV en direct → Tuner Plex** conserve les chaînes et le guide du jour des tuners DVR compatibles. Cette intégration reste expérimentale et n’a pas été vérifiée sur un tuner physique.

## Commandes du lecteur

RustFlix affiche la lecture dans la fenêtre du catalogue au moyen de libmpv. À partir de la version 1.7.0, la flèche en haut à gauche réduit le lecteur. La croix en haut à droite de la vidéo arrête la lecture. **Précédent** et **Suivant** changent d’épisode ou de titre dans la même file. L’historique de file conserve au maximum 128 titres en mémoire.

**Réglages → Audio et sous-titres → Stéréo avec dialogues renforcés** est activé par défaut pour les casques et les enceintes stéréo. RustFlix répartit le canal central des pistes 5.1 ou 7.1 entre les deux côtés, le renforce d’environ 6 dB par rapport au mixage stéréo standard et limite les pics. Les pistes déjà stéréo gardent leur équilibre gauche/droite. Pour utiliser des enceintes multicanales, décocher cette option avant de lancer le film. La fiche du film indique le nombre de canaux annoncé par Plex quand il est disponible. Le menu audio du lecteur affiche la piste source choisie.

Déplacer la souris pour afficher les commandes. Un clic sur l’image met en pause ou reprend la lecture et un double-clic bascule le plein écran. Survoler la barre pour voir l’heure du passage et son chapitre, puis cliquer ou faire glisser le curseur. Cliquer sur la durée affiche le temps restant. L’heure de fin tient compte de la vitesse choisie. Pour les médias en plusieurs parties, ces repères concernent la partie en cours.

En bas à droite, ouvrez la roue dentée pour changer de piste audio ou de sous-titres, choisir un chapitre, régler la vitesse ou télécharger le titre si le serveur le permet. Les réglages de taille du texte, de synchronisation et de vitesse s’appliquent à la lecture en cours. Cliquer sur une valeur entre **−** et **+** rétablit sa valeur par défaut. Les sous-titres enregistrés comme images peuvent conserver leur taille d’origine. La TV en direct ne propose ni déplacement dans la vidéo ni vitesse variable.

| Action dans le grand lecteur | Raccourci |
|---|---|
| Lecture ou pause | Espace |
| Reculer de 10 secondes ou avancer de 30 secondes | ← ou →, ou boutons latéraux de la souris |
| Volume, son coupé | Molette ou ↑ et ↓, M |
| Plein écran | F ou F11 |
| Parcourir les sous-titres | J ou Maj + J |
| Choisir dans un menu ouvert | ↑ et ↓ puis Entrée |
| Fermer le menu, sortir du plein écran ou réduire le lecteur | Échap |
| Titre précédent ou suivant | Ctrl + ← ou Ctrl + → |
| Arrêter la lecture et la file | Q |

Le bouton **Suivant** apparaît si la file continue. Le survol indique le titre suivant quand la page est déjà chargée.

## Hors ligne et compte

Utiliser **Télécharger** sur la fiche, la flèche à côté de **Lire** dans la saison ou le bouton du lecteur. RustFlix copie la version originale sélectionnée, même si le débit de lecture est limité. Seules les versions composées d’un fichier sont prises en charge.

Sur une saison, choisir **Télécharger la saison** pour ajouter tous ses épisodes, y compris ceux hors écran. Les copies terminées et les titres déjà dans la file sont ignorés. RustFlix télécharge jusqu’à **trois titres en parallèle**. Les suivants démarrent dans l’ordre dès qu’une place se libère. Garder RustFlix ouvert pour terminer la file.

La flèche de la barre du haut ouvre **Téléchargements**. La file affiche la progression de chaque copie et les épisodes en attente. **Annuler** interrompt un transfert, **Retirer** enlève un titre en attente et **Tout annuler** vide la file en conservant les copies terminées.

Pour les fichiers d’au moins 16 Mio, RustFlix peut récupérer deux parties en parallèle si le serveur accepte les requêtes par plages et confirme que les deux réponses concernent la même version du fichier. Une seule connexion supplémentaire est partagée entre les transferts. Le gain dépend du serveur et du réseau. Voir les [mesures de débit sur serveur simulé](qa/TELECHARGEMENTS-1.4.0.md).

Une fois le fichier complet, il apparaît automatiquement en tête de **Terminés**. Sélectionner une ligne pour lire, reprendre ou supprimer la copie locale. Dans RustPilot, `downloads.season id=…` ajoute la saison ouverte et `downloads.list` affiche les transferts et la file. Utiliser `downloads.cancel id=…` ou `downloads.cancel all=true`. Sur la page `offline`, `catalog.page` renvoie les transferts dans `transfers`, le nombre de titres en attente dans `queued` et les copies terminées dans `items`.

Le [propriétaire du serveur](https://support.plex.tv/articles/201018507-download-media/) peut enregistrer ses originaux. Sur une bibliothèque partagée, RustFlix vérifie le droit du profil auprès de Plex, y compris dans les [fonctionnalités de la bibliothèque](https://developer.plex.tv/pms/). En cas de refus, le propriétaire peut vérifier **Autoriser les téléchargements** dans les [restrictions du partage](https://support.plex.tv/articles/204232573-restricting-the-shares/). Après une modification, reconnecter le serveur depuis les réglages. RustPilot expose le résultat dans `state` avec `server.downloadAccess` et, en cas de problème, `server.downloadError`.

Les profils avec PIN doivent s’authentifier pour retrouver leurs copies dans RustFlix et ne sont pas ouverts au démarrage hors connexion. Le bouton **Supprimer la copie locale** ne touche pas à la bibliothèque du serveur.

**Reprise après reconnexion.** Sur la fiche du téléchargement, choisir **Comparer la reprise avec Plex**. Si les positions diffèrent, choisir la position Plex pour ce PC ou envoyer la position de ce PC au serveur. RustFlix vérifie l’identité du titre, sa durée et les deux positions avant d’appliquer le choix. Une lecture terminée sans position de reprise locale ne permet pas de réinitialiser celle du serveur.

Après la mise à niveau vers la 0.5.8, ouvrir une fois le profil et le serveur en ligne avant la prochaine utilisation hors connexion. Cette étape renouvelle l’autorisation locale protégée par Windows sans modifier les téléchargements existants. Un identifiant de profil écrit en clair sur le disque ne suffit plus à sélectionner une bibliothèque.

Pour démarrer sans contacter Plex, utiliser `RustFlix.exe --hors-ligne`. RustFlix vérifie la présence d’une association locale et ouvre le dernier couple profil et serveur autorisé. En cas d’échec de connexion, **Mes téléchargements** permet également d’y accéder. Un changement de profil ou une déconnexion retire l’accès précédent depuis l’interface.

**Protection des copies à partir de la 0.5.8.** Chaque nouveau média est chiffré par blocs avec une clé aléatoire propre au fichier (AES-256-GCM via ring). Windows protège la clé et les métadonnées via [DPAPI](https://learn.microsoft.com/en-us/windows/win32/api/dpapi/nf-dpapi-cryptprotectdata) pour la session utilisateur avec une liaison au profil, au serveur et au média. Une erreur de protection interrompt le téléchargement. Les noms de dossiers et les tailles restent visibles sur le disque.

**Anciennes copies en clair.** Dans les versions qui proposent **Protéger cette copie**, ouvrir la fiche depuis **Téléchargements → Terminés** avec le profil et le serveur autorisés en ligne. Arrêter la lecture et les transferts. Vérifier l’espace libre indiqué puis confirmer. RustFlix contrôle l’accès au titre sur Plex, chiffre le fichier local et compare chaque octet avant et après le basculement. La position et la date d’ajout sont conservées. Garder la version compatible de RustFlix et le même compte Windows pour lire la copie protégée. Ne pas supprimer l’original à la main.

Après une interruption, rouvrir la fiche. **Terminer la protection** recommence le chiffrement si la copie était incomplète ou vérifie à nouveau la copie publiée avant de retirer les fichiers en clair restants. Tant que la protection est inachevée, la suppression groupée ignore ce titre. Les fichiers inconnus bloquent l’opération. La suppression des fichiers n’efface pas d’éventuelles sauvegardes externes.

**PC partagé.** Utiliser des comptes Windows distincts. Un autre logiciel travaillant sous le même compte Windows peut aussi utiliser DPAPI. Dans **Réglages → Compte et serveur → Déconnexion**, consulter le nombre, le volume et les anciennes copies du profil et du serveur ouverts. Choisir de les garder ou de les supprimer explicitement. Les autres profils, serveurs, fichiers inconnus et dossiers illisibles sont conservés. Une déconnexion via RustPilot conserve les fichiers.

Le Gestionnaire d’identification Windows conserve l’autorisation du compte et, sur demande, celle du profil. RustFlix ne conserve jamais le PIN. Au démarrage, RustFlix vérifie le compte, le profil et son autorisation auprès de Plex. Si Plex refuse cette autorisation, il faut sélectionner à nouveau le profil et saisir son PIN. **Réglages → Compte et serveur → Déconnexion** supprime les deux autorisations du PC et les choix de serveur de tous les profils.

Les préférences et l’identifiant du PC sont dans `%LOCALAPPDATA%\Luma-Plex`. Les jetons serveur ne sont pas enregistrés dans les préférences. RustFlix vérifie l’identité du serveur annoncé par Plex et privilégie un trajet HTTPS local, distant ou via relais. Un relais temporaire sur 127.0.0.1 fournit au lecteur une URL aléatoire sans jeton Plex.

Lors de la seconde tentative, RustFlix peut utiliser une IPv4 fournie par Plex si elle correspond au nom HTTPS `plex.direct` du serveur. Le nom, le port et la validation du certificat sont conservés. Les relais utilisent la résolution habituelle. Dans RustPilot, les champs `presence` et `https` de chaque choix de serveur décrivent les informations annoncées par Plex. Seule une connexion réussie confirme que le serveur répond.

## Ressources et limites

L’interface réagit aux événements. Le moteur se charge à la première lecture. La navigation conserve une seule page en attente, en plus de celle en cours. Deux tâches récupèrent les illustrations visibles. Les pages et les files ordinaires chargent 48 éléments à la fois. Pour une saison, RustFlix rassemble les pages d’épisodes et dessine uniquement les lignes visibles. Les détails des versions et des sous-titres sont traités à l’ouverture de la fiche ou du média. Le guide TV et l’activité sont récupérés à la demande.

À distance, RustFlix peut charger jusqu’à 90 secondes d’avance pour les films et séries. Il commence la lecture sans attendre le remplissage complet et garde la qualité choisie. Le tampon reste en mémoire. Sa limite de 320 Mio de paquets compressés peut être atteinte avant 90 secondes sur les vidéos à haut débit.

En lecture directe à distance, le relais peut reprendre au bon octet si le serveur confirme la plage demandée et la révision du fichier. Il autorise quatre reprises par requête sur les 60 dernières secondes. Une coupure en début de film ne réduit donc plus le nombre de reprises possibles une heure plus tard. Sans identifiant de révision fiable, le relais peut attendre de nouvelles données sur la même connexion. Pendant le remplissage du tampon, le lecteur peut patienter jusqu’à 70 secondes avant de signaler un blocage.

**Réglages → Mémoire → Réduire les mémoires tampons** limite cette avance à 12 secondes et 24 Mio et abaisse le cache des affiches de 32 à 16 Mio. En cas de coupures, laissez cette option décochée. Si le débit reste insuffisant, choisissez une qualité moins exigeante sur la fiche du titre. Les limites du réseau local, des téléchargements lus hors ligne et de la télévision en direct restent inchangées. Voir les [mesures de lecture à distance](qa/LECTURE-1.7.3.md).

La recherche **Tout Plex** et la Watchlist utilisent Plex Discover. Pour lire un film ou une série, il faut une copie accessible sur le serveur ou un téléchargement local autorisé. RustFlix ne propose pas la lecture en streaming du catalogue Discover, la programmation d’enregistrements DVR, la gestion complète du serveur ni la synchronisation différée des copies locales.

## Construire et vérifier

Utiliser Rust stable MSVC, les Visual Studio C++ Build Tools, le SDK Windows et PowerShell 7. Le script réutilise la DLL locale si son empreinte est conforme. Au besoin il télécharge [libmpv 0.42.0 LGPL](https://github.com/mpv-player/mpv/releases/tag/v0.42.0) et contrôle l’archive et la DLL avant l’empaquetage. Voir la [provenance du moteur](packaging/ORIGINE.txt) et la [documentation de l’API du serveur Plex](https://developer.plex.tv/pms/).

```powershell
cargo fmt -- --check
cargo clippy --release --locked --all-targets -- -D warnings
cargo test --release --locked -- --skip window::screens:: --skip player::controls::tests:: --skip playback::
.\qa\PublicExe.ps1
.\Construire.ps1 -Versionnee
```

L’option `-Versionnee` crée le sous-dossier de version dans `dist`. Sans cette option, le script cible directement `dist`. Fermer seulement l’exécutable à remplacer avant de reconstruire.

Après création du MSI, [le contrôle du paquet](qa/WindowsPackage.ps1) compare la version, les dix tailles d’icône et le nom de l’exécutable. Il vérifie en lecture seule le dossier cible, le raccourci, les entrées de démarrage et le code de mise à niveau. Ce contrôle ne lance ni le programme ni l’installation.

Pour distribuer RustFlix, utiliser le script ci-dessus ou la chaîne GitHub Actions. Les deux passent par `tools/Build-Public.ps1`, qui remplace les [chemins de compilation Rust](https://doc.rust-lang.org/rustc/remap-source-paths.html) du profil, du projet et des dépendances. Avant de créer le MSI, `tools/Assert-PublicExe.ps1` vérifie le format Windows x64 et recherche les chemins absolus dans les chaînes UTF-8 et UTF-16. Si le contrôle échoue, corriger la compilation avant de diffuser le fichier. Les dossiers de compilation et les symboles de débogage restent locaux.

## RustPilot

Pour piloter RustFlix sur ce PC, utiliser exclusivement la CLI ou le MCP RustPilot, en préservant la session ouverte. Commencer par vérifier son état, puis les actions disponibles.

```powershell
rustpilot status luma
rustpilot list luma
rustpilot luma state
```

### Recherche et Watchlist

Dans RustPilot, `catalog.search` conserve le serveur actif comme cible par défaut. L’interface de RustFlix commence sur **Tout Plex**.

| Recherche | Exemple de commande |
|---|---|
| Tout Plex | `rustpilot luma catalog.search term=Orion scope=plex` |
| Mon serveur | `rustpilot luma catalog.search term=Orion scope=server` ou `rustpilot luma catalog.search term=Orion` |

Après la recherche, attendre que `loading` soit faux dans `rustpilot luma state`, puis lire `rustpilot luma catalog.page`.

- Dans la vue `discover`, relever le GUID complet du titre dans `items[].id` sur la page en cours. Il commence par `plex://movie/` ou `plex://show/`. Le champ `inWatchlist` peut être `null` si Plex n’a pas précisé le statut.
- Pour ajouter le titre, remplacer `GUID` par cet identifiant dans `rustpilot luma watchlist.set id=GUID listed=true`. Pour le retirer, utiliser `listed=false`. Le GUID doit appartenir aux résultats affichés.
- `rustpilot luma catalog.open mode=watchlist` ouvre la liste du profil. Dans cette vue, seul le retrait est possible avec le GUID de la page.
- Sur la fiche d’un média du serveur ou la page des saisons, attendre la fin de `watchlist.checking`. Consulter `watchlist.listed` et utiliser la valeur de `watchlist.id` fournie par `state` pour `watchlist.set`. Un épisode cible toute la série.

Après chaque modification, attendre la fin de `editing` et `loading`, puis vérifier la réponse de Plex dans `state`.

### Accueil et lecture

La commande `rustpilot luma grid.get` lit les quatre lignes de l’accueil. Pour grouper les nouveautés sur la troisième ligne, utiliser `rustpilot luma grid.set block=recentMovies row=3 column=left` puis `rustpilot luma grid.set block=recentShows row=3 column=right`. Les autres blocs sont `banner` et `resume`. La largeur `full` demande une ligne sans autre voisin. Chaque modification est enregistrée immédiatement. `rustpilot luma grid.reset` rétablit la disposition initiale. Un brouillon ouvert dans RustFlix bloque ces modifications jusqu’à sa validation ou son annulation.

La commande `state` expose le menu dans `navigation`, la file, les permissions et le transfert courant. Le champ `theme` indique les couleurs RGBA du fond et de la barre du haut (champ `sidebar`). `custom_frame` indique si Windows a accepté les couleurs de la barre de titre et de la bordure de RustFlix. Sur l’accueil, `catalog.page group=recentMovies` et `catalog.page group=recentShows` lisent les deux rangées. Pendant une lecture, `player.state` indique si le moteur utilise la fenêtre de RustFlix (`embedded`). Les actions `player.previous`, `player.next`, `player.stop` et `player.download` correspondent aux commandes du lecteur. Après une opération asynchrone, relire `state` pour vérifier la fin de l’opération et les erreurs éventuelles.

Les commandes `player.play`, `player.queue` et `player.live` peuvent remplacer la lecture en cours. Dans `state`, `switching` reste vrai pendant la fermeture de l’ancienne file. La dernière sélection valide est retenue. `player.stop` annule aussi le lancement en attente. Vérifiez ensuite le titre dans `state` et la lecture effective dans `player.state`.

Dans `player.state`, `reduced` indique que le bandeau est actif. `pointer_ready` indique que le grand lecteur est prêt à recevoir la souris. `control_count` donne le nombre de zones de commande de la vidéo et revient à zéro en mode réduit. Les compteurs `pointer_events` et `pointer_actions` indiquent les événements avec position traités et les actions reconnues sur la partie en cours. Ils sont réinitialisés à chaque partie. Aucune coordonnée n’est transmise à RustPilot.

## Licence du code original

Le code original de devnsanchez dans ce projet est distribué sous [licence MIT](LICENSE). Conservez la mention de droit d’auteur et le texte de la licence dans les copies et les parties substantielles du logiciel.

Le moteur libmpv, les bibliothèques et les ressources externes conservent leurs conditions. Voir aussi [les notices du module de téléchargement](packaging/LICENCES.txt). Cette licence n’accorde aucun droit sur le service Plex ou les médias. Les noms, marques, logos et éléments appartenant à des tiers ne sont pas couverts par cette autorisation.
