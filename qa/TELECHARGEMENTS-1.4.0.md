# Débit des téléchargements de RustFlix 1.4.0

## Mesures sur serveur simulé

Chaque essai télécharge un fichier synthétique de 32 Mio et 271 octets sur la boucle locale Windows. Le chronomètre inclut le transfert et l’écriture chiffrée. Après chaque essai, le test ouvre la copie, la déchiffre bloc par bloc et compare chaque octet à la source.

| Serveur de test | RustFlix 1.3.1 | RustFlix 1.4.0 | Écart |
| --- | ---: | ---: | ---: |
| Pause de 6 ms par tranche de 128 Kio et par connexion | 9,66 Mio/s | 11,31 Mio/s | +17,2 % |
| Sans pause imposée | 15,46 Mio/s | 16,00 Mio/s | +3,5 % |

Pour chaque cas, les deux versions sont exécutées dans un ordre puis dans l’autre. Chaque série comprend un échauffement et cinq transferts chronométrés. Le débit est la taille du fichier divisée par la durée médiane des dix transferts. Les écarts sont calculés avant arrondi.

La charge de la machine variait pendant la comparaison. Un essai préliminaire sous forte charge a été interrompu et reste exclu des deux séries complètes. Ces résultats ne prédisent ni le débit d’un serveur Plex en particulier ni le gain d’un accès Internet partagé.

## Comportement vérifié

Le serveur de test accepte les requêtes par plages et confirme l’identité du fichier. La version 1.4.0 utilise deux requêtes de contenu pour ce cas, contre une en 1.3.1. Si le serveur propose une autre révision pour la seconde plage, RustFlix conserve le premier flux. Douze répétitions de ces deux scénarios ont produit 24 copies identiques à leur source.

Le test de débit de la version actuelle se trouve dans [transfer.rs](../src/offline/tests/transfer.rs). Il est facultatif et utilise uniquement des données fictives. Pour la comparaison, un banc équivalent adapté à l’interface de téléchargement de la version 1.3.1 a été exécuté séparément.

```powershell
cargo test --release --locked offline::tests::transfer::bench_download -- --ignored --exact --nocapture
```
