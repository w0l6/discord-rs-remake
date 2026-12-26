# FaultCord

Client Discord natif en Rust (egui), sans Electron ni navigateur intégré, avec des extensions intégrées dans l'esprit de Vencord.

> Client non officiel, contraire aux conditions d'utilisation de Discord : le compte utilisé peut être suspendu. Teste avec un compte secondaire.

## Problème connu : compte signalé pour spam

Le 26 décembre 2026, le compte utilisé pour les essais a été signalé pour spam par Discord. Environ quatre minutes après la connexion, la gateway a fermé la session (code 4003), puis refusé le token (code 4004).

- **Cause exacte** : inconnue. Le journal ne garde que les erreurs, il ne permet donc pas de la prouver.
- **Piste la plus probable** : la détection d'un client non officiel, qui s'annonce comme « FaultCord » et charge automatiquement l'historique, les profils, les membres et les invitations.
- **Messages** : dans le code, un message ne part que sur une action de l'utilisateur. Aucun envoi en boucle n'a été trouvé.

N'utilise pas FaultCord avec un compte auquel tu tiens. Le mode `--demo` ne se connecte à aucun compte.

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

## Amis, quêtes, profil

- **Ctrl+K** : va à une conversation, un ami, un salon ou un serveur (`@`, `#`, `!`, `*` pour filtrer).
- **Amis** : demandes, ajout, retrait, blocage.
- **Clic droit** : volume, muet, soundboard, amis, bloquer, ignorer et modération selon tes rôles.
- **Invitations** : les liens `discord.gg` s'affichent en carte et s'ouvrent dans l'application, comme les liens vers un salon connu.
- **Quêtes** : liste, avancement, acceptation et récompenses. FaultCord ne mesure pas le temps de jeu ou de visionnage : il faut l'application officielle pour avancer.
- **Paramètres > Profil** : pseudo, pronoms, bio, avatar, bannière, couleurs et statut. Ce que Discord réserve à Nitro le reste.

## Vocal et vidéo (`src/voice/`)

Appels de serveur et privés, caméra en 720p et partage d'écran avec le son du PC, jusqu'en 1080p à 60 images/s ou 1440p selon le compte (H264), chiffrés de bout en bout avec le protocole DAVE de Discord. Les tests font dialoguer deux clients via un faux serveur local (`mock.rs`).

Les emojis Unicode des réactions sont des images Twemoji servies par jsDelivr. En cas de souci de chargement, `%APPDATA%\FaultCord\journal.txt` garde les codes d'erreur, sans donnée personnelle.

## Pas encore fait

Envoi de sons du soundboard (ceux des autres sont joués), réduction de bruit, appuyer pour parler, captcha, recherche dans les messages, emojis animés, forums et fils, notifications.

## Tests

```
cargo test                 # hors ligne
cargo test -- --ignored    # contacte Discord et capture l'écran en mémoire
```
