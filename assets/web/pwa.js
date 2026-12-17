// Le-Continental : app web (installation sur l'écran d'accueil), commun à la connexion et à l'app.
//
// - Enregistre le service worker (page « Hors ligne » quand le serveur est injoignable).
// - Propose d'installer l'app : bouton « Installer » là où le navigateur le permet (Chrome, Edge,
//   Samsung Internet, Opera…), sinon la marche à suivre (iPhone / iPad, Firefox).
//   « Plus tard » cache la proposition pendant 30 jours ; rien ne s'affiche une fois l'app installée.

(() => {
  if ("serviceWorker" in navigator) {
    window.addEventListener("load", () => navigator.serviceWorker.register("/sw.js").catch(() => {}));
  }

  const installee = () =>
    matchMedia("(display-mode: standalone)").matches || matchMedia("(display-mode: minimal-ui)").matches ||
    navigator.standalone === true;
  if (installee()) document.documentElement.classList.add("app-installee");

  const bandeau = document.getElementById("bandeau-installer");
  if (!bandeau || installee()) return;
  const bouton = document.getElementById("installer-ok");
  const aide = document.getElementById("installer-aide");
  const CLE = "lc-installer-plus-tard";
  const TRENTE_JOURS = 30 * 24 * 3600 * 1000;
  let proposition = null;

  const reporte = () => {
    try {
      return Date.now() - Number(localStorage.getItem(CLE) || 0) < TRENTE_JOURS;
    } catch {
      return false;
    }
  };
  const montrer = (texte, avecBouton) => {
    if (reporte()) return;
    aide.innerHTML = texte;
    bouton.hidden = !avecBouton;
    bandeau.hidden = false;
  };
  const cacher = () => (bandeau.hidden = true);

  // Chrome, Edge, Samsung Internet, Opera… : le navigateur propose lui-même l'installation.
  window.addEventListener("beforeinstallprompt", (e) => {
    e.preventDefault();
    proposition = e;
    montrer("Elle s'ouvre en plein écran, comme une vraie application.", true);
  });
  bouton.addEventListener("click", async () => {
    if (!proposition) return;
    proposition.prompt();
    await proposition.userChoice.catch(() => null);
    proposition = null;
    cacher();
  });
  window.addEventListener("appinstalled", cacher);
  document.getElementById("installer-non").addEventListener("click", () => {
    try {
      localStorage.setItem(CLE, String(Date.now()));
    } catch {}
    cacher();
  });

  // Navigateurs sans bouton d'installation : on explique où le trouver.
  const ua = navigator.userAgent;
  const ios = /iPhone|iPad|iPod/i.test(ua) || (/Macintosh/.test(ua) && navigator.maxTouchPoints > 1);
  if (ios) {
    montrer("Touche <b>Partager</b> puis <b>« Sur l'écran d'accueil »</b>.", false);
  } else if (/Android/i.test(ua) && /Firefox/i.test(ua)) {
    montrer("Ouvre le menu <b>⋮</b> puis <b>« Installer »</b>.", false);
  }
})();
