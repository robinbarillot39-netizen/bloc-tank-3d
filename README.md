# BLOC TANK 3D

Jeu de chars 3D WebGL avec éditeur de char en cubes 3D (avec budget), moteur physique/terrain compilé en **Rust (WebAssembly)** et serveur multijoueur **Rust** natif (HTTP + WebSocket, sans dépendance externe).

## Modes de jeu

- **Standard** : survie par vagues face à des chars destructibles (Normal / Vétéran) avec améliorations entre les vagues.
- **Conquête 5v5** : bataille urbaine & campagne sur 7 points de capture (`A`→`G`), parties chronométrées de **5 minutes** (l'équipe avec le plus de points gagne), Solo + Bots, Écran partagé 2J ou Multijoueur en ligne.
- **1v1 Duel** : affrontement urbain en 3 manches gagnantes contre un ami (salon par code), un inconnu (matchmaking) ou un bot tactique.
- **Battle Royale (20 joueurs)** : survie dans un désert vallonné avec tempête de sable rétrécissante, solo ou multijoueur par code.
- **Infini FFA (Chacun pour soi)** : forêt peu vallonnée avec clairières (sapins, chênes, bouleaux, buissons) — récupérez les canons et blocs sur les épaves des chars détruits et greffez-les en direct sur votre char (`G`, `1`–`6` ou Auto-greffe). Les bots pillent et se renforcent également.

## Fonctionnalités

- **Éditeur 3D avec budget** : construisez votre char cube par cube (blindages, chenilles, moteurs, boucliers, canons, lasers, mortiers, missiles, gatling…).
- **Vues caméra** : Vue 3D tactique, Poursuite et **1ère Personne (`F`)**.
- **IA tactique** : visée prédictive balistique, esquive des projectiles, ciblage prioritaire, repli/réparation et anti-blocage.
- **Classement général par mode** : Top 20 pour chacun des 5 modes, synchronisé sur le serveur Rust (`/api/leaderboard`).
- **Compte joueur par e-mail** : inscription/connexion avec hachage SHA-256 salé (`/api/auth/*`) et sauvegarde automatique du char 3D, du pseudo, des records et préférences.

## Lancer le serveur Rust

```bash
cd server
cargo build --release
./target/release/bloc-tank-server 0.0.0.0:8080 ..
```

Ouvrez ensuite `http://<votre-serveur>:8080/voxel-tank.html` dans votre navigateur.
