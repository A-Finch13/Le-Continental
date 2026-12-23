#!/bin/sh
# Installe Le-Continental sur un serveur Linux (Debian, Ubuntu, Raspberry Pi OS…) comme service systemd.
# Lancé en root par upgrade.sh, depuis /opt/le-continental/deploy.
# Les réglages (/etc/le-continental/le-continental.env) et les données (/var/lib/le-continental)
# ne sont jamais écrasés. Si LC_DONNEES_INITIALES pointe vers une archive et que le serveur n'a pas
# encore de données, elle est installée. S'il n'y a toujours aucun compte admin, il est créé ici.
set -eu
APP=$(cd "$(dirname "$0")/.." && pwd)
DATA=/var/lib/le-continental
ENVF=/etc/le-continental/le-continental.env

BIN="$APP/le-continental"  # programme Rust, sans dépendance (la page web est dedans)
[ -x "$BIN" ] || { echo "Programme introuvable : $BIN"; exit 1; }

id le-continental >/dev/null 2>&1 || useradd --system --home-dir "$DATA" --shell /usr/sbin/nologin le-continental
mkdir -p /etc/le-continental "$DATA"

# Données du PC, au premier déploiement seulement (aucun compte ni prêt encore présent sur le serveur).
if [ -n "${LC_DONNEES_INITIALES:-}" ] && [ -f "$LC_DONNEES_INITIALES" ]; then
  if [ ! -f "$DATA/comptes.json" ] && [ ! -f "$DATA/prets.json" ]; then
    tar -xzf "$LC_DONNEES_INITIALES" -C "$DATA"
    echo "Données du PC copiées dans $DATA."
  else
    echo "Le serveur a déjà ses données : celles du PC ne sont pas copiées."
  fi
fi
chown -R le-continental:le-continental "$DATA"
chmod 700 "$DATA"

if [ ! -f "$ENVF" ]; then
  cat > "$ENVF" <<CONF
# Le-Continental n'écoute que sur la machine : Internet y accède par Tailscale Funnel (HTTPS),
# qui transmet l'adresse du visiteur (LC_PROXY=1). Redémarrer après un changement :
#   sudo systemctl restart le-continental
LC_BIND=127.0.0.1:8791
LC_DATA=$DATA
LC_PROXY=1
# Fuseau horaire : les échéances et retards sont comptés en jours locaux.
TZ=Europe/Paris
CONF
fi

# Synchro automatique depuis Black-Pearl : adresse et mot de passe repris de sa configuration,
# à chaque déploiement (un changement de mot de passe de Black-Pearl est donc suivi).
# Pour couper la synchro, ajouter LC_BP_SYNCHRO=0 dans $ENVF (cette ligne-là est gardée).
BPENV=/etc/black-pearl/black-pearl.env
ANCIEN_UMASK=$(umask); umask 077  # le fichier temporaire contient le mot de passe
grep -v -e '^LC_BP_URL=' -e '^LC_BP_MOT_DE_PASSE=' -e '^# Synchro Black-Pearl' "$ENVF" > "$ENVF.tmp" || true
if [ -f "$BPENV" ]; then
  BP_MDP=$(. "$BPENV"; printf '%s' "${BP_PASSWORD:-}")
  BP_PORT=$(. "$BPENV"; B="${BP_BIND:-0.0.0.0:8790}"; printf '%s' "${B##*:}")
  # Adresse d'écoute de Black-Pearl (ex. 127.0.0.2 derrière tailscale serve) ; 0.0.0.0 ou vide = 127.0.0.1.
  BP_HOTE=$(. "$BPENV"; B="${BP_BIND:-0.0.0.0:8790}"; H="${B%:*}"; case "$H" in ""|0.0.0.0|"$B") H=127.0.0.1 ;; esac; printf '%s' "$H")
  {
    echo "# Synchro Black-Pearl (lignes refaites à chaque déploiement, depuis $BPENV)"
    echo "LC_BP_URL=http://$BP_HOTE:$BP_PORT"
    echo "LC_BP_MOT_DE_PASSE=$BP_MDP"
  } >> "$ENVF.tmp"
  echo "Synchro Black-Pearl : activée ($BP_HOTE:$BP_PORT, toutes les 5 minutes, vers le compte admin)."
else
  echo "Black-Pearl n'est pas installé sur ce serveur : pas de synchro."
