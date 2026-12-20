#!/bin/sh
# Côté serveur, lancé par deploy.ps1 depuis le dossier envoyé (/tmp/le-continental-…) ; utilise sudo si besoin.
# 1. Range le dossier dans /opt/le-continental (l'ancien est gardé dans /opt/le-continental.old).
# 2. Lance install.sh, vérifie que le site répond, sinon remet l'ancienne version.
# 3. Si tout va bien, supprime l'ancienne version (/opt/le-continental.old) et les envois restés dans /tmp.
# Options : --donnees <archive>  données du PC (copiées seulement si le serveur n'en a pas)
#           --garder             garde l'ancienne version dans /opt/le-continental.old
#           --secrets <fichier>  réglages Discord du PC (secrets.env), reportés dans le .env du service
#                                puis effacés
#           --sauvegarde <archive>  copie d'abord les données actuelles du serveur dans cette archive
#                                (deploy.ps1 la rapatrie ensuite sur le PC)
#           --reinitialiser      efface les données du serveur (comptes, prêts, réglages) avant
#                                d'installer, après confirmation : on repart de zéro
set -eu
SRC=$(cd "$(dirname "$0")/.." && pwd)
APP=/opt/le-continental
SUDO=""; [ "$(id -u)" = 0 ] || SUDO="sudo"
command -v systemctl >/dev/null || { echo "systemd introuvable sur ce serveur."; exit 1; }

DONNEES=""; CLEAN=1; REINIT=0; SAUVEGARDE=""; SECRETS=""
while [ $# -gt 0 ]; do
  case "$1" in
    --donnees) DONNEES="$2"; shift 2 ;;
    --garder) CLEAN=0; shift ;;
    --clean) CLEAN=1; shift ;;
    --reinitialiser) REINIT=1; shift ;;
    --sauvegarde) SAUVEGARDE="$2"; shift 2 ;;
    --secrets) SECRETS="$2"; shift 2 ;;
    *) echo "Option inconnue : $1"; exit 1 ;;
  esac
done

# Copie des données avant toute modification (et avant un éventuel effacement) : lisible seulement
# par l'utilisateur qui déploie, le temps que deploy.ps1 la récupère.
if [ -n "$SAUVEGARDE" ] && $SUDO test -d /var/lib/le-continental; then
  $SUDO sh -c 'umask 077; tar -czf "$1" -C /var/lib/le-continental --exclude=./sauvegardes --exclude=./session.key .' sh "$SAUVEGARDE"
  $SUDO chown "$(id -u):$(id -g)" "$SAUVEGARDE"
  chmod 600 "$SAUVEGARDE"
  echo "Données du serveur copiées (rapatriées sur le PC à la fin)."
fi

if [ "$REINIT" = 1 ]; then
  echo
  echo "ATTENTION : toutes les données de Le-Continental sur ce serveur vont être effacées"
  echo "(comptes, prêts, réglages, dans /var/lib/le-continental). Impossible de revenir en arrière."
  printf "Tape SUPPRIMER pour confirmer : "
  read -r CONFIRMATION
  if [ "$CONFIRMATION" = "SUPPRIMER" ]; then
    $SUDO systemctl stop le-continental 2>/dev/null || true
    $SUDO rm -rf /var/lib/le-continental
    echo "Données du serveur effacées."
  else
    echo "Pas confirmé : les données sont gardées."
  fi
fi

if [ "$SRC" != "$APP" ]; then
  $SUDO rm -rf "$APP.old"
  if [ -d "$APP" ]; then $SUDO mv "$APP" "$APP.old"; fi
  $SUDO mv "$SRC" "$APP"
  $SUDO chown -R root:root "$APP"
  $SUDO chmod 755 "$APP/le-continental"  # l'archive faite sous Windows ne garde pas le droit d'exécution
  echo "Dossier de l'app : $APP"
fi

$SUDO env LC_DONNEES_INITIALES="$DONNEES" LC_SECRETS="$SECRETS" sh "$APP/deploy/install.sh"
[ -z "$SECRETS" ] || rm -f "$SECRETS"
[ -z "$DONNEES" ] || $SUDO rm -f "$DONNEES"

BIND=$($SUDO sh -c '. /etc/le-continental/le-continental.env 2>/dev/null; echo "${LC_BIND:-127.0.0.1:8791}"')
PORT=${BIND##*:}
probe() {
  if command -v curl >/dev/null; then curl -fsS -o /dev/null "http://127.0.0.1:$PORT/login.html"
  elif command -v wget >/dev/null; then wget -q -O /dev/null "http://127.0.0.1:$PORT/login.html"
  else return 1; fi
}
ok=0
for i in 1 2 3 4 5 6 7 8 9 10; do
  if systemctl is-active --quiet le-continental && probe 2>/dev/null; then ok=1; break; fi
  sleep 1
done

if [ "$ok" = 1 ]; then
  echo "✔ Le-Continental répond sur le port $PORT."
  if [ "$CLEAN" = 1 ]; then
    $SUDO rm -rf "$APP.old" "$APP.failed" /tmp/le-continental-*
    echo "Ancienne version et envois supprimés."
  fi
  exit 0
fi

echo "✘ Le-Continental ne répond pas. Dernières lignes du journal :"
$SUDO journalctl -u le-continental -n 20 --no-pager -o cat || true
if [ -d "$APP.old" ]; then
  echo "Retour à la version précédente…"
  $SUDO rm -rf "$APP.failed"
  $SUDO mv "$APP" "$APP.failed"
  $SUDO mv "$APP.old" "$APP"
  $SUDO systemctl restart le-continental
  echo "Version précédente remise (la version en échec est dans $APP.failed)."
fi
exit 1
