# FaultCord

Client Discord natif en Rust (egui), sans Electron ni navigateur intégré, avec des extensions intégrées dans l'esprit de Vencord.

> Client non officiel, contraire aux conditions d'utilisation de Discord : le compte utilisé peut être suspendu. Teste avec un compte secondaire.

## Lancer

```
cargo run --release              # connexion par QR code ou e-mail
cargo run --release -- --demo    # essai avec des données fictives, sans compte
```

Il faut Rust et les outils C++ de Visual Studio (pour compiler OpenH264). La vidéo ne fonctionne que sous Windows.

La session est gardée dans le Gestionnaire d'identification Windows, les réglages dans `%APPDATA%\FaultCord`.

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

## Vocal et vidéo (`src/voice/`)

Appels de serveur et privés, caméra en 720p et partage d'écran jusqu'en 1080p à 60 images/s selon le compte (H264), chiffrés de bout en bout avec le protocole DAVE de Discord. Les tests font dialoguer deux clients via un faux serveur local (`mock.rs`).

Les emojis Unicode des réactions sont des images Twemoji servies par jsDelivr. En cas de souci de chargement, `%APPDATA%\FaultCord\journal.txt` garde les codes d'erreur, sans donnée personnelle.

## Pas encore fait

Son du PC pendant un partage d'écran, réduction de bruit, appuyer pour parler, captcha à la connexion, emojis animés, forums et fils, notifications.

## Tests

```
cargo test                 # hors ligne
cargo test -- --ignored    # contacte Discord et capture l'écran en mémoire
```
