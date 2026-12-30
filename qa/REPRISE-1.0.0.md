# RustFlix 1.0.0 candidate · Reprise et saisons

La fiche met en avant l’épisode à reprendre. En lecture locale, une file bornée confie l’enregistrement de la progression à un autre fil. La fin confirmée efface la reprise. En cas d’erreur de décodage, un dernier signal à zéro laisse la dernière position valide disponible. La synchronisation avec Plex reste au choix du profil connecté.

## Vérifications isolées

Les tests de `src/session.rs` couvrent un démarrage manqué, une interruption, un retour en arrière, la pause, la fin et une écriture à réessayer. Le test `narrow_season_preserves_search_and_correct_episode_time` contrôle les composants réels avec une série fictive. Les largeurs logiques sont 640, 820, 980 et 1 280, avec cinq échelles de 100 à 200 %. La largeur de 640 sert d’essai de contrainte.

## Mise en page d’une saison

Sur Windows x64, les mêmes données fictives ont servi à mesurer la révision 0.5.8 `36bf0e8` puis le code candidat. Une série de 50 passages de chauffe et 1 000 mesures par taille utilise une surface de 1 280 × 810 en mémoire. Les 32 entrées du cache conservent uniquement des libellés de lignes et sont invalidées quand la page change.

| Épisodes | Médiane avant | Médiane après | 95e centile avant | 95e centile après |
|---:|---:|---:|---:|---:|
| 24 | 57,2 µs | 32,1 µs | 92,2 µs | 51,6 µs |
| 480 | 71,3 µs | 31,7 µs | 146,2 µs | 60,1 µs |
| 2 400 | 59,1 µs | 31,5 µs | 99,1 µs | 55,8 µs |

```powershell
cargo test --release --locked bench_season_layout -- --ignored --nocapture
```

Le poste était partagé entre plusieurs compilations. Les écarts incluent les variations de charge. La mesure concerne la mise en page seule. La lecture libmpv, le réseau Plex distant, la coupure du disque pendant l’écriture, les essais d’installation et la diffusion restent à valider sur un banc dédié.
