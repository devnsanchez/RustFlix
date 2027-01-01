# Confidentialité de RustFlix

## Vos données

Les autorisations du compte passent par le coffre Windows. Le client contacte Plex, les serveurs et les relais utilisés pour votre lecture. Les nouveaux médias hors ligne sont chiffrés. Les anciennes copies restent lisibles en clair tant que la protection volontaire n’a pas abouti. La commande **Protéger cette copie** vérifie en ligne les droits et l’identité du titre, puis chiffre les données sur ce PC. Après une interruption, utilisez **Terminer la protection**. Une sauvegarde antérieure ailleurs sur disque peut encore être en clair. Le nombre de fichiers et leurs tailles restent visibles.

## Vos choix

Dans Mes téléchargements, supprimez les copies dont vous n’avez plus besoin. La déconnexion propose de supprimer celles du profil actif. Vérifiez les autres profils séparément.

Dans la version 1.6.1, la liste TNT facultative reste dans votre dossier Windows, sous `%USERPROFILE%\Videos\RustFlix\TNT.m3u`. Les profils Plex non restreints qui partagent ce compte Windows utilisent la même liste. RustFlix lit ce fichier localement à l’ouverture ou à l’actualisation de **TV en direct**, sans l’envoyer à Plex ni tester les adresses. Seule la lecture contacte les hébergeurs du flux choisi.

Gardez ce fichier privé. N’y inscrivez aucun mot de passe, jeton ou autre secret. Utilisez des adresses HTTPS sans paramètres auprès des seuls hôtes pris en charge. Pour revenir aux 37 chaînes intégrées, déplacez ou renommez le fichier, puis rouvrez **TV en direct**.

## Connexions

Le catalogue des chaînes gratuites de **TV en direct** et sa recherche fonctionnent localement. À la lecture, RustFlix contacte le diffuseur et ses hébergeurs vidéo par HTTPS. Ils voient votre adresse IP et les ressources demandées. Le client ne leur transmet aucun identifiant Plex. Il conserve les segments en mémoire le temps de la lecture et ne signale pas cette progression au serveur Plex. Le bouton **Tuner Plex** utilise quant à lui votre serveur et ses droits d’accès.

À l’ouverture de **Recommandations** et lors de son actualisation, RustFlix demande les tendances françaises à `apis.justwatch.com` et les affiches visibles à `images.justwatch.com`. Les actualisations automatiques ont lieu uniquement quand vous consultez la page. Ces services voient votre adresse IP et les ressources demandées. RustFlix ne leur envoie aucun identifiant Plex, titre de votre bibliothèque ni historique de lecture. La sélection reste en mémoire pendant la session.

Quand vous ouvrez une recommandation, RustFlix envoie à Plex Discover l’identifiant public IMDb ou TMDB du titre pour trouver sa correspondance. Seul un choix explicite modifie votre Watchlist. [Confidentialité de JustWatch](https://support.justwatch.com/article/privacy-policy)

Les génériques proviennent du serveur sélectionné ou de la fiche du catalogue Plex que vous ouvrez. Lorsque vous sélectionnez une personne, RustFlix recherche ses titres sur votre serveur par identifiant ou, si nécessaire, par nom. Pour les profils non restreints, il peut aussi demander sa biographie et ses crédits à Plex Discover avec son identifiant Plex. Les portraits publics sont chargés depuis Plex ou TMDB sans transmettre de jeton Plex aux hébergeurs d’images. La consultation d’une filmographie ne lance aucune lecture et ne modifie pas votre Watchlist.

Les vérifications de version et les téléchargements peuvent transmettre au service de distribution votre adresse IP, le nom de l’application et la ressource demandée. Utilisez les réglages de mises à jour pour contrôler les vérifications disponibles. Les services tiers appliquent aussi leurs propres règles.
Consultez la [documentation du service](https://developer.plex.tv/).

## Signaler un problème

Suivez la [procédure de sécurité](SECURITY.md). Retirez les chemins personnels, identifiants, fichiers de compte et données de session avant de communiquer un exemple.
