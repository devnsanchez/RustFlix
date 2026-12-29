# RustFlix 0.5.7 · Chargement des affiches

Quand les deux tâches de chargement étaient occupées et la file pleine,
chaque affiche manquante provoquait une nouvelle copie du chemin et des
paramètres du serveur, immédiatement rejetée. Depuis la 0.5.7, un refus
suffit pour reporter les autres demandes à l’image suivante. Les affiches
déjà en mémoire restent accessibles.

Lors d’un changement de page, une tâche obsolète libère sa place et demande
un rafraîchissement. Si la réponse arrive après le changement de page,
le chargement ignore le décodage. La limite mémoire et la qualité des images
restent inchangées.

## Mesure isolée

Windows x64 10.0.26200, Ryzen 5 5600X, Rust 1.101.0, egui 0.31.1.
Comparaison de la 0.5.6 (`aa32e71` avec le seul test de mesure ajouté) et
de la 0.5.7 en mode optimisé. Aucune fenêtre, requête réseau ou image réelle.
Le test bloque les envois en utilisant un canal sans place disponible.
Chaque passage traite un début de trame et demande 8 ou 48 affiches absentes
du cache. Cinq lots de 200 passages servent d’échauffement, puis le test
chronomètre 100 lots de 200 passages.

Les valeurs sont les médianes de trois exécutions par version, en microsecondes
par passage. Les centiles portent sur le temps moyen de chaque lot.

| Affiches | Version | p50 | p95 | p99 |
|---:|:---|---:|---:|---:|
| 8 | 0.5.6 | 2,960 | 4,967 | 11,464 |
| 8 | 0.5.7 | 0,465 | 0,853 | 2,278 |
| 48 | 0.5.6 | 19,267 | 39,360 | 50,943 |
| 48 | 0.5.7 | 0,929 | 2,889 | 4,734 |

Des compilations concurrentes ont perturbé les valeurs extrêmes. Pour
48 affiches, le p50 a varié de 19,252 à 20,020 µs avant et de 0,925 à
0,975 µs après. Ces mesures concernent uniquement le coût des demandes
refusées. Le délai de chargement sur un serveur distant, la fluidité de
l’interface et le temps GPU restent à mesurer.

## Reproduire et vérifier

```powershell
cargo test --locked --release art::tests::busy_queue_cost -- --ignored --nocapture
cargo test --locked --release art::tests::full_queue_retries_visible_art_without_losing_cached_textures
```

Le second test vérifie la récupération après saturation, le maintien du cache
et le rejet d’une ancienne réponse. Si une place se libère au cours du dessin,
la demande suivante attend le rafraîchissement déclenché par la tâche.
Pour isoler ce compromis, comparer uniquement les changements de `src/art.rs`
avec la révision de référence.
