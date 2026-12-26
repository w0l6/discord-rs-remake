# FaultCord

Client Discord natif en Rust (egui), sans Electron ni navigateur intégré, avec des extensions intégrées dans l'esprit de Vencord.

> Client non officiel, contraire aux conditions d'utilisation de Discord : le compte utilisé peut être suspendu. Teste avec un compte secondaire.

## Lancer

```
cargo run --release              # connexion par QR code
cargo run --release -- --demo    # essai avec des données fictives, sans compte
```

La session est gardée dans le Gestionnaire d'identification Windows, les réglages dans `%APPDATA%\FaultCord\extensions.json`.

## Extensions (Paramètres > Extensions)

| Nom | Effet |
|---|---|
| MessageLogger | Garde les messages supprimés et les versions modifiées (en mémoire seulement) |
| FakeBadges | Badges au choix sur ton profil, visibles par toi seul |
| ShowHiddenChannels | Montre les salons inaccessibles, sans leurs messages |
| SilentTyping | N'envoie plus « est en train d'écrire » |
| NoReplyMention | Répondre ne notifie plus |
| ClearURLs | Retire le pistage des liens envoyés |
| ShowUsernames | Affiche le nom d'utilisateur à côté du pseudo |

Pour en créer une : implémenter le trait `Plugin` (`src/plugins/mod.rs`) et l'ajouter à `builtin()`.

## Pas encore fait

Vocal, vidéo, partage d'écran, envoi de fichiers, réactions, forums et fils, liste des membres, notifications.

## Tests

```
cargo test                 # hors ligne
cargo test -- --ignored    # contacte Discord (QR code, refus d'un token invalide)
```
