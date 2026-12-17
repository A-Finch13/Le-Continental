// Le-Continental : service worker de l'app web (installation sur l'écran d'accueil).
//
// Le serveur reste la seule source des données : rien de ce qui vient de /api/ n'est mis en cache,
// et les pages, scripts et styles sont toujours demandés d'abord au serveur (une mise à jour arrive
// donc tout de suite). Le cache ne sert que quand le serveur est injoignable : la page « Hors ligne »
// s'affiche alors à la place d'une erreur du navigateur.

const CACHE = "le-continental-v2"; // changer le numéro quand les fichiers en cache changent
const COQUILLE = [
  "/hors-ligne.html",
  "/hors-ligne.js",
  "/style.css",
  "/login.html",
  "/login.js",
  "/pwa.js",
  "/manifest.webmanifest",
  "/icone.svg",
  "/icone-180.png",
  "/icone-192.png",
  "/icone-512.png",
];

self.addEventListener("install", (e) => {
  e.waitUntil(caches.open(CACHE).then((c) => c.addAll(COQUILLE)).then(() => self.skipWaiting()));
});

self.addEventListener("activate", (e) => {
  e.waitUntil(
    caches.keys()
      .then((noms) => Promise.all(noms.filter((n) => n !== CACHE).map((n) => caches.delete(n))))
      .then(() => self.clients.claim()),
  );
});

self.addEventListener("fetch", (e) => {
  const req = e.request;
  const url = new URL(req.url);
  if (req.method !== "GET" || url.origin !== self.location.origin || url.pathname.startsWith("/api/")) return;

  if (req.mode === "navigate") {
    // Page : le serveur d'abord (il redirige vers la connexion si besoin), sinon « Hors ligne ».
    e.respondWith(fetch(req).catch(() => caches.match("/hors-ligne.html")));
    return;
  }
  // Fichiers : le serveur d'abord ; la copie en cache n'est gardée que pour la coquille hors ligne.
  e.respondWith(
    fetch(req)
      .then((rep) => {
        if (rep.ok && COQUILLE.includes(url.pathname)) {
          const copie = rep.clone();
          caches.open(CACHE).then((c) => c.put(url.pathname, copie));
        }
        return rep;
      })
      .catch(() => caches.match(url.pathname).then((r) => r || Response.error())),
  );
});