fi
# Réglages Discord envoyés depuis le PC (fichier secrets.env, jamais sur GitHub) : chaque clé
# LC_DISCORD_* ou LC_RAPPELS_* présente remplace la ligne du serveur ; les autres lignes sont gardées.
SECRETS="${LC_SECRETS:-}"
if [ -n "$SECRETS" ] && [ -f "$SECRETS" ]; then
  MOTIF='^(LC_DISCORD_[A-Z_]+|LC_RAPPELS_[A-Z_]+)='
  tr -d '\r' < "$SECRETS" | grep -E "$MOTIF" > "$ENVF.secrets" || true
  for CLE in $(cut -d= -f1 "$ENVF.secrets"); do
    grep -v "^$CLE=" "$ENVF.tmp" > "$ENVF.tmp2" || true
    mv "$ENVF.tmp2" "$ENVF.tmp"
  done
  if [ -s "$ENVF.secrets" ]; then
    cat "$ENVF.secrets" >> "$ENVF.tmp"
    echo "Réglages Discord du PC appliqués : $(cut -d= -f1 "$ENVF.secrets" | tr '\n' ' ')"
  fi
  rm -f "$ENVF.secrets" "$SECRETS"
fi
mv "$ENVF.tmp" "$ENVF"
chmod 600 "$ENVF"  # contient le mot de passe de Black-Pearl : lisible par root seulement
umask "$ANCIEN_UMASK"

# Le serveur refuse de démarrer sans compte admin : on le crée au premier déploiement.
if ! runuser -u le-continental -- env LC_DATA="$DATA" "$BIN" a-un-admin; then
  echo
  echo "Aucun compte admin sur le serveur : création maintenant."
  printf "Identifiant de l'admin : "
  read -r IDENT
  runuser -u le-continental -- env LC_DATA="$DATA" "$BIN" admin "$IDENT"
fi

install -m 644 "$APP/deploy/le-continental.service" /etc/systemd/system/le-continental.service
systemctl daemon-reload
systemctl enable le-continental >/dev/null 2>&1
systemctl restart le-continental
sleep 1
systemctl --no-pager --lines=3 status le-continental || true

# ---------- Machine Tailscale « le-continental » + Funnel (accès Internet en HTTPS) ----------
TS_SOCK=/run/le-continental-tailscale/tailscaled.sock
TSD=$(command -v tailscaled || true)
if [ -z "$TSD" ] || ! command -v tailscale >/dev/null; then
  echo
  echo "Tailscale n'est pas installé : Le-Continental n'est joignable que depuis ce serveur (127.0.0.1:8791)."
  exit 0
fi
sed "s#@TAILSCALED@#$TSD#" "$APP/deploy/le-continental-tailscale.service" > /etc/systemd/system/le-continental-tailscale.service
chmod 644 /etc/systemd/system/le-continental-tailscale.service
systemctl daemon-reload
# Démarré s'il ne tourne pas ; pas redémarré à chaque mise à jour (le site resterait joignable).
systemctl enable --now le-continental-tailscale >/dev/null 2>&1
for i in 1 2 3 4 5 6 7 8 9 10; do [ -S "$TS_SOCK" ] && break; sleep 1; done
TS="tailscale --socket=$TS_SOCK"

etat() { $TS status --json 2>/dev/null | sed -n 's/^  "BackendState": "\([^"]*\)".*/\1/p' | head -n1; }
if [ "$(etat)" != "Running" ]; then
  echo
  echo "=============================================================="
  echo " Première connexion de la machine « le-continental » à Tailscale."
  echo " Ouvre le lien qui va s'afficher et valide avec ton compte Tailscale."
  echo "=============================================================="
  # --accept-dns=false : ce deuxième Tailscale ne touche pas au DNS du serveur.
  $TS up --hostname=le-continental --accept-dns=false || {
    echo "Connexion Tailscale non terminée : relance .\\deploy.ps1 pour réessayer (l'appli, elle, est installée)."
    exit 0
  }
fi

ADRESSE=$($TS status --self --json 2>/dev/null | sed -n 's/^    "DNSName": "\([^"]*\)\.".*/\1/p' | head -n1)

if $TS funnel status 2>/dev/null | grep -q "Funnel on"; then
  echo "Funnel déjà actif."
else
  echo
  printf "Ouvrir Le-Continental à Internet maintenant (https://%s/) ? [o/N] " "$ADRESSE"
  read -r REPONSE
  case "$REPONSE" in
    o|O|oui|OUI)
      # Si Funnel n'est pas encore autorisé sur le compte Tailscale, la commande affiche le lien pour l'activer.
      $TS funnel --bg http://127.0.0.1:8791 || echo "Funnel pas activé (voir le message ci-dessus) ; relance .\\deploy.ps1 ensuite." ;;
    *)
      echo "Pas ouvert. Pour le faire plus tard :"
      echo "  sudo tailscale --socket=$TS_SOCK funnel --bg http://127.0.0.1:8791" ;;
  esac
fi

echo
echo "Adresse de Le-Continental : https://$ADRESSE/"
echo "Pense à désactiver l'expiration de la clé de la machine « le-continental »"
echo "(console Tailscale > Machines > le-continental > Disable key expiry), sinon elle se déconnecte au bout de 180 jours."
