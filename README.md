# Le-Continental

Enregistrement de prêts : on saisit un prêt, on voit ce qu'il faut rembourser, et on suit les prêts en cours, en retard ou remboursés.

Repris de la base de [Black-Pearl](https://github.com/A-Finch13/Black-Pearl), sans la trésorerie, les notifications ni les graphiques. Écrit en **Rust** : un seul programme d'environ 1 Mo, sans dépendance, la page web incluse dedans. Il occupe environ **1,6 Mo de RAM** sur le serveur (la première version, en Python, en prenait 25).

## Comptes

| Rôle | Ce qu'il peut faire |
|---|---|
| **Admin** | créer, modifier, désactiver et supprimer les comptes des banquiers et des prêteurs ; voit tous les prêts |
| **Banquier** | voit et gère tous les prêts |
| **Prêteur** | voit et gère seulement les prêts qu'il a enregistrés |

Le compte admin se crée en ligne de commande (la même commande lui redonne un mot de passe s'il est oublié) :

```bash
le-continental admin <identifiant>
```

Pour avoir un compte, une personne le **demande depuis la page de connexion** (onglet « Demander un compte ») : elle choisit son identifiant, son mot de passe et le rôle voulu, et peut laisser un message. Elle ne peut pas se connecter tant que l'admin n'a pas accepté. Dans l'onglet **Admin**, la section « Demandes de compte » (avec un compteur sur l'onglet) permet d'accepter, avec le rôle demandé ou un autre, ou de refuser (la demande est supprimée). Une même adresse ne peut envoyer que 3 demandes par heure, et 50 demandes au plus peuvent attendre.

L'admin peut aussi créer un compte directement, avec un mot de passe de départ. Désactiver un compte, changer son rôle ou son mot de passe le déconnecte aussitôt. Supprimer un compte garde ses prêts.

Le bouton **Sécurité** (en haut) permet à chacun de :

- changer son **mot de passe** (ses autres appareils sont déconnectés) ;
- activer la **double authentification** : un code à 6 chiffres donné par une appli (Google Authenticator, Aegis, 2FAS…) est ensuite demandé à chaque connexion, après le mot de passe. Pour la retirer, il faut le mot de passe et un code. **Téléphone perdu** : l'admin donne un nouveau mot de passe au compte (onglet Admin), ce qui retire aussi la double authentification ; pour l'admin lui-même, `le-continental admin <identifiant>` sur le serveur fait de même ;
- **déconnecter ses autres appareils** (celui-ci reste connecté).

### Protections

- Mots de passe hachés (PBKDF2-SHA256, 600 000 itérations) ; sessions signées (HMAC), cookie `HttpOnly`, `SameSite=Strict`, `Secure` en HTTPS, valable 30 jours.
- Limite d'essais de connexion : 5 échecs en 15 minutes bloquent l'**adresse** 15 minutes ; 10 échecs en 15 minutes sur un même **identifiant** (même depuis des adresses différentes) bloquent cet identifiant 15 minutes. Un code de double authentification faux compte comme un échec.
- En-têtes : CSP stricte (aucun script en ligne), HSTS, `Referrer-Policy: no-referrer`, `Permissions-Policy`, pas d'affichage dans un cadre.
- Au plus 64 requêtes traitées en même temps : au-delà, le serveur répond « occupé » (503) au lieu de s'épuiser.
- **Journal des actions** (`journal.jsonl`, onglet Admin) : connexions (réussies et refusées, avec l'adresse), prêts ajoutés, modifiés, remboursés, supprimés et restaurés, comptes, badges, votes Discord, sécurité des comptes. Jamais de mot de passe ni de code.
- **Corbeille** : un prêt supprimé y reste 30 jours (en bas de l'Historique) ; son auteur, un banquier ou l'admin peut le restaurer. Un prêt supprimé **dans Black-Pearl** y part aussi à la synchro, marqué « supprimé dans Black-Pearl » (pas de restauration ici : la synchro le supprimerait encore ; il se recrée dans Black-Pearl), noté dans le journal, et l'admin voit une alerte dans le Menu jusqu'à ce qu'il clique sur « OK ».

## Fonctionnalités

La page a trois onglets :

- **Menu** : saisie d'un prêt. Pseudo et somme suffisent : le bloc **Conditions** (taux, malus par jour de retard, dates, échéances rapides) est pré-rempli par les **Réglages** du compte (taux de départ, malus, délai de remboursement, taux maximum en retard). Aperçu en direct du montant à rembourser et de ce que coûtera un retard. Alertes des prêts en retard et à rendre bientôt.
- **Historique** : en haut, **tes chiffres** (calculés sur tes propres prêts : nombre, total prêté, reste à encaisser, retards). Puis le **résumé par banquier / prêteur** : nombre de prêts, perles prêtées, gains (intérêts des prêts remboursés, et en petit ceux à venir), en cours (dont en retard) et remboursés ; admin et banquiers voient tout le monde, un prêteur sa propre ligne. Chaque ligne a un bouton **Voir tous ses prêts** (et la ligne Total **Voir tous les prêts**) : c'est lui qui affiche, en dessous, le **détail** (une carte par prêt, recherche par pseudo, filtres par statut, « Marquer remboursé » / « Modifier » / « Supprimer »), que **Masquer** referme. **Modifier** change le pseudo, la somme, le taux, le malus, les dates ou la note d'un prêt (le remboursement et le taux maximum en retard sont gardés ; la carte indique ensuite qui l'a modifié et quand). Les prêts repris de Black-Pearl se modifient dans Black-Pearl.

  - **Versement** : le client rend une partie ; le montant (et la date, aujourd'hui par défaut) est noté sur la carte et le reste à payer baisse (rappels, chiffres et export compris). Le versement qui couvre tout marque le prêt remboursé à sa date ; « Retirer » annule un versement saisi par erreur (et rouvre le prêt s'il l'avait soldé).
  - **Évolution sur 90 jours** : graphique de l'encours (perles prêtées pas encore rendues) et des gains cumulés (intérêts des prêts remboursés), avec le détail au survol et « Voir les chiffres » (un point par semaine). L'admin et les banquiers choisissent ce qui est affiché : **Tout le monde** (total de tous les prêts), **Comparer : en cours** (une courbe d'encours par banquier / prêteur : les 5 plus gros, le reste regroupé dans « Autres »), **Comparer : perles données** (le total prêté par chacun depuis le début, prêts rendus compris) ou **une seule personne**.
  - **Exporter en CSV** : les prêts que l'on voit, en tableau pour Excel, LibreOffice ou Google Sheets (séparateur « ; », virgule décimale). Une cellule qui commencerait par `=`, `+`, `-` ou `@` est neutralisée : un pseudo piégé ne devient jamais une formule.
- **Admin** (visible seulement par l'admin) : demandes de compte à accepter ou refuser, création directe de comptes, liste filtrable par rôle, changement de rôle, nouveau mot de passe, désactivation et suppression ; badges des clients ; **journal des actions** (les 500 dernières, avec recherche).

L'onglet ouvert est gardé dans l'adresse (`#menu`, `#historique`, `#admin`).

**Sur téléphone** (toutes marques, de 280 px de large, Galaxy Fold plié, aux grands écrans, en portrait comme en paysage) : les onglets passent en bas de l'écran, à portée de pouce, avec leur compteur en pastille ; la barre du haut tient sur deux lignes et défile avec la page ; le résumé par banquier / prêteur devient une carte par personne (aussi sur tablette) ; la bulle du guide se pose en bas de l'écran (ou en haut quand elle explique les onglets). Les encoches et bords arrondis (iPhone, Android) sont respectés.

**Guide** : une visite guidée sur les vrais éléments de la page. À chaque étape, le guide ouvre le bon onglet, fait défiler jusqu'à l'élément expliqué, l'entoure (le reste s'assombrit) et affiche une bulle à côté ; les étapes s'adaptent au rôle (prêteur, banquier, admin) et à ce qui existe (un vrai prêt sert d'exemple). Elle est **obligatoire jusqu'au bout la première fois** pour chaque compte (enregistré sur le serveur, champ `guide_fait`) : pas de « Passer » ni d'Échap tant qu'elle n'a pas été terminée. Ensuite, le bouton **Guide**, en haut, la relance quand on veut (et là on peut la quitter).

**Badges des clients** (comme dans Black-Pearl). **Fidèle** et **VIP** sont décidés par le groupe de banquiers et **donnés à la main par l'admin**. Dès qu'un client franchit une étape, il reçoit tout seul le badge **« Fidèle · en validation »** ou **« VIP · en validation »**, vu par tout le monde, jusqu'à la décision. L'admin décide dans **Admin › Badges des clients** (filtres En validation, Fidèles, VIP, Tous ; un menu par client : Aucun badge, Fidèle, VIP, ou « Refuser le passage » : le badge en validation disparaît alors, sans rien donner).

| Badge | Quand |
|---|---|
| **Fidèle · en validation** | au moins **5 prêts** et **60 000 perles** empruntées au total, sans badge encore donné ni refusé |
| **VIP · en validation** | au moins **20 prêts**, **200 000 perles** empruntées, et remboursé en moyenne au moins **3 jours avant l'échéance** (sur les prêts remboursés ; un retard compte en négatif), VIP pas encore donné ni refusé |
| **Fidèle** / **VIP** | donné par l'admin |
| **Fidèle 2/5 prêts · 25k/60k** | progression (admin et banquiers) |
| **Nouveau client** | automatique : aucun prêt encore remboursé |
| **Signalé** | automatique : un prêt impayé plus de 7 jours après l'échéance (le client ne passe alors plus en validation ; un badge déjà donné reste, à retirer à la main si le groupe le décide) |

Tout est calculé sur **tous** les prêts du client, quel que soit le banquier ou le prêteur qui les a faits (pseudo sans tenir compte des majuscules ni des émojis : « Linven 🪐 » et « Linven » sont le même client). Les badges s'affichent sur les cartes de l'Historique et, dans le Menu, sur la fiche du client qui apparaît en tapant son pseudo. Un prêteur voit tous les badges, mais pas la progression, et les chiffres seulement des clients à qui il a prêté. Les décisions (badge donné ou passage refusé, par qui, quand) sont gardées dans `badges.json` ; les seuils sont dans `CONDITIONS` (`src/clients.rs`).

**Sondages Discord** : quand un client passe en validation, un sondage de **24 h** (OUI / NON) part dans un salon Discord, en mentionnant le rôle Banquier (`ROLES` dans `src/discord.rs`), avec au-dessus le nombre de prêts et la somme totale empruntée : « X respecte les conditions de passage en tant que client fidèle, validez-vous son passage en tant que client fidèle ? » (« client VIP » pour VIP). Le serveur relit le sondage chaque minute : dès que **4 personnes** ont voté, ou à la fin des 24 h, la décision est appliquée sur le site : plus de OUI que de NON, le badge est donné ; sinon (égalité comprise), le passage est refusé. La carte du client indique « vote Discord (3 OUI, 1 NON) ». Si l'admin décide à la main avant la fin du vote, sa décision est gardée. Un sondage terminé sans aucun vote ne décide rien. Au premier démarrage, les clients déjà en validation ne reçoivent pas de sondage automatique : le bouton **Envoyer le sondage Discord** (Admin › Badges des clients) le lance, et sert aussi à le relancer.

Réglage, sur le serveur, dans `/etc/le-continental/le-continental.env` (gardé par les déploiements), puis `sudo systemctl restart le-continental` :

| Variable | Rôle |
|---|---|
| `LC_DISCORD_WEBHOOK` | adresse du webhook du salon (Discord › paramètres du salon › Intégrations › Webhooks). Secrète : ne jamais la mettre dans le code ni sur GitHub |
| `LC_DISCORD_VOTANTS` | nombre de votes qui suffit pour décider (défaut 4) |
| `LC_DISCORD_CLIENTS` | facultatif : webhook du salon **des clients**, où chaque client reçoit ses rappels (vide = pas de rappels aux clients). Secrète, comme l'autre |
| `LC_RAPPELS_CLIENTS_HEURE` | heure d'envoi des rappels aux clients, de 0 à 23 (défaut 10) |

Le bouton **Tester Discord** (Admin › Badges des clients) poste un sondage d'essai d'une heure, marqué « ignorez », et vérifie que le serveur arrive à le relire : sans aucun effet sur le site. L'envoi passe par `curl` (Discord demande HTTPS). Suivi des sondages dans `annonces.json`.

**Rappels Discord des échéances** : chacun les règle pour lui-même dans **Menu › Rappels Discord** (désactivés par défaut) :

- **Recevoir mes rappels** : oui ou non ;
- **Mon identifiant Discord** : pour être mentionné (et notifié) ; sans lui, le message porte seulement le nom du compte. Il se trouve dans Discord › Paramètres › Avancés › Mode développeur, puis clic droit sur son nom › Copier l'identifiant ;
- **Heure d'envoi** (10 h par défaut, heure du serveur) ;
- **Me rappeler** : la veille de l'échéance, le jour même, et/ou les retards (à J+1, J+3, J+7, puis chaque semaine).

Chaque personne reçoit **un seul message par jour**, dans le salon des sondages (réservé aux banquiers et prêteurs), qui regroupe tous **ses** prêts concernés (ceux qu'elle a enregistrés ; ceux de Black-Pearl sont ceux de l'admin), et seule elle peut être notifiée.

**Pseudos fusionnés** : quand un joueur a plusieurs pseudos que la règle des émojis ne réunit pas (« Linven2 », une faute de frappe), l'admin le rattache au pseudo principal (Admin › Badges des clients › « Rattacher un autre pseudo… »). Ses prêts, son badge, son identifiant Discord et ses rappels sont alors réunis ; « Séparer » annule. Les prêts ne sont pas réécrits (une synchro Black-Pearl les remettrait) : la table est gardée dans `alias.json`.

**Rappels aux clients** : l'admin et les banquiers enregistrent l'**identifiant Discord d'un client** (« Discord du client » sur les cartes de l'Historique et dans Admin › Badges des clients ; « Linven 🪐 » et « Linven » sont le même client). Si `LC_DISCORD_CLIENTS` est réglé, chaque client reçoit alors **son propre message** dans le salon des clients, une fois par jour à partir de `LC_RAPPELS_CLIENTS_HEURE` : la veille de l'échéance, le jour même, et en retard à J+1, J+3, J+7 puis chaque semaine. Le message ne montre que ses prêts (reste à payer, échéance, hausse du taux en retard) et mentionne son prêteur si celui-ci a donné son identifiant dans ses rappels. **Relancer sur Discord** lui envoie tout de suite la liste de tous ses prêts en cours. Identifiants des clients gardés dans `contacts.json`. **M'envoyer un essai** poste tout de suite son rappel du jour, marqué « Essai ». Le jour du dernier envoi de chacun est gardé dans `rappels.json`.

Limites de saisie : malus de retard **100 %/jour au maximum** (aussi appliqué au calcul des anciens prêts et de ceux de Black-Pearl), taux d'intérêt 1000 % au maximum.

## App web (installation sur le téléphone)

Le-Continental s'installe comme une application, sans store : elle s'ouvre alors en plein écran depuis son icône (un jeton de casino doré, pour ne pas la confondre avec la perle noire de Black-Pearl), sans barre d'adresse.

- **Android** (Chrome, Samsung Internet, Edge, Opera…) : un bandeau « Installe Le-Continental sur ton téléphone » apparaît sur la page de connexion et dans le Menu, avec un bouton **Installer**. Firefox : menu ⋮ puis « Installer ».
- **iPhone / iPad** : le bandeau explique la marche à suivre (bouton **Partager**, puis « Sur l'écran d'accueil »).
- **Ordinateur** (Chrome, Edge) : bouton **Installer** du bandeau, ou l'icône d'installation dans la barre d'adresse.

« Plus tard » cache le bandeau pendant 30 jours ; il ne s'affiche plus une fois l'app installée. Un appui long sur l'icône propose deux raccourcis (Nouveau prêt, Historique), et l'icône affiche le nombre de prêts en retard quand le téléphone le permet.

Les données restent sur le serveur : rien de ce qui vient de l'API n'est gardé sur le téléphone, et l'app prend toujours la dernière version de la page. Si le serveur est injoignable, une page « Pas de connexion » s'affiche et se recharge seule au retour du réseau.

L'installation demande que le site soit servi en **HTTPS** (c'est le cas derrière Tailscale Funnel) ou ouvert sur `localhost`.

## Synchro avec Black-Pearl

Tout ce qui concerne Black-Pearl n'est visible que par l'**admin** : les autres comptes ne voient ni la synchro, ni le bouton d'import, ni la mention « Black-Pearl » (pour eux, un prêt repris est un prêt de l'admin, qu'ils ne peuvent pas modifier ; le serveur ne leur envoie pas non plus l'identifiant Black-Pearl). Un prêt repris se modifie dans Black-Pearl : Le-Continental refuse de le changer, puisque la synchro remplacerait la modification.

**Automatique (sur le serveur)** : toutes les 5 minutes, Le-Continental récupère les prêts de Black-Pearl et les range sous le compte admin. Ce qui est ajouté, versé, remboursé ou supprimé dans Black-Pearl apparaît dans Le-Continental au plus 5 minutes après (la page se rafraîchit seule chaque minute). Aucun prêt ne remonte vers Black-Pearl. **Badges communs** : à chaque synchro, Le-Continental reprend les décisions prises dans Black-Pearl (la plus récente gagne), puis lui envoie la progression et le badge de chaque client, calculés sur les prêts de tous : le statut est le même des deux côtés. Le bouton « Synchroniser » de Black-Pearl lance l'échange tout de suite. Dans l'**Historique**, une ligne montre l'état de la synchro (vert : à jour ; rouge : la raison de l'échec) et l'admin a un bouton **Synchroniser maintenant**. Les cartes reprises portent la mention « Black-Pearl ».

Le déploiement règle tout : l'adresse et le mot de passe de Black-Pearl sont lus dans `/etc/black-pearl/black-pearl.env`, à chaque déploiement. Réglages possibles dans `/etc/le-continental/le-continental.env` (puis `sudo systemctl restart le-continental`) :

| Variable | Rôle |
|---|---|
| `LC_BP_COMPTE` | identifiant du compte qui reçoit les prêts (défaut : le compte admin) |
| `LC_BP_INTERVALLE` | secondes entre deux synchros (défaut 300) |
| `LC_BP_SYNCHRO=0` | coupe la synchro |

Si Black-Pearl refuse le mot de passe, la synchro se met en pause (pour ne pas faire bloquer l'adresse par Black-Pearl) jusqu'au prochain clic sur « Synchroniser maintenant ». Si Black-Pearl est arrêté, rien n'est effacé : la synchro reprend quand il revient.

**À la main (admin)** : Black-Pearl › **Historique › Exporter JSON**, puis Le-Continental › **Historique › Importer de Black-Pearl**. Les prêts sont rangés sous ton compte ; réimporter met à jour sans doublon et ne supprime rien.

Un remboursement partiel apparaît en « déjà versé » avec le reste dû.

## Règle de calcul

- **À rembourser** = somme prêtée + taux % de la somme prêtée.
- **Retard** : le malus s'ajoute au taux **chaque jour de retard** (jusqu'au remboursement), sans que le taux total dépasse le **taux maximum** (15 % par défaut, réglable ; gardé dans chaque prêt à sa création). Exemple : 10 % de base et + 2 %/jour donnent 12 % à J+1, 14 % à J+2, puis 15 % dès J+3.
- Les montants sont **entiers** : un montant avec des décimales est arrondi à l'unité supérieure (312,5 donne 313).

## Lancer

Il faut [Rust](https://rustup.rs).

```bash
cargo run --release -- admin <identifiant>   # la première fois
cargo run --release                          # s'ouvre sur http://127.0.0.1:8091
cargo test                                   # tests des calculs et des mots de passe
```

La page web (`assets/web/`) est incluse dans le programme à la compilation : après l'avoir modifiée, relancer `cargo run`.

Les données sont dans `data/` (dossier courant, ou `LC_DATA`), qui n'est jamais envoyé sur GitHub :

| Fichier | Contenu |
|---|---|
| `prets.json` | les prêts |
| `comptes.json` | les comptes (mots de passe hachés, clés de double authentification) |
| `reglages.json` | les réglages de chaque compte (valeurs pré-remplies, taux maximum) |
| `session.key` | clé qui signe les sessions (la supprimer déconnecte tout le monde) |
| `corbeille.json` | les prêts supprimés depuis moins de 30 jours |
| `journal.jsonl` | le journal des actions (archivé dans `journal.1.jsonl` au-delà de 2 Mo) |
| `sauvegardes/` | les 30 dernières versions de `prets.json`, `comptes.json` et `badges.json`, copiées avant chaque modification |

## Mettre en ligne (accès pour les autres)

Le-Continental s'installe sur le serveur Linux comme service `le-continental` (le programme est compilé pour Linux par `deploy.ps1` avec `cargo zigbuild`, comme Orm-App : il faut la cible `x86_64-unknown-linux-musl`, `cargo-zigbuild` et le paquet Python `ziglang`), et s'ouvre à Internet en **HTTPS** avec **Tailscale Funnel**, par sa propre machine Tailscale nommée `le-continental`. L'adresse est donc `https://le-continental.<ton-tailnet>.ts.net/` : pas de nom de domaine à acheter, pas de port à ouvrir sur la box, certificat automatique, et rien d'autre du serveur (PROMETHEUS…) n'est exposé.

```powershell
.\deploy.ps1                 # vers finch@192.168.1.75
.\deploy.ps1 -SansDonnees    # sans copier le data/ de ce PC
```

Au premier déploiement, dans le terminal :

1. le mot de passe **sudo** ;
2. l'identifiant et le mot de passe du **compte admin**, s'il n'existe pas encore ;
3. un **lien Tailscale** à ouvrir pour ajouter la machine `le-continental` à ton compte ;
4. la **confirmation** pour l'ouvrir à Internet (Funnel). Si Funnel n'est pas encore autorisé sur ton compte Tailscale, un lien s'affiche pour l'activer : relance ensuite `.\deploy.ps1`.

Puis, une fois, dans la console Tailscale : **Machines › le-continental › Disable key expiry**, sinon la machine se déconnecte au bout de 180 jours.

**Webhooks Discord depuis le PC** : un fichier `secrets.env` à côté de `deploy.ps1` (jamais envoyé sur GitHub) peut contenir des lignes `LC_DISCORD_…=` et `LC_RAPPELS_…=` ; à chaque déploiement, elles remplacent celles du serveur dans `/etc/le-continental/le-continental.env` (les autres lignes sont gardées), et le fichier envoyé est effacé du serveur. Les autres variables y sont ignorées.

À chaque déploiement, une **copie des données du serveur** (prise avant la mise à jour) est rapatriée dans `sauvegardes-serveur\` sur le PC (les 20 dernières sont gardées ; dossier jamais envoyé sur GitHub, à ne pas partager : il contient les comptes).

Les mises à jour se font avec la même commande : rien n'est redemandé, les données du serveur ne sont jamais écrasées, et si la nouvelle version ne répond pas, l'ancienne est remise. Une fois la nouvelle version vérifiée, l'ancienne et les envois sont supprimés du serveur (`-GarderAncienne` pour la garder). Pour repartir de zéro sur le serveur (comptes, prêts et réglages effacés, après avoir tapé `SUPPRIMER`) : `.\deploy.ps1 -Reinitialiser`.

| Sur le serveur | |
|---|---|
| `/opt/le-continental` | le programme et les scripts d'installation |
| `/var/lib/le-continental` | les données (comptes, prêts, réglages, badges des clients, sondages Discord) |
| `/etc/le-continental/le-continental.env` | réglages du service (écoute sur `127.0.0.1:8791` seulement) |
| service `le-continental-tailscale` | le deuxième Tailscale (mode userspace : ne touche ni au réseau ni au DNS du serveur) |

Fermer l'accès Internet : `sudo tailscale --socket=/run/le-continental-tailscale/tailscaled.sock funnel reset`.

Les autres ouvrent l'adresse, cliquent sur « Demander un compte », et l'admin accepte leur demande dans l'onglet **Admin**. Derrière Funnel (`LC_PROXY=1`), l'adresse réelle du visiteur est lue dans `X-Forwarded-For` (pour la limite d'essais) et le cookie de session est marqué `Secure`.

## Structure

```
src/
  main.rs                   démarrage, commandes admin et a-un-admin
  serveur.rs                serveur web (API, connexion, limite d'essais, fichiers de la page)
  pret.rs                   règles de calcul (intérêts, malus de retard, arrondi)
  prets.rs                  enregistrement, modification et corbeille des prêts, droits d'accès, import Black-Pearl
  comptes.rs                comptes, mots de passe, sessions et double authentification
  totp.rs                   codes de double authentification (TOTP)
  journal.rs                journal des actions
  reglages.rs               réglages de chaque compte
  synchro.rs                synchro automatique depuis Black-Pearl
  clients.rs                badges des clients (en validation, Fidèle et VIP donnés par l'admin, Signalé)
  discord.rs                sondages Discord du passage Fidèle / VIP, décision d'après les votes, envoi des rappels
  rappels.rs                rappels des échéances : réglages de chacun, messages des prêteurs et des clients
  outils.rs                 fichiers JSON, dates, saisies
assets/web/                 pages : index.html, login.html, style.css, app.js, login.js (incluses dans le programme)
deploy.ps1                  déploiement sur le serveur (depuis Windows)
deploy/                     installation côté serveur : install.sh, upgrade.sh, services systemd
```

## Licence

MIT, voir [LICENSE](LICENSE).
