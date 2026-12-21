// Le-Continental : onglets Menu (saisie), Historique (cartes des prêts) et Admin (comptes).

const UNITE = "perles"; // monnaie affichée à côté des montants

const $ = (id) => document.getElementById(id);
const formulaire = $("formulaire");

let moi = null;
let prets = [];
let comptes = [];
let clients = {}; // badges des clients, par pseudo en minuscules sans émojis (calculés par le serveur)
let conditions = null; // seuils des badges
let filtrePrets = "";
let filtreComptes = "";

// ---------- Outils ----------

const nombre = (texte) => parseFloat(String(texte).replace(",", ".").replace(/\s/g, ""));
const entierSuperieur = (v) => Math.ceil(v - 1e-9); // même arrondi que pret.py
const chiffre = (v) => Math.round(v).toLocaleString("fr-FR");
const montant = (v) => `${chiffre(v)} ${UNITE}`;
const jourISO = (d) => new Date(d.getTime() - d.getTimezoneOffset() * 60000).toISOString().slice(0, 10);
const dateDe = (iso) => new Date(iso.slice(0, 10) + "T00:00:00");
const dateCourte = (iso) => dateDe(iso).toLocaleDateString("fr-FR", { day: "numeric", month: "short" });
const dateLongue = (iso) => dateDe(iso).toLocaleDateString("fr-FR", { day: "numeric", month: "long", year: "numeric" });
const pluriel = (n, mot) => `${n} ${mot}${n > 1 ? "s" : ""}`;
const ROLES = { admin: "Admin", banquier: "Banquier", preteur: "Prêteur" };
const STATUTS = { en_cours: "En cours", en_retard: "En retard", rembourse: "Remboursé" };

// Texte sûr dans du HTML, y compris entre guillemets d'un attribut (title="…", aria-label="…").
const ECHAPPES = { "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" };
const echapper = (texte) => String(texte ?? "").replace(/[&<>"']/g, (c) => ECHAPPES[c]);

async function api(methode, adresse, corps) {
  const reponse = await fetch(adresse, {
    method: methode,
    headers: corps ? { "Content-Type": "application/json" } : {},
    body: corps ? JSON.stringify(corps) : undefined,
  });
  if (reponse.status === 401 && adresse !== "/api/moi/mot-de-passe") {
    location.href = "/login.html"; // session expirée ou compte désactivé
    throw new Error("Connexion nécessaire.");
  }
  const donnees = await reponse.json().catch(() => ({}));
  if (!reponse.ok) throw new Error(donnees.erreur || "Erreur du serveur.");
  return donnees;
}

function afficherMessage(element, texte, type) {
  element.textContent = texte;
  element.className = "message " + (type || "");
}

// Deuxième clic pour confirmer (pas de boîte de dialogue).
function confirme(bouton, rafraichir) {
  if (bouton.classList.contains("confirm")) return true;
  bouton.classList.add("confirm");
  bouton.textContent = "Confirmer ?";
  setTimeout(rafraichir, 3000);
  return false;
}

// Filtres en pastilles : une seule allumée à la fois.
function brancherFiltres(groupe, choisir) {
  groupe.addEventListener("click", (e) => {
    const chip = e.target.closest(".chip");
    if (!chip) return;
    groupe.querySelectorAll(".chip").forEach((c) => c.classList.toggle("on", c === chip));
    choisir(chip.dataset.filtre);
  });
}

document.querySelectorAll("[data-unite]").forEach((el) => (el.textContent = UNITE));

// ---------- Onglets ----------

const VUES = ["menu", "historique", "admin"];
const onglets = document.querySelectorAll(".tabs [data-vue]");

function vueDemandee() {
  const vue = location.hash.slice(1);
  if (!VUES.includes(vue) || (vue === "admin" && moi.role !== "admin")) return "menu";
  return vue;
}

function montrerVue() {
  const vue = vueDemandee();
  onglets.forEach((b) => b.setAttribute("aria-selected", String(b.dataset.vue === vue)));
  VUES.forEach((v) => ($("vue-" + v).hidden = v !== vue));
}

onglets.forEach((b) =>
  b.addEventListener("click", () => {
    location.hash = b.dataset.vue; // garde l'onglet au rechargement de la page
    window.scrollTo(0, 0);
  })
);
window.addEventListener("hashchange", montrerVue);

// ---------- Session ----------

$("deconnexion").addEventListener("click", async () => {
  await api("POST", "/api/deconnexion", {}).catch(() => {});
  location.href = "/login.html";
});

// Panneau « Sécurité » : mot de passe, double authentification, appareils connectés.
$("bouton-mdp").addEventListener("click", () => {
  const panneau = $("panneau-securite");
  panneau.hidden = !panneau.hidden;
  if (!panneau.hidden) {
    majTotp();
    $("form-mdp").actuel.focus();
  }
});
$("fermer-mdp").addEventListener("click", () => ($("panneau-securite").hidden = true));

$("form-mdp").addEventListener("submit", async (e) => {
  e.preventDefault();
  const form = e.target;
  try {
    await api("POST", "/api/moi/mot-de-passe", Object.fromEntries(new FormData(form)));
    form.reset();
    afficherMessage($("message-mdp"), "Mot de passe changé. Tes autres sessions sont déconnectées.", "ok");
  } catch (err) {
    afficherMessage($("message-mdp"), err.message, "erreur");
  }
});

function majTotp() {
  const actif = Boolean(moi?.totp);
  $("etat-totp").textContent = actif ? "Active" : "Inactive";
  $("etat-totp").className = `tag ${actif ? "tag-actif" : "tag-inactif"}`;
  $("totp-inactif").hidden = actif;
  $("form-totp-retirer").hidden = !actif;
  if (actif) $("totp-etapes").hidden = true;
}

$("totp-preparer").addEventListener("click", async () => {
  try {
    const r = await api("POST", "/api/moi/totp/preparer", {});
    $("totp-cle").textContent = r.cle.match(/.{1,4}/g).join(" "); // par groupes de 4, plus facile à recopier
    $("totp-lien").href = r.lien;
    $("totp-etapes").hidden = false;
    $("totp-preparer").hidden = true;
    afficherMessage($("message-totp"), "");
    $("form-totp-activer").code.focus();
  } catch (err) {
    afficherMessage($("message-totp"), err.message, "erreur");
  }
});

$("form-totp-activer").addEventListener("submit", async (e) => {
  e.preventDefault();
  try {
    moi = await api("POST", "/api/moi/totp/activer", { code: e.target.code.value });
    e.target.reset();
    $("totp-preparer").hidden = false;
    majTotp();
    afficherMessage($("message-totp"), "Double authentification activée : le code sera demandé à chaque connexion.", "ok");
  } catch (err) {
    afficherMessage($("message-totp"), err.message, "erreur");
  }
});

$("form-totp-retirer").addEventListener("submit", async (e) => {
  e.preventDefault();
  try {
    moi = await api("POST", "/api/moi/totp/desactiver", Object.fromEntries(new FormData(e.target)));
    e.target.reset();
    majTotp();
    afficherMessage($("message-totp"), "Double authentification retirée.", "ok");
  } catch (err) {
    afficherMessage($("message-totp"), err.message, "erreur");
  }
});

$("fermer-sessions").addEventListener("click", async (e) => {
  if (!confirme(e.target, () => {
    e.target.classList.remove("confirm");
    e.target.textContent = "Déconnecter mes autres appareils";
  })) return;
  try {
    await api("POST", "/api/moi/sessions", {});
    afficherMessage($("message-sessions"), "Tes autres appareils sont déconnectés. Celui-ci reste connecté.", "ok");
  } catch (err) {
    afficherMessage($("message-sessions"), err.message, "erreur");
  }
  e.target.classList.remove("confirm");
  e.target.textContent = "Déconnecter mes autres appareils";
});

// ---------- Menu : saisie d'un prêt ----------

let reglages = { taux: null, malus: null, delai: 7, plafond: 15 };
const pourcent = (v) => `${Number(v).toLocaleString("fr-FR")} %`;
const enTexte = (v) => (v === null || v === undefined ? "" : String(v).replace(".", ","));
const lire = (champ) => (champ.value.trim() === "" ? null : nombre(champ.value));
const joursEntre = (a, b) => Math.round((dateDe(b) - dateDe(a)) / 86400000);
const plusJours = (iso, n) => jourISO(new Date(dateDe(iso).getTime() + n * 86400000));

// Même règle que pret.py : le malus s'ajoute chaque jour de retard, plafonné.
const tauxEnRetard = (taux, malus, jours, plafond) =>
  jours <= 0 || malus <= 0 ? taux : Math.min(taux + malus * jours, Math.max(taux, plafond));
const aRembourser = (capital, taux) => {
  const c = entierSuperieur(capital);
  const interets = entierSuperieur((c * taux) / 100);
  return { capital: c, interets, total: c + interets };
};

// Pré-remplit le formulaire avec les réglages du compte.
function appliquerReglages() {
  formulaire.taux.value = enTexte(reglages.taux);
  $("taux-curseur").value = Math.min(reglages.taux ?? 0, 50);
  formulaire.malus.value = enTexte(reglages.malus);
  const aujourdhui = jourISO(new Date());
  formulaire.date_pret.value = aujourdhui;
  formulaire.date_rendu.value = plusJours(aujourdhui, reglages.delai ?? 7);
  // Le bouton d'échéance qui correspond au délai par défaut est mis en avant.
  document.querySelectorAll(".presets [data-jours]").forEach((b) =>
    b.classList.toggle("defaut", Number(b.dataset.jours) === reglages.delai)
  );
  // Conditions repliées si les réglages donnent un taux, sinon ouvertes pour le saisir.
  $("conditions").open = reglages.taux === null || reglages.taux === undefined;
}

function remplirFormReglages() {
  const f = $("form-reglages");
  for (const cle of ["taux", "malus", "delai", "plafond"]) f[cle].value = enTexte(reglages[cle]);
}

// Résumé du bloc « Conditions » replié : taux, malus et date de rendu.
function majResumeConditions() {
  const taux = lire(formulaire.taux);
  const malus = lire(formulaire.malus);
  const tauxOk = taux !== null && taux >= 0;
  $("res-taux").textContent = tauxOk ? pourcent(taux) : "à définir";
  $("res-taux").parentElement.classList.toggle("manque", !tauxOk);
  $("res-malus").textContent = malus > 0 ? `+ ${pourcent(malus)}/j (max ${pourcent(reglages.plafond ?? 15)})` : "aucun";
  const { date_pret: debut, date_rendu: rendu } = formulaire;
  const renduOk = debut.value && rendu.value && rendu.value >= debut.value;
  $("res-rendu").textContent = renduOk ? `${dateCourte(rendu.value)} (${joursEntre(debut.value, rendu.value)} j)` : "à définir";
  $("res-rendu").parentElement.classList.toggle("manque", !renduOk);
}

function majApercu() {
  majResumeConditions();
  const { date_pret: debut, date_rendu: rendu } = formulaire;
  if (debut.value && rendu.value) {
    const jours = joursEntre(debut.value, rendu.value);
    $("apercu-echeance").textContent =
      jours < 0 ? "avant la date du prêt !" : `${dateLongue(rendu.value)} · ${pluriel(jours, "jour")}`;
  } else {
    $("apercu-echeance").textContent = "—";
  }

  const capital = lire(formulaire.capital);
  const taux = lire(formulaire.taux);
  const malus = lire(formulaire.malus) ?? 0;
  if (!(capital > 0) || !(taux >= 0) || !(malus >= 0)) {
    $("total").textContent = "0";
    $("barre-capital").style.width = "100%";
    $("barre-interets").style.width = "0%";
    for (const id of ["apercu-capital", "apercu-interets", "apercu-malus"]) $(id).textContent = "—";
    return;
  }
  const r = aRembourser(capital, taux);
  $("total").textContent = chiffre(r.total);
  const part = r.total > 0 ? (r.interets / r.total) * 100 : 0;
  $("barre-capital").style.width = `${100 - part}%`;
  $("barre-interets").style.width = `${part}%`;
  $("apercu-capital").textContent = montant(r.capital);
  $("apercu-interets").textContent = `+ ${montant(r.interets)} (${pourcent(taux)})`;

  const plafond = reglages.plafond ?? 15;
  const tauxMax = tauxEnRetard(taux, malus, 100000, plafond);
  if (malus > 100) {
    $("apercu-malus").textContent = "malus trop élevé : 100 %/jour au maximum";
  } else if (malus > 0 && tauxMax > taux) {
    const joursMax = Math.ceil((tauxMax - taux) / malus);
    $("apercu-malus").textContent =
      `${pourcent(tauxEnRetard(taux, malus, 1, plafond))} à J+1 … max ${pourcent(tauxMax)} dès J+${joursMax} ` +
      `(${montant(aRembourser(capital, tauxMax).total)})`;
  } else {
    $("apercu-malus").textContent = "aucun malus";
  }
}

// Curseur et champ du taux synchronisés.
$("taux-curseur").addEventListener("input", () => {
  formulaire.taux.value = $("taux-curseur").value.replace(".", ",");
  majApercu();
});
formulaire.taux.addEventListener("input", () => {
  const taux = lire(formulaire.taux);
  if (taux !== null && !Number.isNaN(taux)) $("taux-curseur").value = Math.min(taux, 50);
});

formulaire.addEventListener("input", (e) => {
  if (e.target !== $("taux-curseur")) majApercu();
});
formulaire.addEventListener("reset", () =>
  setTimeout(() => {
    appliquerReglages();
    majApercu();
    majFicheClient();
    afficherMessage($("message"), "");
  })
);

// Boutons d'échéance rapide : date de rendu = date du prêt + N jours.
document.querySelector(".presets").addEventListener("click", (e) => {
  const chip = e.target.closest("[data-jours]");
  if (!chip) return;
  formulaire.date_rendu.value = plusJours(formulaire.date_pret.value || jourISO(new Date()), Number(chip.dataset.jours));
  majApercu();
});

formulaire.addEventListener("submit", async (e) => {
  e.preventDefault();
  if (lire(formulaire.taux) === null) {
    $("conditions").open = true; // le taux est dans le bloc replié
    afficherMessage($("message"), "Taux d'intérêt : obligatoire.", "erreur");
    formulaire.taux.focus();
    return;
  }
  try {
    const pret = await api("POST", "/api/prets", Object.fromEntries(new FormData(formulaire)));
    formulaire.reset();
    setTimeout(() =>
      afficherMessage($("message"), `Prêt à ${pret.pseudo} enregistré : ${montant(pret.a_rembourser)} à rembourser. Il est dans l'Historique.`, "ok")
    );
    await chargerPrets();
  } catch (err) {
    afficherMessage($("message"), err.message, "erreur");
  }
});

// Réglages du compte : appliqués tout de suite au formulaire (pseudo, somme et note gardés).
$("form-reglages").addEventListener("submit", async (e) => {
  e.preventDefault();
  const bouton = e.target.querySelector("[type=submit]");
  bouton.disabled = true;
  try {
    reglages = await api("POST", "/api/reglages", Object.fromEntries(new FormData(e.target)));
    remplirFormReglages();
    appliquerReglages();
    majApercu();
    afficherMessage($("message-reglages"), "Réglages enregistrés : ils sont appliqués au formulaire.", "ok");
  } catch (err) {
    afficherMessage($("message-reglages"), err.message, "erreur");
  } finally {
    bouton.disabled = false;
  }
});

async function chargerReglages() {
  reglages = await api("GET", "/api/reglages");
  remplirFormReglages();
  remplirFormRappels();
  appliquerReglages();
  majApercu();
}

// ---------- Rappels Discord des échéances (réglés par chaque compte) ----------

const formRappels = $("form-rappels");
formRappels.rappel_heure.innerHTML = Array.from({ length: 24 }, (_, h) => `<option value="${h}">${h} h</option>`).join("");

function remplirFormRappels() {
  formRappels.rappels.checked = Boolean(reglages.rappels);
  formRappels.discord_id.value = reglages.discord_id || "";
  formRappels.rappel_heure.value = String(reglages.rappel_heure ?? 10);
  for (const cle of ["rappel_veille", "rappel_jour", "rappel_retard"]) formRappels[cle].checked = reglages[cle] !== false;
  $("rappels-indisponibles").hidden = reglages.discord_actif !== false;
  $("essai-rappel").hidden = reglages.discord_actif === false;
  majChoixRappels();
}

// Les choix ne servent que si les rappels sont activés.
function majChoixRappels() {
  formRappels.classList.toggle("coupe", !formRappels.rappels.checked);
}
formRappels.rappels.addEventListener("change", majChoixRappels);

const valeursRappels = () => {
  const d = Object.fromEntries(new FormData(formRappels));
  for (const cle of ["rappels", "rappel_veille", "rappel_jour", "rappel_retard"]) d[cle] = formRappels[cle].checked;
  return d;
};

formRappels.addEventListener("submit", async (e) => {
  e.preventDefault();
  const bouton = formRappels.querySelector("[type=submit]");
  bouton.disabled = true;
  try {
    reglages = await api("POST", "/api/reglages/rappels", valeursRappels());
    remplirFormRappels();
    afficherMessage($("message-rappels"), reglages.rappels
      ? `Rappels activés : chaque jour vers ${reglages.rappel_heure} h, s'il y a un prêt à rappeler${reglages.discord_id ? "" : " (sans mention : ajoute ton identifiant Discord pour être notifié)"}.`
      : "Rappels désactivés.", "ok");
  } catch (err) {
    afficherMessage($("message-rappels"), err.message, "erreur");
  } finally {
    bouton.disabled = false;
  }
});

$("essai-rappel").addEventListener("click", async () => {
  const bouton = $("essai-rappel");
  bouton.disabled = true;
  try {
    // Les réglages affichés sont enregistrés d'abord : l'essai utilise ce qui est à l'écran.
    reglages = await api("POST", "/api/reglages/rappels", valeursRappels());
    const r = await api("POST", "/api/rappels/essai", {});
    afficherMessage($("message-rappels"),
      `Essai envoyé dans le salon Discord${r.mention ? ", avec ta mention" : " (sans mention : pas d'identifiant Discord)"}${r.vide ? ". Aucun prêt à rappeler aujourd'hui." : "."}`, "ok");
  } catch (err) {
    afficherMessage($("message-rappels"), err.message, "erreur");
  } finally {
    bouton.disabled = false;
  }
});

// Alertes du Menu : prêts en retard, et à rendre aujourd'hui ou demain.
function afficherAlertes() {
  const noms = (liste) => liste.map((p) => echapper(p.pseudo)).join(", ");
  const enRetard = prets.filter((p) => p.statut === "en_retard");
  const bientot = prets.filter((p) => p.statut === "en_cours" && p.jours_restants <= 1);
  const alertes = [];
  if (enRetard.length) {
    alertes.push(`<div class="alerte retard"><span class="alerte-texte"><b>${pluriel(enRetard.length, "prêt")} en retard</b>
      <span class="alerte-noms">${noms(enRetard)}</span></span>
      <button type="button" class="ghost" data-aller="en_retard">Voir</button></div>`);
  }
  if (bientot.length) {
    alertes.push(`<div class="alerte bientot"><span class="alerte-texte"><b>${pluriel(bientot.length, "prêt")} à rendre aujourd'hui ou demain</b>
      <span class="alerte-noms">${noms(bientot)}</span></span>
      <button type="button" class="ghost" data-aller="en_cours">Voir</button></div>`);
  }
  // Admin : prêts supprimés dans Black-Pearl (partis à la corbeille) pas encore vus.
  const supprimesBp = moi.role === "admin" ? nouveauxSupprimesBp() : [];
  if (supprimesBp.length) {
    alertes.push(`<div class="alerte bp"><span class="alerte-texte"><b>${pluriel(supprimesBp.length, "prêt")} supprimé${supprimesBp.length > 1 ? "s" : ""} dans Black-Pearl</b>
      <span class="alerte-noms">${supprimesBp.map((p) => `${echapper(p.pseudo)} (${montant(p.capital)})`).join(", ")} : retiré${supprimesBp.length > 1 ? "s" : ""} d'ici, dans la corbeille.</span></span>
      <button type="button" class="ghost" data-corbeille>Voir</button>
      <button type="button" class="ghost" data-bp-vu>OK</button></div>`);
  }
  $("alertes").innerHTML = alertes.join("");
  $("alertes").hidden = !alertes.length;
  // App installée : le nombre de prêts en retard s'affiche en pastille sur l'icône (si le téléphone le permet).
  if ("setAppBadge" in navigator) {
    (enRetard.length ? navigator.setAppBadge(enRetard.length) : navigator.clearAppBadge()).catch(() => {});
  }
}

// Prêts supprimés dans Black-Pearl depuis le dernier « OK » (gardé sur cet appareil).
const CLE_BP_VUS = "lc_bp_supprimes_vus";
function nouveauxSupprimesBp() {
  const vus = localStorage.getItem(CLE_BP_VUS) || "";
  return corbeille.filter((p) => p.supprime_par_bp && p.supprime_le > vus);
}

$("alertes").addEventListener("click", (e) => {
  if (e.target.closest("[data-bp-vu]")) {
    const derniers = corbeille.filter((p) => p.supprime_par_bp).map((p) => p.supprime_le).sort();
    if (derniers.length) localStorage.setItem(CLE_BP_VUS, derniers[derniers.length - 1]);
    afficherAlertes();
    return;
  }
  if (e.target.closest("[data-corbeille]")) {
    location.hash = "historique";
    $("corbeille").open = true;
    setTimeout(() => $("corbeille").scrollIntoView({ behavior: "smooth", block: "start" }), 50);
    return;
  }
  const bouton = e.target.closest("[data-aller]");
  if (!bouton) return;
  filtreAuteur = "*"; // ouvre le détail de tous les prêts, filtré sur le statut
  document.querySelector(`#filtres-prets [data-filtre="${bouton.dataset.aller}"]`).click();
  location.hash = "historique";
});

// ---------- Badges des clients (Nouveau client, Fidèle, VIP, Signalé) ----------
// Fidèle et VIP sont donnés à la main par l'admin (le groupe décide). Dès qu'un client remplit les
// conditions, il a le badge « en validation » (vu par tous) jusqu'à la décision. Nouveau client et
// Signalé sont automatiques. Admin et banquiers voient en plus la progression. Tout est calculé par le serveur ; les seuils sont dans src/clients.rs.

let voitEligibilite = false;
let etatDiscord = null; // admin : sondages Discord actifs, et la dernière erreur
// Même règle que clients::cle (src/clients.rs) : émojis et symboles ne comptent pas, puis les
// pseudos fusionnés par l'admin mènent au pseudo principal (table envoyée par le serveur).
let aliasClients = {};
function cleClient(pseudo) {
  const cle = pseudo.replace(/[^\p{Alphabetic}\p{N}\-_.'\s]/gu, " ").split(/\s+/).filter(Boolean).join(" ").toLowerCase();
  const normale = cle || pseudo.trim().toLowerCase();
  return aliasClients[normale] || normale;
}
const clientDe = (pseudo) => clients[cleClient(pseudo)];
// 45 000 -> « 45k » (arrondi vers le bas : on n'annonce pas un seuil pas encore atteint).
const enK = (v) => `${String(Math.floor(v / 100) / 10).replace(".", ",")}k`;
const jours1 = (v) => `${String(Math.round(Math.abs(v) * 10) / 10).replace(".", ",")} j`;
const tag = (classe, texte, titre) => `<span class="tag tag-${classe}" title="${titre}">${texte}</span>`;
const NOMS_BADGES = { fidele: "Fidèle", vip: "VIP" };

function progressionFidele(d) {
  const C = conditions;
  return tag("progres",
    `Fidèle ${Math.min(d.prets, C.fidele_prets)}/${C.fidele_prets} prêts · ${enK(Math.min(d.emprunte, C.fidele_montant))}/${enK(C.fidele_montant)}`,
    `Conditions pour Fidèle : ${C.fidele_prets} prêts et ${montant(C.fidele_montant)} empruntées au total`);
}

function progressionVip(d) {
  const C = conditions;
  const avance = d.avance_moyenne === null ? "" : ` · ${d.avance_moyenne < 0 ? "-" : ""}${jours1(d.avance_moyenne)}/${C.vip_avance_jours} j`;
  return tag("progres",
    `VIP ${Math.min(d.prets, C.vip_prets)}/${C.vip_prets} prêts · ${enK(Math.min(d.emprunte, C.vip_montant))}/${enK(C.vip_montant)}${avance}`,
    `Conditions pour VIP : ${C.vip_prets} prêts, ${montant(C.vip_montant)} empruntées et remboursé en moyenne ${C.vip_avance_jours} jours avant l'échéance`);
}

// complet = fiche du client (Menu, Admin) ; sinon les cartes de l'Historique (sans « Nouveau client »
// ni la progression vers VIP).
function badgesClient(c, complet = true) {
  if (!c || !conditions) return "";
  const C = conditions;
  const d = c.detail;
  const badges = [];
  if (c.signale) badges.push(tag("signale", "Signalé", `Un prêt impayé plus de ${C.signalement_jours} jours après l'échéance`));
  if (c.badge === "vip") badges.push(tag("vip", "VIP", "Client VIP"));
  else if (c.badge === "fidele") badges.push(tag("fidele", "Fidèle", "Client fidèle"));
  if (c.en_validation) {
    badges.push(tag("validation", `${NOMS_BADGES[c.en_validation]} · en validation`,
      "Conditions remplies : en attente de la décision des banquiers"));
  } else if (voitEligibilite && d && !c.signale) {
    if (!c.badge) badges.push(progressionFidele(d));
    else if (c.badge === "fidele" && complet) badges.push(progressionVip(d));
  }
  if (complet && c.nouveau && !c.signale) badges.push(tag("nouveau", "Nouveau client", "Aucun prêt encore remboursé"));
  return badges.join("");
}

// Fiche du client sous le pseudo, pendant la saisie d'un prêt.
function majFicheClient() {
  const fiche = $("fiche-client");
  const pseudo = formulaire.pseudo.value.trim();
  fiche.hidden = !pseudo || !conditions;
  if (fiche.hidden) return;
  const c = clientDe(pseudo);
  if (!c) {
    fiche.innerHTML = `${tag("nouveau", "Nouveau client", "Aucun prêt encore remboursé")}<span class="fiche-stat">Aucun prêt enregistré pour ce pseudo.</span>`;
    return;
  }
  const d = c.detail;
  const stat = (valeur, texte) => `<span class="fiche-stat"><b>${valeur}</b> ${texte}</span>`;
  const stats = !d ? [] : [
    stat(d.prets, d.prets > 1 ? "prêts" : "prêt"),
    stat(montant(d.emprunte), "empruntées au total"),
    d.avance_moyenne === null ? "" :
      stat(jours1(d.avance_moyenne), d.avance_moyenne >= 0 ? "d'avance en moyenne" : "de retard en moyenne"),
    d.en_retard ? stat(d.en_retard, d.en_retard > 1 ? "prêts en retard" : "prêt en retard") : "",
  ];
  fiche.innerHTML = badgesClient(c) + stats.join("");
}

formulaire.pseudo.addEventListener("input", majFicheClient);

// ---------- Historique : cartes des prêts ----------

function sousTitre(p) {
  if (p.statut === "rembourse") return `Remboursé le ${dateCourte(p.rembourse_le)}`;
  const j = p.jours_restants;
  if (j < 0) return `En retard de ${pluriel(-j, "jour")}`;
  if (j === 0) return "Échéance aujourd'hui";
  return `Échéance dans ${pluriel(j, "jour")}`;
}

let enEdition = null; // id du prêt dont la carte montre le formulaire de modification

function cartePret(p, voitTout) {
  if (p.id === enEdition) return carteEdition(p);
  const auteur = voitTout && p.auteur_nom ? `<div><dt>Par</dt><dd>${echapper(p.auteur_nom)}</dd></div>` : "";
  return `
    <article class="card loan ${p.statut === "en_retard" ? "is-late" : ""}">
      <div class="loan-head">
        <span class="avatar">${echapper(p.pseudo.charAt(0))}</span>
        <div class="loan-who">
          <strong>${echapper(p.pseudo)}</strong>
          <span class="tags">${badgesClient(clientDe(p.pseudo), false)}</span>
          <span>${sousTitre(p)}${moi.role === "admin" && p.bp_id ? ' · <span class="source">Black-Pearl</span>' : ""}</span>
        </div>
        <span class="badge ${p.statut}">${STATUTS[p.statut]}</span>
      </div>
      <div class="loan-amount">
        <span>À rembourser</span>
        <b>${chiffre(p.deja_verse > 0 && p.statut !== "rembourse" ? p.reste : p.a_rembourser)} <small>${UNITE}${
          p.deja_verse > 0 && p.statut !== "rembourse" ? ` restants sur ${chiffre(p.a_rembourser)}` : ""
        }</small></b>
        <p>${chiffre(p.capital)} prêtées + <em>${chiffre(p.interets)} d'intérêts à ${pourcent(p.taux_applique)}</em>${
          p.taux_applique > p.taux ? ` <span class="retard">(${pourcent(p.taux)} + retard de ${pluriel(p.jours_retard, "jour")})</span>` : ""
        }</p>
      </div>
      <dl class="infos">
        <div><dt>Prêté le</dt><dd>${dateCourte(p.date_pret)}</dd></div>
        <div><dt>Échéance</dt><dd>${dateCourte(p.date_rendu)}</dd></div>
        <div><dt>Malus</dt><dd>${p.malus > 0 ? `+${pourcent(p.malus)}/jour<small>jusqu'à ${pourcent(p.plafond)}</small>` : "aucun"}</dd></div>
        ${auteur}
      </dl>
      ${p.note ? `<p class="loan-note">${echapper(p.note)}</p>` : ""}
      ${listeVersements(p)}
      ${blocDiscordClient(p.pseudo, p.statut !== "rembourse")}
      ${p.modifie_le ? `<p class="modifie">Modifié le ${dateCourte(p.modifie_le)}${p.modifie_par ? ` par ${echapper(p.modifie_par)}` : ""}</p>` : ""}
      <div class="loan-actions">${actionsPret(p)}</div>
    </article>`;
}

// ---------- Identifiant Discord des clients (admin et banquiers) ----------
// Sert aux rappels envoyés aux clients dans leur salon Discord, et au bouton « Relancer sur Discord ».

let saisieDiscord = false; // un formulaire est ouvert : pas de rafraîchissement automatique

function blocDiscordClient(pseudo, enCours = true) {
  if (!moi || moi.role === "preteur") return "";
  const id = clientDe(pseudo)?.discord_id || "";
  const relance = id && enCours && etatDiscord?.rappels_clients
    ? `<button type="button" class="ghost petit" data-relance="${echapper(pseudo)}" title="Envoie tout de suite au client la liste de ses prêts en cours, dans le salon des clients">Relancer sur Discord</button>` : "";
  return `
    <div class="discord-client" data-pseudo="${echapper(pseudo)}">
      <span class="discord-etat ${id ? "lie" : ""}">${id ? `Discord du client : <code>${echapper(id)}</code>` : "Discord du client : non renseigné"}</span>
      <button type="button" class="lien" data-discord-modifier>${id ? "Modifier" : "Ajouter"}</button>
      ${relance}
      <form class="ligne-saisie form-discord-client" novalidate hidden>
        <span class="input-wrap"><input name="discord_id" value="${echapper(id)}" inputmode="numeric" autocomplete="off" placeholder="Identifiant Discord (vide = retirer)" aria-label="Identifiant Discord du client"></span>
        <button type="submit" class="btn primary">OK</button>
      </form>
    </div>`;
}

// Message de résultat : dans l'Admin ou dans l'Historique, selon où se trouve le bloc.
const zoneMessageDiscord = (el) => (el.closest("#vue-admin") ? $("message-clients") : $("message-historique"));

document.addEventListener("click", async (e) => {
  const modifier = e.target.closest("[data-discord-modifier]");
  if (modifier) {
    const form = modifier.closest(".discord-client").querySelector(".form-discord-client");
    form.hidden = !form.hidden;
    saisieDiscord = !form.hidden;
    if (!form.hidden) form.discord_id.focus();
    return;
  }
  const relance = e.target.closest("[data-relance]");
  if (!relance) return;
  const zone = zoneMessageDiscord(relance);
  relance.disabled = true;
  try {
    const r = await api("POST", "/api/clients/relance", { pseudo: relance.dataset.relance });
    afficherMessage(zone, `Rappel envoyé à ${r.pseudo} sur Discord (${pluriel(r.lignes, "prêt")} en cours).`, "ok");
  } catch (err) {
    afficherMessage(zone, err.message, "erreur");
  }
  relance.disabled = false;
});

document.addEventListener("submit", async (e) => {
  const form = e.target.closest(".form-discord-client");
  if (!form) return;
  e.preventDefault();
  const pseudo = form.closest(".discord-client").dataset.pseudo;
  const zone = zoneMessageDiscord(form);
  try {
    const r = await api("POST", "/api/clients/discord", { pseudo, discord_id: form.discord_id.value });
    saisieDiscord = false;
    afficherMessage(zone, r.discord_id
      ? `Discord de ${pseudo} enregistré${etatDiscord?.rappels_clients ? " : il recevra ses rappels dans le salon des clients." : "."}`
      : `Discord de ${pseudo} retiré : plus de rappels pour lui.`, "ok");
    await chargerPrets();
  } catch (err) {
    afficherMessage(zone, err.message, "erreur");
  }
});

// Formulaire de modification, à la place de la carte.
function carteEdition(p) {
  const champ = (nom, label, valeur, attributs = "") =>
    `<label class="field"><span class="label">${label}</span><span class="input-wrap leger"><input name="${nom}" value="${echapper(valeur)}" ${attributs}></span></label>`;
  return `
    <article class="card loan edition">
      <form class="form-edition" data-id="${p.id}" novalidate>
        <div class="loan-head">
          <span class="avatar">${echapper(p.pseudo.charAt(0))}</span>
          <div class="loan-who"><strong>Modifier le prêt</strong><span>Le remboursement et le taux maximum en retard sont gardés.</span></div>
        </div>
        ${champ("pseudo", "Pseudo", p.pseudo, 'maxlength="40" autocomplete="off"')}
        <div class="fields">
          ${champ("capital", `Somme prêtée (${UNITE})`, p.capital, 'inputmode="numeric"')}
          ${champ("taux", "Taux (%)", enTexte(p.taux), 'inputmode="decimal"')}
          ${champ("malus", "Malus par jour (%)", enTexte(p.malus), 'inputmode="decimal"')}
          ${champ("date_pret", "Prêté le", p.date_pret, 'type="date"')}
          ${champ("date_rendu", "Échéance", p.date_rendu, 'type="date"')}
        </div>
        ${champ("note", "Note", p.note || "", 'maxlength="200" autocomplete="off"')}
        <p class="message erreur" role="status"></p>
        <div class="loan-actions">
          <button type="submit" class="btn primary">Enregistrer</button>
          <button type="button" class="ghost" data-action="annuler" data-id="${p.id}">Annuler</button>
        </div>
      </form>
    </article>`;
}

// Versements partiels notés sur le site (le × retire une erreur de saisie).
function listeVersements(p) {
  const liste = p.versements || [];
  if (!liste.length) return "";
  const gerable = !p.lecture_seule && !(moi.role === "admin" && p.bp_id);
  return `<ul class="versements">${liste.map((v, i) => `
    <li><span><b>${montant(v.montant)}</b> versées le ${dateCourte(v.le)}${v.par ? ` · ${echapper(v.par)}` : ""}</span>${
      gerable ? `<button type="button" class="lien danger" data-action="versement-retirer" data-id="${p.id}" data-numero="${i}" title="Retirer ce versement (erreur de saisie)">Retirer</button>` : ""}</li>`).join("")}
  </ul>`;
}

function actionsPret(p) {
  // Prêt repris de Black-Pearl (vu par l'admin) : il se gère là-bas, la synchro remplacerait la modification.
  if (moi.role === "admin" && p.bp_id) return '<p class="verrou">Se gère dans Black-Pearl (mis à jour automatiquement).</p>';
  if (p.lecture_seule) return '<p class="verrou">Seul son auteur peut modifier ce prêt.</p>';
  return `${
    p.statut === "rembourse"
      ? `<button type="button" class="ghost" data-action="rembourse" data-id="${p.id}">Annuler le remboursement</button>`
      : `<button type="button" class="btn primary" data-action="rembourse" data-id="${p.id}">Marquer remboursé</button>`
  }
        ${p.statut !== "rembourse" ? `<button type="button" class="ghost" data-action="versement" data-id="${p.id}">Versement</button>` : ""}
        <button type="button" class="ghost" data-action="modifier" data-id="${p.id}">Modifier</button>
        <form class="ligne-saisie form-versement" data-id="${p.id}" novalidate hidden>
          <span class="input-wrap"><input name="montant" inputmode="numeric" autocomplete="off" placeholder="Montant rendu" aria-label="Montant rendu"></span>
          <span class="input-wrap"><input name="le" type="date" value="${jourISO(new Date())}" max="${jourISO(new Date())}" aria-label="Date du versement"></span>
          <button type="submit" class="btn primary">OK</button>
        </form>
        <button type="button" class="ghost danger" data-action="supprimer" data-id="${p.id}">Supprimer</button>`;
}

// ---------- Résumé par banquier / prêteur ----------

let filtreAuteur = null; // détail affiché : null = aucun, "*" = tous les prêts, sinon le nom du banquier / prêteur
const nomAuteur = (p) => p.auteur_nom || "—";

function resumer(liste) {
  const r = { prets: 0, prete: 0, gains: 0, aVenir: 0, enCours: 0, enRetard: 0, rembourses: 0 };
  for (const p of liste) {
    r.prets += 1;
    r.prete += p.capital;
    if (p.statut === "rembourse") {
      r.rembourses += 1;
      r.gains += p.interets;
    } else {
      r.enCours += 1;
      r.aVenir += p.interets;
      if (p.statut === "en_retard") r.enRetard += 1;
    }
  }
  return r;
}

function boutonVoir(cle, texte) {
  const ouvert = filtreAuteur === cle;
  return `<td class="voir-cellule"><button type="button" class="ghost voir ${ouvert ? "on" : ""}" data-auteur="${echapper(cle)}" aria-expanded="${ouvert}">${
    ouvert ? "Masquer" : texte
  }</button></td>`;
}

function celluleResume(nom, r) {
  // data-titre : sur téléphone, le tableau devient une carte par ligne et chaque valeur garde son titre.
  return `<td class="nom-cellule">${nom}</td>
    <td data-titre="Prêts">${r.prets}</td>
    <td data-titre="Perles prêtées">${montant(r.prete)}</td>
    <td data-titre="Gains"><span class="gain">${montant(r.gains)}</span>${r.aVenir ? `<small>+ ${chiffre(r.aVenir)} à venir</small>` : ""}</td>
    <td data-titre="En cours">${r.enCours}${r.enRetard ? `<small class="warn">dont ${r.enRetard} en retard</small>` : ""}</td>
    <td data-titre="Remboursés">${r.rembourses}</td>`;
}

function afficherResume() {
  const groupes = new Map();
  for (const p of prets) {
    if (!groupes.has(nomAuteur(p))) groupes.set(nomAuteur(p), []);
    groupes.get(nomAuteur(p)).push(p);
  }
  const lignes = [...groupes.entries()]
    .map(([nom, liste]) => [nom, resumer(liste)])
    .sort((a, b) => b[1].prete - a[1].prete);
  if (filtreAuteur && filtreAuteur !== "*" && !groupes.has(filtreAuteur)) filtreAuteur = null;

  $("titre-resume").textContent = moi.role === "preteur" ? "Ton résumé" : "Résumé par banquier / prêteur";
  $("resume-lignes").innerHTML = lignes.length
    ? lignes.map(([nom, r]) =>
        `<tr class="${nom === filtreAuteur ? "choisi" : ""}">${celluleResume(echapper(nom), r)}${boutonVoir(nom, "Voir tous ses prêts")}</tr>`
      ).join("")
    : '<tr><td colspan="7" class="small">Aucun prêt pour l\'instant.</td></tr>';
  $("resume-total").innerHTML = lignes.length > 1
    ? `<tr>${celluleResume("Total", resumer(prets))}${boutonVoir("*", "Voir tous les prêts")}</tr>`
    : "";
  $("tableau-resume").classList.toggle("une-ligne", lignes.length <= 1);

  // Le détail n'apparaît qu'après « Voir tous ses prêts ».
  $("detail-prets").hidden = !filtreAuteur;
  $("titre-detail").textContent =
    filtreAuteur === "*" ? "Tous les prêts"
      : filtreAuteur === moi.identifiant ? "Tes prêts"
      : `Prêts de ${filtreAuteur}`;
}

function choisirAuteur(cle) {
  filtreAuteur = filtreAuteur === cle ? null : cle;
  afficherPrets();
  if (filtreAuteur) $("detail-prets").scrollIntoView({ behavior: "smooth", block: "start" });
}

$("tableau-resume").addEventListener("click", (e) => {
  const bouton = e.target.closest("button.voir");
  if (bouton) choisirAuteur(bouton.dataset.auteur);
});
$("fermer-detail").addEventListener("click", () => {
  filtreAuteur = null;
  afficherPrets();
  $("tableau-resume").scrollIntoView({ behavior: "smooth", block: "center" });
});

function afficherPrets() {
  afficherResume();
  const recherche = $("recherche").value.trim().toLowerCase();
  const visibles = prets.filter(
    (p) => p.pseudo.toLowerCase().includes(recherche) && (!filtrePrets || p.statut === filtrePrets) &&
      (!filtreAuteur || filtreAuteur === "*" || nomAuteur(p) === filtreAuteur)
  );
  $("compteur").textContent = prets.length;
  // Les chiffres du haut sont ceux du compte connecté (ses propres prêts).
  const miens = prets.filter((p) => p.auteur === moi.id);
  $("kpi-nombre").textContent = miens.length;
  $("kpi-prete").textContent = montant(miens.reduce((s, p) => s + p.capital, 0));
  $("kpi-reste").textContent = montant(miens.filter((p) => p.statut !== "rembourse").reduce((s, p) => s + p.reste, 0));
  $("kpi-retard").textContent = miens.filter((p) => p.statut === "en_retard").length;
  afficherAlertes();

  const voitTout = moi.role !== "preteur";
  $("liste").innerHTML = visibles.map((p) => cartePret(p, voitTout)).join("");
  $("vide-historique").hidden = visibles.length > 0;
  $("vide-historique").innerHTML = prets.length
    ? "Aucun prêt pour cette recherche."
    : "Aucun prêt pour l'instant. Enregistre-en un depuis l'onglet <b>Menu</b>.";
}

$("liste").addEventListener("click", async (e) => {
  const bouton = e.target.closest("button[data-action]");
  if (!bouton) return;
  const pret = prets.find((p) => p.id === bouton.dataset.id);
  if (!pret) return;
  if (bouton.dataset.action === "versement") {
    const form = bouton.closest(".loan").querySelector(".form-versement");
    form.hidden = !form.hidden;
    saisieDiscord = !form.hidden; // pas de rafraîchissement pendant la saisie
    if (!form.hidden) form.montant.focus();
    return;
  }
  if (bouton.dataset.action === "versement-retirer") {
    if (!confirme(bouton, afficherPrets)) return;
    try {
      const v = pret.versements[Number(bouton.dataset.numero)];
      await api("POST", `/api/prets/${pret.id}/versement-retirer`, { numero: Number(bouton.dataset.numero) });
      afficherMessage($("message-historique"), `Versement de ${montant(v.montant)} retiré du prêt à ${pret.pseudo}.`, "ok");
      await chargerPrets();
    } catch (err) {
      afficherMessage($("message-historique"), err.message, "erreur");
    }
    return;
  }
  if (bouton.dataset.action === "modifier" || bouton.dataset.action === "annuler") {
    enEdition = bouton.dataset.action === "modifier" ? pret.id : null;
    afficherPrets();
    if (enEdition) document.querySelector(`.form-edition[data-id="${pret.id}"]`)?.pseudo.focus();
    return;
  }
  try {
    if (bouton.dataset.action === "rembourse") {
      await api("POST", `/api/prets/${pret.id}/rembourse`, { rembourse: pret.statut !== "rembourse" });
      afficherMessage($("message-historique"), "");
    } else {
      if (!confirme(bouton, afficherPrets)) return;
      await api("DELETE", `/api/prets/${pret.id}`);
      afficherMessage($("message-historique"), `Prêt à ${pret.pseudo} mis à la corbeille (restaurable pendant 30 jours, en bas de la page).`, "ok");
    }
    await chargerPrets();
  } catch (err) {
    afficherMessage($("message-historique"), err.message, "erreur");
  }
});

$("liste").addEventListener("submit", async (e) => {
  e.preventDefault();
  const versement = e.target.closest(".form-versement");
  if (versement) {
    const pret = prets.find((p) => p.id === versement.dataset.id);
    try {
      const p = await api("POST", `/api/prets/${versement.dataset.id}/versement`, Object.fromEntries(new FormData(versement)));
      saisieDiscord = false;
      afficherMessage($("message-historique"), p.statut === "rembourse"
        ? `${pret.pseudo} a tout rendu : prêt remboursé.`
        : `Versement noté pour ${pret.pseudo} : reste ${montant(p.reste)}.`, "ok");
      await chargerPrets();
    } catch (err) {
      afficherMessage($("message-historique"), err.message, "erreur");
    }
    return;
  }
  const form = e.target.closest(".form-edition");
  if (!form) return;
  const bouton = form.querySelector("[type=submit]");
  bouton.disabled = true;
  try {
    const p = await api("POST", `/api/prets/${form.dataset.id}`, Object.fromEntries(new FormData(form)));
    enEdition = null;
    afficherMessage($("message-historique"), `Prêt à ${p.pseudo} modifié : ${montant(p.a_rembourser)} à rembourser.`, "ok");
    await chargerPrets();
  } catch (err) {
    afficherMessage(form.querySelector(".message"), err.message, "erreur");
    bouton.disabled = false;
  }
});

$("recherche").addEventListener("input", afficherPrets);

// Import d'un export JSON de Black-Pearl : les prêts sont rangés sous ce compte ;
// réimporter un export plus récent met à jour ceux déjà importés (pas de doublon).
// Le bouton n'existe que pour l'admin (créé au démarrage) : les autres ne connaissent pas Black-Pearl.
function installerImport() {
  $("zone-import").innerHTML =
    `<button type="button" class="ghost" id="bouton-import" title="Fichier obtenu avec « Exporter JSON » dans l'Historique de Black-Pearl">Importer de Black-Pearl</button>
     <input type="file" id="fichier-import" accept=".json,application/json" hidden>`;
  $("bouton-import").addEventListener("click", () => $("fichier-import").click());
  $("fichier-import").addEventListener("change", importerFichier);
}

async function importerFichier(e) {
  const fichier = e.target.files[0];
  e.target.value = ""; // pour pouvoir réimporter le même fichier
  if (!fichier) return;
  const message = $("message-historique");
  let liste;
  try {
    liste = JSON.parse(await fichier.text());
  } catch {
    return afficherMessage(message, "Ce fichier n'est pas un JSON lisible. Utilise « Exporter JSON » dans Black-Pearl.", "erreur");
  }
  if (liste && !Array.isArray(liste) && Array.isArray(liste.prets)) liste = liste.prets;
  afficherMessage(message, "Import en cours…");
  try {
    const r = await api("POST", "/api/import/black-pearl", { prets: liste });
    afficherMessage(
      message,
      `Import de Black-Pearl : ${r.ajoutes} ajouté(s), ${r.mis_a_jour} mis à jour, ${r.inchanges} déjà à jour.`,
      "ok"
    );
    await chargerPrets();
  } catch (err) {
    afficherMessage(message, err.message, "erreur");
  }
}
brancherFiltres($("filtres-prets"), (f) => {
  filtrePrets = f;
  afficherPrets();
});

async function chargerPrets() {
  const [liste, badges, supprimes] = await Promise.all([api("GET", "/api/prets"), api("GET", "/api/clients"), api("GET", "/api/corbeille")]);
  prets = liste;
  corbeille = supprimes;
  if (enEdition && !prets.some((p) => p.id === enEdition)) enEdition = null;
  afficherCorbeille();
  afficherGraphique();
  ({ clients, conditions, voit_progression: voitEligibilite, discord: etatDiscord = null, alias: aliasClients = {} } = badges);
  afficherPrets();
  majFicheClient();
  if (moi.role === "admin") afficherClientsAdmin();
}

// ---------- Graphique : encours et gains cumulés sur 90 jours ----------
// Encours : perles prêtées pas encore rendues ce jour-là (somme prêtée des prêts en cours).
// Gains cumulés : intérêts des prêts remboursés depuis 90 jours. Même unité, un seul axe.
// Filtre (admin et banquiers) : tout le monde, une personne, ou l'encours de chacun comparé.

const JOURS_GRAPHIQUE = 90;
const G = { l: 52, r: 92, t: 12, b: 28, w: 640, h: 220 }; // marges : à droite, la place des valeurs de fin
// Couleurs par classes CSS (s1 à s6, autres) : la CSP du serveur interdit les attributs style.
const COULEURS_PERSONNES = ["s1", "s2", "s3", "s4", "s5", "s6"];
const COULEUR_AUTRES = "autres";
// Comparaison : une courbe par personne, pour l'encours ou pour le total des perles données.
const COMPARAISONS = {
  par: { cle: "encours", option: "Comparer : en cours", titre: "en cours", aide: "En cours de chaque personne" },
  "par-donne": { cle: "donne", option: "Comparer : perles données", titre: "données", aide: "Perles données par chaque personne (depuis le début)" },
};
let filtreGraphique = "*"; // "*" = tout le monde, une clé de COMPARAISONS, sinon le nom du banquier / prêteur
let joursGraphique = []; // dates de l'axe
let courbesGraphique = []; // [{ nom, couleur, valeurs, total? }]
let hautGraphique = 1; // valeur du haut de l'axe, gardée pour le survol

function calculerSerie(liste) {
  const auj = jourISO(new Date());
  const debut = plusJours(auj, -JOURS_GRAPHIQUE);
  const serie = [];
  for (let i = 0; i <= JOURS_GRAPHIQUE; i++) {
    const jour = plusJours(debut, i);
    let encours = 0, gains = 0, donne = 0;
    for (const p of liste) {
      const rendu = p.rembourse_le ? p.rembourse_le.slice(0, 10) : null;
      if (p.date_pret <= jour) donne += p.capital; // total prêté jusqu'à ce jour, prêts rendus compris
      if (p.date_pret <= jour && (!rendu || rendu > jour)) encours += p.capital;
      if (rendu && rendu > debut && rendu <= jour) gains += p.interets;
    }
    serie.push({ jour, encours, gains, donne });
  }
  return serie;
}

// Graduation lisible : 0, 25k, 50k…
function pasRond(max) {
  const brut = max / 4;
  const puissance = 10 ** Math.floor(Math.log10(brut || 1));
  return [1, 2, 2.5, 5, 10].map((m) => m * puissance).find((m) => m >= brut) || puissance;
}
const enCourt = (v) => (v >= 1000 ? `${enK(v)}` : String(Math.round(v)));
const nomCourt = (nom) => (nom.length > 11 ? `${nom.slice(0, 10)}…` : nom);

// Le sélecteur : seulement pour qui voit les prêts des autres.
function remplirFiltreGraphique(noms) {
  const zone = $("zone-filtre-graphique");
  zone.hidden = moi.role === "preteur" || noms.length < 2;
  if (zone.hidden) {
    filtreGraphique = "*";
    return;
  }
  if (filtreGraphique !== "*" && !COMPARAISONS[filtreGraphique] && !noms.includes(filtreGraphique)) filtreGraphique = "*";
  const option = (v, texte) => `<option value="${echapper(v)}" ${v === filtreGraphique ? "selected" : ""}>${echapper(texte)}</option>`;
  $("filtre-graphique").innerHTML = option("*", "Tout le monde") +
    Object.entries(COMPARAISONS).map(([v, c]) => option(v, c.option)).join("") +
    `<optgroup label="Une personne">${noms.map((n) => option(n, n === moi.identifiant ? `${n} (moi)` : n)).join("")}</optgroup>`;
}
$("filtre-graphique").addEventListener("change", (e) => {
  filtreGraphique = e.target.value;
  afficherGraphique();
});

// Une courbe par personne (cle : "encours" ou "donne") : les 5 plus grosses valeurs d'aujourd'hui, le reste dans « Autres ».
function courbesParPersonne(groupes, cle) {
  const series = [...groupes.entries()]
    .map(([nom, liste]) => ({ nom, serie: calculerSerie(liste) }))
    .sort((a, b) => b.serie[JOURS_GRAPHIQUE][cle] - a.serie[JOURS_GRAPHIQUE][cle] ||
      Math.max(...b.serie.map((d) => d[cle])) - Math.max(...a.serie.map((d) => d[cle])));
  const gardees = series.length > COULEURS_PERSONNES.length ? series.slice(0, COULEURS_PERSONNES.length - 1) : series;
  const courbes = gardees.map((s, i) => ({ nom: s.nom, couleur: COULEURS_PERSONNES[i], valeurs: s.serie.map((d) => d[cle]) }));
  const reste = series.slice(gardees.length);
  if (reste.length) {
    courbes.push({
      nom: `Autres (${reste.length})`, couleur: COULEUR_AUTRES,
      valeurs: joursGraphique.map((_, i) => reste.reduce((s, r) => s + r.serie[i][cle], 0)),
    });
  }
  return courbes;
}

function afficherGraphique() {
  const carte = $("carte-graphique");
  carte.hidden = !prets.length;
  if (!prets.length) return;
  finSurvol();
  const groupes = new Map();
  for (const p of prets) {
    if (!groupes.has(nomAuteur(p))) groupes.set(nomAuteur(p), []);
    groupes.get(nomAuteur(p)).push(p);
  }
  remplirFiltreGraphique([...groupes.keys()].sort((a, b) => a.localeCompare(b, "fr")));

  const comparaison = COMPARAISONS[filtreGraphique];
  const comparer = Boolean(comparaison);
  const liste = filtreGraphique === "*" || comparer ? prets : groupes.get(filtreGraphique);
  const serie = calculerSerie(liste);
  joursGraphique = serie.map((d) => d.jour);
  courbesGraphique = comparer
    ? courbesParPersonne(groupes, comparaison.cle)
    : [
        { nom: "Encours", couleur: "s1", valeurs: serie.map((d) => d.encours), aire: true, etiquette: "encours" },
        { nom: "Gains cumulés", couleur: "s2", valeurs: serie.map((d) => d.gains), etiquette: "gains" },
      ];
  const courbes = courbesGraphique;

  const max = Math.max(1, ...courbes.flatMap((c) => c.valeurs));
  const pas = pasRond(max);
  const haut = Math.ceil(max / pas) * pas;
  hautGraphique = haut;
  const lp = G.w - G.l - G.r;
  const x = (i) => G.l + (i / JOURS_GRAPHIQUE) * lp;
  const y = yGraphique;
  const hp = G.h - G.t - G.b;
  const chemin = (valeurs) => valeurs.map((v, i) => `${i ? "L" : "M"}${x(i).toFixed(1)},${y(v).toFixed(1)}`).join("");

  const grille = [];
  for (let v = 0; v <= haut + 1e-9; v += pas) {
    grille.push(`<line class="g-grille" x1="${G.l}" x2="${G.w - G.r}" y1="${y(v)}" y2="${y(v)}"/>
      <text class="g-axe" x="${G.l - 8}" y="${y(v) + 4}" text-anchor="end">${enCourt(v)}</text>`);
  }
  const reperes = [0, 45, 90].map((i) =>
    `<text class="g-axe" x="${x(i)}" y="${G.h - 8}" text-anchor="${i === 0 ? "start" : i === 90 ? "end" : "middle"}">${i === 90 ? "aujourd'hui" : dateCourte(joursGraphique[i])}</text>`);

  // Valeurs en bout de ligne, écartées de 14 px si elles se chevauchent.
  const etiquettes = courbes
    .map((c) => ({ c, y: y(c.valeurs[JOURS_GRAPHIQUE]) + 4 }))
    .sort((a, b) => b.y - a.y);
  for (let k = 1; k < etiquettes.length; k++) etiquettes[k].y = Math.min(etiquettes[k].y, etiquettes[k - 1].y - 14);
  // En comparaison, un titre (« en cours », « données ») au-dessus des valeurs : elles restent en dessous.
  const plusHaut = comparer ? G.t + 18 : -Infinity;
  for (let k = etiquettes.length - 1; k >= 0; k--) {
    etiquettes[k].y = Math.max(etiquettes[k].y, k === etiquettes.length - 1 ? plusHaut : etiquettes[k + 1].y + 14);
  }
  const titreValeurs = comparer ? `<text class="g-titre-valeurs" x="${x(JOURS_GRAPHIQUE) + 8}" y="${G.t + 2}">${comparaison.titre}</text>` : "";
  const texteFin = (c) => `${enCourt(c.valeurs[JOURS_GRAPHIQUE])} ${c.etiquette || nomCourt(c.nom)}`;

  $("graphique").innerHTML = `
    ${grille.join("")}
    ${courbes.filter((c) => c.aire).map((c) => `<path class="g-aire" d="${chemin(c.valeurs)}L${x(JOURS_GRAPHIQUE)},${y(0)}L${x(0)},${y(0)}Z"/>`).join("")}
    ${courbes.map((c) => `<path class="g-ligne ${c.couleur}" d="${chemin(c.valeurs)}"/>`).join("")}
    ${reperes.join("")}
    ${titreValeurs}
    ${etiquettes.map((e) => `<text class="g-valeur" x="${x(JOURS_GRAPHIQUE) + 8}" y="${e.y}">${echapper(texteFin(e.c))}</text>`).join("")}
    <line class="g-reticule" id="g-reticule" y1="${G.t}" y2="${G.t + hp}" x1="0" x2="0" visibility="hidden"/>
    ${courbes.map((c, k) => `<circle class="g-point ${c.couleur}" id="g-point-${k}" r="4.5" cx="0" cy="0" visibility="hidden"/>`).join("")}
    <rect class="g-capture" x="${G.l}" y="${G.t}" width="${lp}" height="${hp}"/>`;

  $("legende-graphique").innerHTML = courbes
    .map((c) => `<li><i class="cle ${c.couleur}"></i>${echapper(c.nom)}</li>`).join("");

  const fin = serie[JOURS_GRAPHIQUE];
  const qui = moi.role === "preteur" ? "Tes prêts"
    : filtreGraphique === "*" ? "Tous les prêts, tout le monde"
    : comparer ? comparaison.aide
    : filtreGraphique === moi.identifiant ? "Tes prêts"
    : `Prêts de ${filtreGraphique}`;
  $("aide-graphique").textContent = comparaison?.cle === "donne"
    ? `${qui} : ${montant(fin.donne)} données au total, dont ${montant(fin.encours)} en cours.`
    : `${qui} : ${comparer ? "" : "encours "}${montant(fin.encours)}${comparer ? " en cours au total" : ""}, ${montant(fin.gains)} de gains en 90 jours.`;

  // Vue en tableau : un point par semaine.
  const semaines = joursGraphique.map((_, i) => i).filter((i) => (JOURS_GRAPHIQUE - i) % 7 === 0);
  const colonnes = comparer ? courbes.map((c) => `${c.nom} (${comparaison.titre})`) : courbes.map((c) => c.nom);
  $("table-graphique").innerHTML = `<thead><tr><th>Jour</th>${colonnes.map((t) => `<th>${echapper(t)}</th>`).join("")}</tr></thead><tbody>${
    semaines.map((i) => `<tr><td>${dateCourte(joursGraphique[i])}</td>${courbes.map((c) => `<td>${montant(c.valeurs[i])}</td>`).join("")}</tr>`).join("")}</tbody>`;
}

function yGraphique(v) {
  const hp = G.h - G.t - G.b;
  return G.t + hp - (v / hautGraphique) * hp;
}

// Survol : réticule, points et bulle sur le jour le plus proche.
function survolGraphique(e) {
  const svg = $("graphique");
  const r = svg.getBoundingClientRect();
  const echelle = G.w / r.width;
  const lp = G.w - G.l - G.r;
  const xs = (e.clientX - r.left) * echelle;
  const i = Math.round(Math.min(Math.max((xs - G.l) / lp, 0), 1) * JOURS_GRAPHIQUE);
  if (!joursGraphique[i]) return;
  const cx = G.l + (i / JOURS_GRAPHIQUE) * lp;
  const ret = $("g-reticule");
  ret.setAttribute("x1", cx); ret.setAttribute("x2", cx); ret.setAttribute("visibility", "visible");
  courbesGraphique.forEach((c, k) => {
    const point = $(`g-point-${k}`);
    point.setAttribute("cx", cx); point.setAttribute("cy", yGraphique(c.valeurs[i])); point.setAttribute("visibility", "visible");
  });
  const comparaison = COMPARAISONS[filtreGraphique];
  const total = comparaison
    ? `<span>Total <b>${montant(courbesGraphique.reduce((s, c) => s + c.valeurs[i], 0))}</b></span>` : "";
  const bulle = $("graphique-bulle");
  bulle.innerHTML = `<b>${dateLongue(joursGraphique[i])}${comparaison ? ` · ${comparaison.titre}` : ""}</b>${courbesGraphique.map((c) =>
    `<span><i class="cle ${c.couleur}"></i>${echapper(c.nom)} <b>${montant(c.valeurs[i])}</b></span>`).join("")}${total}`;
  bulle.hidden = false;
  const zone = $("graphique-zone").getBoundingClientRect();
  const px = cx / echelle;
  const gauche = px + bulle.offsetWidth + 16 > zone.width ? px - bulle.offsetWidth - 12 : px + 12;
  bulle.style.left = `${Math.max(0, gauche)}px`;
  // En haut ou en bas du graphique : du côté le plus loin des points survolés.
  const points = courbesGraphique.map((c) => yGraphique(c.valeurs[i]) / echelle);
  const hb = bulle.offsetHeight;
  const choix = [8, Math.max(8, zone.height - hb - 40)];
  const ecart = (haut) => Math.min(...points.map((p) => (p < haut ? haut - p : p > haut + hb ? p - haut - hb : -1)));
  bulle.style.top = `${choix.reduce((a, b) => (ecart(b) > ecart(a) ? b : a))}px`;
}
function finSurvol() {
  $("graphique-bulle").hidden = true;
  $("g-reticule")?.setAttribute("visibility", "hidden");
  document.querySelectorAll("#graphique .g-point").forEach((p) => p.setAttribute("visibility", "hidden"));
}
$("graphique").addEventListener("pointermove", survolGraphique);
$("graphique").addEventListener("pointerleave", finSurvol);

// ---------- Corbeille : prêts supprimés, gardés 30 jours ----------

let corbeille = [];

function carteSupprime(p) {
  return `
    <article class="card loan supprime">
      <div class="loan-head">
        <span class="avatar">${echapper(p.pseudo.charAt(0))}</span>
        <div class="loan-who">
          <strong>${echapper(p.pseudo)}</strong>
          <span>${p.supprime_par_bp ? `Supprimé dans Black-Pearl le ${dateCourte(p.supprime_le)}`
            : `Supprimé le ${dateCourte(p.supprime_le)}${p.supprime_par ? ` par ${echapper(p.supprime_par)}` : ""}`}</span>
        </div>
        <span class="badge ${p.statut}">${STATUTS[p.statut]}</span>
      </div>
      <p class="small">${montant(p.capital)} prêtées le ${dateCourte(p.date_pret)}, échéance le ${dateCourte(p.date_rendu)}${
        p.auteur_nom && moi.role !== "preteur" ? `, par ${echapper(p.auteur_nom)}` : ""}</p>
      <div class="loan-actions">${
        p.supprime_par_bp ? '<p class="verrou">Pour le remettre, recrée-le dans Black-Pearl : la synchro le ramènera ici.</p>'
          : p.lecture_seule ? "" : `<button type="button" class="ghost" data-restaurer="${p.id}">Restaurer</button>`}
      </div>
    </article>`;
}

function afficherCorbeille() {
  $("corbeille").hidden = !corbeille.length;
  $("compteur-corbeille").textContent = corbeille.length;
  $("liste-corbeille").innerHTML = corbeille.map(carteSupprime).join("");
}

$("liste-corbeille").addEventListener("click", async (e) => {
  const bouton = e.target.closest("button[data-restaurer]");
  if (!bouton) return;
  const p = corbeille.find((x) => x.id === bouton.dataset.restaurer);
  bouton.disabled = true;
  try {
    await api("POST", `/api/prets/${bouton.dataset.restaurer}/restaurer`, {});
    afficherMessage($("message-corbeille"), `Prêt à ${p?.pseudo ?? "?"} restauré.`, "ok");
    await chargerPrets();
  } catch (err) {
    afficherMessage($("message-corbeille"), err.message, "erreur");
    bouton.disabled = false;
  }
});

// ---------- Synchro automatique depuis Black-Pearl ----------

function ilYa(iso) {
  const minutes = Math.round((Date.now() - new Date(iso).getTime()) / 60000);
  if (minutes < 1) return "à l'instant";
  if (minutes < 60) return `il y a ${pluriel(minutes, "minute")}`;
  return `à ${new Date(iso).toLocaleTimeString("fr-FR", { hour: "2-digit", minute: "2-digit" })}`;
}

function afficherSynchro(s) {
  const bloc = $("synchro");
  bloc.hidden = !s.active;
  if (!s.active) return;
  bloc.className = "synchro " + (s.ok === true ? "ok" : s.ok === false ? "ko" : "");
  const minutes = Math.round(s.intervalle / 60);
  const rythme = minutes <= 1 ? "chaque minute" : `toutes les ${minutes} minutes`;
  let texte = `Synchro Black-Pearl (${rythme}, vers ${echapper(s.compte || "?")})`;
  if (!s.derniere) texte += " : en attente du premier passage.";
  else if (s.ok) texte += ` : à jour ${ilYa(s.derniere)}, ${pluriel(s.resultat.total, "prêt")} dans Black-Pearl.`;
  else texte += ` : échec ${ilYa(s.derniere)}. ${echapper(s.message)}`;
  $("synchro-texte").innerHTML = texte;
  $("synchro-lancer").hidden = !s.peut_lancer;
}

async function chargerSynchro() {
  afficherSynchro(await api("GET", "/api/synchro"));
}

$("synchro-lancer").addEventListener("click", async () => {
  const bouton = $("synchro-lancer");
  bouton.disabled = true;
  try {
    const s = await api("POST", "/api/synchro", {});
    afficherSynchro(s);
    if (s.ok && s.resultat) {
      const r = s.resultat;
      afficherMessage($("message-historique"),
        `Synchro : ${r.ajoutes} ajouté(s), ${r.mis_a_jour} mis à jour, ${r.supprimes} retiré(s).`, "ok");
    }
    await chargerPrets();
  } catch (err) {
    afficherMessage($("message-historique"), err.message, "erreur");
  } finally {
    bouton.disabled = false;
  }
});

// La synchro tourne sur le serveur : la page se met à jour toute seule chaque minute.
setInterval(() => {
  if (document.hidden || !moi || enEdition || saisieDiscord) return; // pas pendant une saisie : elle serait effacée
  chargerPrets().catch(() => {});
  chargerSynchro().catch(() => {});
}, 60000);

// ---------- Admin : demandes et comptes ----------

const optionsRole = (choisi) =>
  ["preteur", "banquier"].map((r) => `<option value="${r}" ${r === choisi ? "selected" : ""}>${ROLES[r]}</option>`).join("");

function carteDemande(c) {
  return `
    <article class="card loan attente">
      <div class="loan-head">
        <span class="avatar attente">${echapper(c.identifiant.charAt(0))}</span>
        <div class="loan-who">
          <strong>${echapper(c.identifiant)}</strong>
          <span>Demande envoyée le ${dateCourte(c.cree_le)}</span>
        </div>
        <span class="badge attente">${ROLES[c.role]}</span>
      </div>
      ${c.message ? `<p class="loan-note">« ${echapper(c.message)} »</p>` : ""}
      <div class="loan-actions">
        <span class="input-wrap"><select data-id="${c.id}" aria-label="Rôle accordé">${optionsRole(c.role)}</select></span>
        <button type="button" class="btn primary" data-action="accepter" data-id="${c.id}">Accepter</button>
        <button type="button" class="ghost danger" data-action="refuser" data-id="${c.id}">Refuser</button>
      </div>
    </article>`;
}

function carteCompte(c) {
  const gere = c.role !== "admin";
  const connexion = c.derniere_connexion ? dateCourte(c.derniere_connexion) : "jamais";
  const badge = c.actif
    ? `<span class="badge role-${c.role}">${ROLES[c.role]}</span>`
    : `<span class="badge desactive">Désactivé</span>`;
  return `
    <article class="card loan ${c.actif ? "" : "inactif"}">
      <div class="loan-head">
        <span class="avatar ${c.role}">${echapper(c.identifiant.charAt(0))}</span>
        <div class="loan-who">
          <strong>${echapper(c.identifiant)}</strong>
          <span>${c.id === moi.id ? "C'est toi" : ROLES[c.role]}</span>
        </div>
        ${badge}
      </div>
      <dl class="infos">
        <div><dt>Créé le</dt><dd>${dateCourte(c.cree_le)}</dd></div>
        <div><dt>Dernière connexion</dt><dd>${connexion}</dd></div>
        <div><dt>Double auth.</dt><dd>${c.totp ? "active" : "non"}</dd></div>
      </dl>
      ${
        gere
          ? `<div class="loan-actions">
        <span class="input-wrap"><select data-action="role" data-id="${c.id}" aria-label="Rôle">${optionsRole(c.role)}</select></span>
        <form class="ligne-saisie" data-id="${c.id}" hidden>
          <span class="input-wrap"><input name="mot_de_passe" type="text" autocomplete="off" placeholder="Nouveau mot de passe (8 min.)"></span>
          <button type="submit" class="btn primary">Valider</button>
        </form>
        <button type="button" class="ghost" data-action="mdp" data-id="${c.id}">Mot de passe</button>
        <button type="button" class="ghost" data-action="actif" data-id="${c.id}">${c.actif ? "Désactiver" : "Réactiver"}</button>
        <button type="button" class="ghost danger" data-action="supprimer" data-id="${c.id}">Supprimer</button>
      </div>`
          : ""
      }
    </article>`;
}

function afficherDemandes() {
  const demandes = comptes.filter((c) => c.en_attente);
  $("compteur-demandes").textContent = demandes.length;
  $("compteur-demandes").hidden = !demandes.length;
  $("kpi-demandes").textContent = demandes.length;
  $("liste-demandes").innerHTML = demandes.map(carteDemande).join("");
  $("vide-demandes").hidden = demandes.length > 0;
}

function afficherComptes() {
  afficherDemandes();
  const actifs = comptes.filter((c) => !c.en_attente);
  $("kpi-banquiers").textContent = actifs.filter((c) => c.role === "banquier").length;
  $("kpi-preteurs").textContent = actifs.filter((c) => c.role === "preteur").length;
  $("kpi-desactives").textContent = actifs.filter((c) => !c.actif).length;

  const recherche = $("recherche-compte").value.trim().toLowerCase();
  const visibles = actifs.filter((c) => {
    if (!c.identifiant.toLowerCase().includes(recherche)) return false;
    if (filtreComptes === "desactive") return !c.actif;
    return !filtreComptes || c.role === filtreComptes;
  });
  $("liste-comptes").innerHTML = visibles.map(carteCompte).join("");
  $("vide-comptes").hidden = visibles.length > 0;
}

async function chargerComptes() {
  comptes = await api("GET", "/api/comptes");
  afficherComptes();
}

$("liste-demandes").addEventListener("click", async (e) => {
  const bouton = e.target.closest("button[data-action]");
  if (!bouton) return;
  const c = comptes.find((x) => x.id === bouton.dataset.id);
  if (!c) return;
  try {
    if (bouton.dataset.action === "accepter") {
      const role = bouton.closest(".loan").querySelector("select").value;
      await api("POST", `/api/comptes/${c.id}/accepter`, { role });
      afficherMessage($("message-demandes"), `« ${c.identifiant} » accepté comme ${ROLES[role].toLowerCase()}. Il peut se connecter.`, "ok");
    } else {
      if (!confirme(bouton, afficherDemandes)) return;
      await api("DELETE", `/api/comptes/${c.id}`);
      afficherMessage($("message-demandes"), `Demande de « ${c.identifiant} » refusée.`, "ok");
    }
  } catch (err) {
    afficherMessage($("message-demandes"), err.message, "erreur");
  }
  await chargerComptes();
});

async function modifierCompte(id, changement, texteOk) {
  try {
    await api("POST", `/api/comptes/${id}`, changement);
    afficherMessage($("message-comptes"), texteOk, "ok");
  } catch (err) {
    afficherMessage($("message-comptes"), err.message, "erreur");
  }
  await chargerComptes();
}

$("form-compte").addEventListener("submit", async (e) => {
  e.preventDefault();
  const form = e.target;
  try {
    const c = await api("POST", "/api/comptes", Object.fromEntries(new FormData(form)));
    afficherMessage($("message-compte"), `Compte ${ROLES[c.role].toLowerCase()} « ${c.identifiant} » créé.`, "ok");
    form.reset();
    await chargerComptes();
  } catch (err) {
    afficherMessage($("message-compte"), err.message, "erreur");
  }
});

$("liste-comptes").addEventListener("click", async (e) => {
  const bouton = e.target.closest("button[data-action]");
  if (!bouton) return;
  const c = comptes.find((x) => x.id === bouton.dataset.id);
  if (!c) return;
  if (bouton.dataset.action === "mdp") {
    const form = bouton.closest(".loan").querySelector(".ligne-saisie");
    form.hidden = !form.hidden;
    if (!form.hidden) form.mot_de_passe.focus();
  } else if (bouton.dataset.action === "actif") {
    await modifierCompte(c.id, { actif: !c.actif }, `« ${c.identifiant} » ${c.actif ? "désactivé" : "réactivé"}.`);
  } else if (bouton.dataset.action === "supprimer") {
    if (!confirme(bouton, afficherComptes)) return;
    try {
      await api("DELETE", `/api/comptes/${c.id}`);
      afficherMessage($("message-comptes"), `« ${c.identifiant} » supprimé. Ses prêts sont gardés.`, "ok");
    } catch (err) {
      afficherMessage($("message-comptes"), err.message, "erreur");
    }
    await chargerComptes();
  }
});

$("liste-comptes").addEventListener("change", async (e) => {
  const select = e.target.closest("select[data-action='role']");
  if (!select) return;
  const c = comptes.find((x) => x.id === select.dataset.id);
  await modifierCompte(c.id, { role: select.value }, `« ${c.identifiant} » est maintenant ${ROLES[select.value].toLowerCase()}.`);
});

$("liste-comptes").addEventListener("submit", async (e) => {
  e.preventDefault();
  const form = e.target.closest(".ligne-saisie");
  const c = comptes.find((x) => x.id === form.dataset.id);
  await modifierCompte(c.id, { mot_de_passe: form.mot_de_passe.value },
    `Nouveau mot de passe de « ${c.identifiant} » enregistré${c.totp ? " ; sa double authentification est retirée (à réactiver depuis son compte)" : ""}.`);
});

$("recherche-compte").addEventListener("input", afficherComptes);
brancherFiltres($("filtres-comptes"), (f) => {
  filtreComptes = f;
  afficherComptes();
});

// ---------- Démarrage ----------

// ---------- Admin : badges des clients (Fidèle et VIP donnés à la main) ----------

let filtreClients = "a-decider";
let clientsAffiches = [];

function carteClient(c, i) {
  const d = c.detail;
  const avance = !d || d.avance_moyenne === null ? "—"
    : `${jours1(d.avance_moyenne)} ${d.avance_moyenne >= 0 ? "d'avance" : "de retard"}`;
  const decision = c.decide_par
    ? `<div><dt>Décision</dt><dd>${c.refuse ? `${NOMS_BADGES[c.refuse]} refusé` : `${NOMS_BADGES[c.badge]} donné`}<small>par ${echapper(c.decide_par)}, le ${dateCourte(c.decide_le)}</small></dd></div>` : "";
  const choix = [["", "Aucun badge"], ["fidele", "Fidèle"], ["vip", "VIP"]];
  if (c.en_validation) choix.push(["refuse", `Refuser le passage ${NOMS_BADGES[c.en_validation]}`]);
  const options = choix
    .map(([v, t]) => `<option value="${v}"${(c.badge || "") === v ? " selected" : ""}>${t}</option>`).join("");
  return `
    <article class="card loan">
      <div class="loan-head">
        <span class="avatar">${echapper(c.pseudo.charAt(0))}</span>
        <div class="loan-who">
          <strong>${echapper(c.pseudo)}</strong>
          <span class="tags">${badgesClient(c)}</span>
        </div>
      </div>
      <dl class="infos">
        <div><dt>Prêts</dt><dd>${d ? d.prets : "—"}</dd></div>
        <div><dt>Emprunté</dt><dd>${d ? chiffre(d.emprunte) : "—"}<small>${UNITE}</small></dd></div>
        <div><dt>En moyenne</dt><dd>${avance}</dd></div>
        ${decision}
      </dl>
      ${blocDiscordClient(c.pseudo, Boolean(d && d.prets > d.rembourses))}
      <div class="fusion-client">
        ${(c.alias || []).length ? `<p class="small">Aussi appelé : ${c.alias.map((a) =>
          `<span class="alias">${echapper(a)} <button type="button" class="lien" data-separer="${echapper(a)}" title="Redevient un client à part">Séparer</button></span>`).join(" ")}</p>` : ""}
        <button type="button" class="lien" data-fusion-ouvrir>Rattacher un autre pseudo…</button>
        <form class="ligne-saisie form-fusion" data-avec="${echapper(c.pseudo)}" novalidate hidden>
          <span class="input-wrap"><input name="pseudo" autocomplete="off" maxlength="40" placeholder="Autre pseudo du même joueur" aria-label="Autre pseudo du même joueur"></span>
          <button type="submit" class="btn primary">Rattacher</button>
        </form>
      </div>
      <div class="loan-actions">
        <span class="input-wrap"><select data-i="${i}" aria-label="Badge de ${echapper(c.pseudo)}">${options}</select></span>
        ${c.en_validation && etatDiscord?.actif
          ? `<button type="button" class="ghost" data-sondage="${i}" title="Poster le sondage OUI / NON de 24 h dans le salon Discord">Envoyer le sondage Discord</button>` : ""}
      </div>
    </article>`;
}

const aDecider = (c) => Boolean(c.en_validation);

function afficherClientsAdmin() {
  const tous = Object.values(clients);
  $("compteur-a-decider").textContent = tous.filter(aDecider).length;
  const recherche = $("recherche-client").value.trim().toLowerCase();
  clientsAffiches = tous
    .filter((c) => c.pseudo.toLowerCase().includes(recherche))
    .filter((c) => filtreClients === "a-decider" ? aDecider(c) : !filtreClients || c.badge === filtreClients)
    .sort((a, b) => (b.detail?.emprunte ?? 0) - (a.detail?.emprunte ?? 0));
  $("liste-clients").innerHTML = clientsAffiches.map(carteClient).join("");
  $("vide-clients").hidden = clientsAffiches.length > 0;
  $("etat-discord").textContent = etatDiscord?.actif
    ? `Sondages actifs : décision à ${etatDiscord.votants} votes ou au bout de 24 h.`
    : "Discord n'est pas réglé sur le serveur : pas de sondage.";
  const erreurDiscord = $("erreur-discord");
  erreurDiscord.hidden = !etatDiscord?.erreur;
  erreurDiscord.textContent = etatDiscord?.erreur ? `Discord : ${etatDiscord.erreur}` : "";
  $("vide-clients").textContent = filtreClients === "a-decider" && !recherche
    ? "Aucun client en validation : personne de nouveau ne remplit les conditions."
    : "Aucun client pour cette recherche.";
}

$("liste-clients").addEventListener("change", async (e) => {
  const c = clientsAffiches[Number(e.target.dataset.i)];
  if (!c) return;
  const choix = e.target.value;
  // Refuser : le badge actuel est gardé, le passage en validation est refusé.
  // Donner un badge : un refus de VIP reste valable tant que VIP n'est pas donné.
  const corps = choix === "refuse"
    ? { pseudo: c.pseudo, badge: c.badge || "", refuse: c.en_validation }
    : { pseudo: c.pseudo, badge: choix, refuse: c.refuse === "vip" && choix !== "vip" ? "vip" : "" };
  try {
    await api("POST", "/api/clients/badge", corps);
    afficherMessage($("message-clients"),
      choix === "refuse" ? `Passage ${NOMS_BADGES[c.en_validation]} refusé pour ${c.pseudo}.`
        : choix ? `${c.pseudo} est maintenant ${NOMS_BADGES[choix]}.` : `Badge de ${c.pseudo} retiré.`, "ok");
    await chargerPrets();
  } catch (err) {
    afficherMessage($("message-clients"), err.message, "erreur");
    afficherClientsAdmin();
  }
});
$("liste-clients").addEventListener("click", async (e) => {
  const bouton = e.target.closest("button[data-sondage]");
  if (!bouton) return;
  const c = clientsAffiches[Number(bouton.dataset.sondage)];
  bouton.disabled = true;
  try {
    await api("POST", "/api/clients/sondage", { pseudo: c.pseudo });
    afficherMessage($("message-clients"), `Sondage pour ${c.pseudo} envoyé dans Discord.`, "ok");
  } catch (err) {
    afficherMessage($("message-clients"), err.message, "erreur");
  }
  bouton.disabled = false;
});
$("tester-discord").addEventListener("click", async () => {
  const bouton = $("tester-discord");
  bouton.disabled = true;
  afficherMessage($("message-clients"), "Envoi du sondage d'essai…");
  try {
    await api("POST", "/api/discord/test", {});
    afficherMessage($("message-clients"), "Ça marche : un sondage d'essai est arrivé dans le salon Discord, et le serveur arrive à le relire.", "ok");
  } catch (err) {
    afficherMessage($("message-clients"), err.message, "erreur");
  }
  bouton.disabled = false;
});
// Fusion de pseudos : « Linven2 » rattaché à « Linven » (même client pour les badges, les rappels…).
$("liste-clients").addEventListener("click", async (e) => {
  const ouvrir = e.target.closest("[data-fusion-ouvrir]");
  if (ouvrir) {
    const form = ouvrir.parentElement.querySelector(".form-fusion");
    form.hidden = !form.hidden;
    saisieDiscord = !form.hidden;
    if (!form.hidden) form.pseudo.focus();
    return;
  }
  const separer = e.target.closest("[data-separer]");
  if (!separer) return;
  if (!confirme(separer, afficherClientsAdmin)) return;
  try {
    await api("POST", "/api/clients/separer", { pseudo: separer.dataset.separer });
    afficherMessage($("message-clients"), `« ${separer.dataset.separer} » est de nouveau un client à part.`, "ok");
    await chargerPrets();
  } catch (err) {
    afficherMessage($("message-clients"), err.message, "erreur");
  }
});
$("liste-clients").addEventListener("submit", async (e) => {
  const form = e.target.closest(".form-fusion");
  if (!form) return;
  e.preventDefault();
  try {
    const r = await api("POST", "/api/clients/fusion", { pseudo: form.pseudo.value, avec: form.dataset.avec });
    saisieDiscord = false;
    afficherMessage($("message-clients"), `« ${r.pseudo} » est maintenant le même client que « ${r.avec} » : prêts, badge et rappels réunis.`, "ok");
    await chargerPrets();
  } catch (err) {
    afficherMessage($("message-clients"), err.message, "erreur");
  }
});

$("recherche-client").addEventListener("input", afficherClientsAdmin);
brancherFiltres($("filtres-clients"), (f) => {
  filtreClients = f;
  afficherClientsAdmin();
});

// ---------- Admin : journal des actions ----------

let journal = [];
const ACTIONS = {
  "connexion": "Connexion",
  "connexion.echec": "Connexion refusée",
  "deconnexion": "Déconnexion",
  "pret.ajout": "Prêt ajouté",
  "pret.modifie": "Prêt modifié",
  "pret.rembourse": "Prêt remboursé",
  "pret.remboursement_annule": "Remboursement annulé",
  "pret.supprime": "Prêt supprimé",
  "pret.restaure": "Prêt restauré",
  "pret.versement": "Versement partiel",
  "pret.versement_retire": "Versement retiré",
  "compte.demande": "Demande de compte",
  "compte.creation": "Compte créé",
  "compte.accepte": "Demande acceptée",
  "compte.modifie": "Compte modifié",
  "compte.supprime": "Compte supprimé",
  "compte.mot_de_passe": "Mot de passe changé",
  "compte.sessions_fermees": "Autres appareils déconnectés",
  "compte.totp_active": "Double authentification activée",
  "compte.totp_retire": "Double authentification retirée",
  "client.badge": "Badge client",
  "client.sondage": "Sondage Discord envoyé",
  "client.vote_discord": "Vote Discord appliqué",
  "import.black_pearl": "Import Black-Pearl",
  "synchro.manuelle": "Synchro lancée",
  "synchro.supprime": "Supprimé dans Black-Pearl",
  "rappel.envoye": "Rappel Discord envoyé",
  "rappel.client": "Rappel envoyé au client",
  "client.discord": "Discord du client",
  "client.relance": "Client relancé sur Discord",
  "client.fusion": "Pseudos fusionnés",
  "export.csv": "Export CSV",
  "client.separe": "Pseudos séparés",
  "rappels.reglages": "Rappels réglés",
};
const CHAMPS = { pseudo: "pseudo", capital: "somme", taux: "taux", malus: "malus", date_pret: "date du prêt", date_rendu: "échéance", note: "note" };

// Détail lisible d'une ligne du journal.
function detailJournal(l) {
  const d = l.details || {};
  switch (l.action) {
    case "connexion.echec": return `${d.identifiant || "?"} (${d.raison === "code" ? "code faux" : "mauvais mot de passe"})`;
    case "pret.ajout": case "pret.rembourse": case "pret.remboursement_annule": case "pret.supprime": case "pret.restaure":
      return `${d.pseudo} · ${montant(d.capital ?? 0)}${d.auteur ? ` · prêt de ${d.auteur}` : ""}`;
    case "pret.versement": case "pret.versement_retire":
      return `${d.pseudo} · ${montant(Number(String(d.montant).replace(/\s/g, "").replace(",", ".")) || 0)}${d.reste !== undefined ? ` · reste ${montant(d.reste)}` : ""}`;
    case "pret.modifie": return `${d.pseudo} : ${(d.changes || []).map((c) => CHAMPS[c] || c).join(", ")}`;
    case "compte.demande": case "compte.creation": case "compte.accepte":
      return `${d.identifiant ?? ""}${d.role ? ` (${ROLES[d.role] || d.role})` : ""}`;
    case "compte.modifie":
      return [d.identifiant, d.role && `rôle ${ROLES[d.role] || d.role}`, "actif" in d && (d.actif ? "réactivé" : "désactivé"), d.mot_de_passe && "nouveau mot de passe"]
        .filter(Boolean).join(" · ");
    case "compte.supprime": return d.identifiant ?? "";
    case "client.badge": return `${d.pseudo} : ${d.refuse ? `${NOMS_BADGES[d.refuse]} refusé` : d.badge ? NOMS_BADGES[d.badge] : "badge retiré"}`;
    case "client.sondage": return `${d.pseudo} (${NOMS_BADGES[d.niveau] || d.niveau})`;
    case "client.vote_discord": return `${d.pseudo} : ${NOMS_BADGES[d.niveau] || d.niveau} ${d.accepte ? "accordé" : "refusé"} (${d.oui} OUI, ${d.non} NON)`;
    case "synchro.supprime": return `${d.pseudo} · ${montant(d.capital ?? 0)}${d.statut === "rembourse" ? " (remboursé)" : d.reste ? ` · reste ${montant(d.reste)}` : ""}`;
    case "rappel.envoye": return `${d.lignes} ligne(s)`;
    case "rappel.client": case "client.relance": return `${d.pseudo} · ${pluriel(d.lignes, "prêt")}`;
    case "client.fusion": return `${d.pseudo} → ${d.avec}`;
    case "client.separe": return d.pseudo ?? "";
    case "client.discord": return `${d.pseudo} : ${d.lie ? "identifiant enregistré" : "identifiant retiré"}`;
    case "rappels.reglages": return d.actifs ? `activés vers ${d.heure} h${d.mention ? ", avec mention" : ", sans mention"}` : "désactivés";
        case "import.black_pearl": return `${d.ajoutes ?? 0} ajouté(s), ${d.mis_a_jour ?? 0} mis à jour`;
    default: return "";
  }
}

function afficherJournal() {
  const recherche = $("recherche-journal").value.trim().toLowerCase();
  const lignes = journal
    .map((l) => ({ l, action: ACTIONS[l.action] || l.action, detail: detailJournal(l) }))
    .filter(({ l, action, detail }) => !recherche || [l.par, action, detail, l.ip].some((t) => (t || "").toLowerCase().includes(recherche)))
    .slice(0, 200);
  $("lignes-journal").innerHTML = lignes.length
    ? lignes.map(({ l, action, detail }) => `
      <tr class="${l.action === "connexion.echec" ? "alerte-ligne" : ""}">
        <td>${dateCourte(l.le)} <small>${l.le.slice(11, 16)}</small></td>
        <td>${echapper(l.par || (l.action === "client.vote_discord" ? "Discord" : "—"))}${l.ip ? `<small>${echapper(l.ip)}</small>` : ""}</td>
        <td>${echapper(action)}</td>
        <td class="detail-journal">${echapper(detail)}</td>
      </tr>`).join("")
    : '<tr><td colspan="4" class="small">Aucune action pour cette recherche.</td></tr>';
}

async function chargerJournal() {
  journal = await api("GET", "/api/journal");
  afficherJournal();
}
$("recherche-journal").addEventListener("input", afficherJournal);
$("actualiser-journal").addEventListener("click", () => chargerJournal().catch(() => {}));

async function demarrer() {
  moi = await api("GET", "/api/moi");
  $("qui").innerHTML = `<b>${echapper(moi.identifiant)}</b> <span class="badge role-${moi.role}">${ROLES[moi.role]}</span>`;
  document.querySelector('.tabs [data-vue="admin"]').hidden = moi.role !== "admin";
  if (moi.role === "admin") installerImport(); // Black-Pearl : l'admin seulement
  montrerVue();
  await chargerReglages();
  await chargerPrets();
  await chargerSynchro();
  if (moi.role === "admin") await Promise.all([chargerComptes(), chargerJournal()]);
  if (!moi.guide_fait) ouvrirGuide(true); // obligatoire tant qu'il n'a pas été suivi jusqu'au bout
}

// ---------- Guide de prise en main : visite guidée sur les vrais éléments ----------
//
// Chaque étape ouvre le bon onglet, fait défiler jusqu'à l'élément, l'entoure (le reste de la page
// s'assombrit) et place une bulle d'explication à côté. Les étapes dépendent du rôle et de ce qui
// existe (un prêt réel sert d'exemple s'il y en a un).

let etapes = [];
let guideObligatoire = false;
let etape = 0;
let vueAvantGuide = "menu";

function etapesDuGuide() {
  const admin = moi.role === "admin";
  const preteur = moi.role === "preteur";
  const aDesPrets = prets.length > 0;
  const liste = [
    { titre: "Bienvenue sur Le-Continental", vue: "menu",
      texte: "Ce logiciel sert à <b>enregistrer les prêts de perles</b> que tu fais et à <b>suivre leur remboursement</b>. Suis la visite : elle te montre où tout se trouve (flèches du clavier pour avancer)." +
        (guideObligatoire ? " <b>Pour ta première connexion, va jusqu'au bout</b> : ça prend une minute." : " Échap pour quitter.") },
    { cible: '.tabs [data-vue="menu"]', vue: "menu", titre: "L'onglet Menu",
      texte: "C'est ici que tu <b>enregistres un nouveau prêt</b>." },
    { cible: "#formulaire .essentiel", vue: "menu", titre: "Le joueur et la somme",
      texte: "Écris le <b>pseudo</b> du joueur et la <b>somme prêtée</b>, en perles. C'est tout ce qu'il faut : le reste est pré-rempli." },
    { cible: "#conditions", vue: "menu", ouvrirConditions: true, titre: "Les conditions",
      texte: "Le <b>taux d'intérêt</b>, le <b>malus par jour de retard</b> (100 % maximum) et la <b>date de rendu</b>. Adapte-les à chaque client : ils ne valent que pour ce prêt." },
    { cible: ".result", vue: "menu", titre: "Ce qu'il faudra rembourser",
      texte: "Le montant se calcule <b>pendant que tu tapes</b>, avec ce que coûterait un retard." },
    { cible: '#formulaire button[type="submit"]', vue: "menu", titre: "Enregistrer",
      texte: "Un clic, et le prêt part dans l'<b>Historique</b>." },
    { cible: ".reglages", vue: "menu", titre: "Tes réglages",
      texte: "Tes conditions habituelles : elles sont <b>pré-remplies à chaque nouveau prêt</b>. Le taux maximum en retard limite la hausse due au malus." },
    { cible: '.tabs [data-vue="historique"]', vue: "historique", titre: "L'onglet Historique",
      texte: "Le suivi " + (preteur ? "de tes prêts." : "de tous les prêts.") },
    { cible: "#kpis-perso", vue: "historique", titre: "Tes chiffres",
      texte: "<b>Tes propres prêts</b> : combien, le total prêté, ce qu'il reste à encaisser et les retards." },
    { cible: ".resume-preteurs", vue: "historique", fermerDetail: true, titre: preteur ? "Ton résumé" : "Le résumé",
      texte: preteur
        ? "Tes prêts en un coup d'œil : nombre, <b>perles prêtées</b>, <b>gains</b> (intérêts des prêts remboursés) et état."
        : "Pour <b>chaque banquier et prêteur</b> : nombre de prêts, perles prêtées, <b>gains</b> et état des prêts." },
    ...(aDesPrets ? [
      { cible: "#tableau-resume button.voir", vue: "historique", fermerDetail: true, titre: "Voir le détail",
        texte: "<b>Voir tous ses prêts</b> affiche, en dessous, une carte pour chacun de ses prêts." },
      { cible: "#liste .loan", vue: "historique", ouvrirDetail: true, titre: "Une carte par prêt",
        texte: "Le statut (en cours, en retard, remboursé), ce qu'il reste à rendre et les conditions. Quand le client a rendu, clique sur <b>Marquer remboursé</b>. En retard, le malus s'ajoute chaque jour." +
          (moi.role === "banquier" ? " Comme <b>banquier</b>, tu vois les prêts de tout le monde." : "") },
    ] : [
      { cible: ".resume-preteurs", vue: "historique", titre: "Tes prêts apparaîtront ici",
        texte: "Dès ton premier prêt, il apparaît dans ce résumé. <b>Voir tous ses prêts</b> affiche alors une carte par prêt, où tu cliques sur <b>Marquer remboursé</b> quand le client a rendu." },
    ]),
  ];
  if (admin) {
    liste.push(
      { cible: '.tabs [data-vue="admin"]', vue: "admin", titre: "L'onglet Admin",
        texte: "Visible par toi seul : la gestion des comptes." },
      { cible: document.querySelector("#liste-demandes .loan") ? "#liste-demandes" : "#vide-demandes", vue: "admin", titre: "Les demandes de compte",
        texte: "Les nouvelles personnes <b>demandent un compte</b> depuis la page de connexion. Accepte-les ici en choisissant leur rôle : <b>prêteur</b> (voit ses prêts) ou <b>banquier</b> (voit tous les prêts)." },
    );
  }
  liste.push(
    { cible: ".topbar-droite", titre: "Ton compte",
      texte: "<b>Guide</b> relance cette visite, <b>Sécurité</b> pour ton mot de passe, la double authentification et tes appareils, <b>Déconnexion</b> pour quitter." },
    { vue: "menu", titre: "C'est parti !", texte: "Tu sais tout. <b>Bons prêts !</b>" },
  );
  return liste;
}

function elementVisible(el) {
  if (!el) return false;
  const r = el.getBoundingClientRect();
  return r.width > 0 && r.height > 0;
}

// Petits écrans (téléphone, en portrait comme en paysage) : la bulle est posée en bas de l'écran.
const ecranEtroit = window.matchMedia("(max-width: 700px), (max-height: 500px)");
function guideEnBas() {
  return ecranEtroit.matches;
}

// Place le cadre autour de l'élément et la bulle à côté (dessous, sinon dessus, sinon au centre).
function placerGuide() {
  if ($("guide").hidden) return;
  const e = etapes[etape];
  const cadre = $("guide-cadre");
  const bulle = $("guide-bulle");
  const el = e.cible ? document.querySelector(e.cible) : null;
  const vw = window.innerWidth, vh = window.innerHeight, marge = 12, ecart = 14;
  const hb = bulle.offsetHeight, lb = bulle.offsetWidth;
  bulle.classList.remove("dessous", "dessus", "en-haut");
  bulle.style.removeProperty("--fleche");
  // Sur téléphone, la bulle reste posée en bas de l'écran (le CSS la place) : seul le cadre bouge.
  const enBas = guideEnBas();
  if (enBas) bulle.style.top = bulle.style.left = "";

  if (!elementVisible(el)) {
    cadre.classList.add("centre");
    Object.assign(cadre.style, { top: `${vh / 2}px`, left: `${vw / 2}px`, width: "0px", height: "0px" });
    if (!enBas) Object.assign(bulle.style, { top: `${Math.max(marge, (vh - hb) / 2)}px`, left: `${(vw - lb) / 2}px` });
    return;
  }
  const r = el.getBoundingClientRect();
  const pad = 6;
  const haut = Math.max(4, r.top - pad), gauche = Math.max(4, r.left - pad);
  const larg = Math.min(vw - 8, r.width + pad * 2), haute = Math.min(vh - 8, r.height + pad * 2);
  cadre.classList.remove("centre");
  Object.assign(cadre.style, { top: `${haut}px`, left: `${gauche}px`, width: `${larg}px`, height: `${haute}px` });
  if (enBas) {
    // Élément caché par la bulle (les onglets du bas, par exemple) : la bulle passe en haut.
    bulle.classList.toggle("en-haut", r.top > vh - hb - 24 && r.top > vh / 2);
    return;
  }

  let top;
  if (haut + haute + ecart + hb <= vh - marge) {
    top = haut + haute + ecart;
    bulle.classList.add("dessous");
  } else if (haut - ecart - hb >= marge) {
    top = haut - ecart - hb;
    bulle.classList.add("dessus");
  } else {
    top = Math.max(marge, vh - hb - marge); // élément très grand : la bulle se pose en bas de l'écran
  }
  const centre = gauche + larg / 2;
  const left = Math.min(Math.max(marge, centre - lb / 2), vw - lb - marge);
  bulle.style.setProperty("--fleche", `${Math.min(Math.max(22, centre - left), lb - 22)}px`);
  Object.assign(bulle.style, { top: `${top}px`, left: `${left}px` });
}

function montrerEtape() {
  const e = etapes[etape];
  if (e.vue && vueDemandee() !== e.vue) {
    location.hash = e.vue;
    montrerVue();
  }
  if (e.ouvrirConditions) $("conditions").open = true;
  // Étapes du détail : le guide l'ouvre (première personne du résumé) ou le referme.
  if (e.ouvrirDetail && !filtreAuteur) {
    filtreAuteur = document.querySelector("#tableau-resume button.voir")?.dataset.auteur || "*";
    afficherPrets();
  }
  if (e.fermerDetail && filtreAuteur) {
    filtreAuteur = null;
    afficherPrets();
  }
  $("guide-etape").textContent = `Guide · ${etape + 1} / ${etapes.length}`;
  $("guide-titre").textContent = e.titre;
  $("guide-texte").innerHTML = e.texte;
  $("guide-points").innerHTML = etapes.map((_, i) => `<span class="${i === etape ? "on" : ""}"></span>`).join("");
  $("guide-precedent").hidden = etape === 0;
  $("guide-suivant").textContent = etape === etapes.length - 1 ? "Terminer" : "Suivant";

  // Fait défiler jusqu'à l'élément (sans animation, pour que le cadre se place au bon endroit),
  // puis le cadre et la bulle glissent jusqu'à lui.
  const el = e.cible ? document.querySelector(e.cible) : null;
  if (elementVisible(el) && getComputedStyle(el).position !== "fixed") {
    const r = el.getBoundingClientRect();
    // Sur téléphone, la barre du haut n'est pas collée : l'élément peut monter plus haut.
    const hautMin = guideEnBas() ? 16 : 90;
    const libre = window.innerHeight - $("guide-bulle").offsetHeight - 40;
    if (r.top < hautMin || r.bottom > libre) {
      window.scrollBy({ top: r.top - Math.max(hautMin, (libre - r.height) / 2), behavior: "instant" });
    }
  }
  requestAnimationFrame(placerGuide);
  $("guide-suivant").focus({ preventScroll: true });
}

function ouvrirGuide(obligatoire = false) {
  guideObligatoire = obligatoire;
  $("guide-fermer").hidden = obligatoire; // la première fois, pas de « Passer »
  vueAvantGuide = vueDemandee();
  $("panneau-securite").hidden = true;
  etapes = etapesDuGuide();
  etape = 0;
  $("guide").hidden = false;
  document.body.classList.add("guide-ouvert");
  document.body.style.overflow = "hidden"; // la page ne défile plus qu'à la demande du guide
  montrerEtape();
}

function fermerGuide(termine = false) {
  if (guideObligatoire && !termine) return; // la première visite se suit jusqu'au bout
  $("guide").hidden = true;
  document.body.classList.remove("guide-ouvert");
  document.body.style.overflow = "";
  if (termine && !moi.guide_fait) {
    moi.guide_fait = true;
    api("POST", "/api/moi/guide", {}).catch(() => (moi.guide_fait = false));
  }
  guideObligatoire = false;
  location.hash = etape === etapes.length - 1 ? "menu" : vueAvantGuide;
  montrerVue();
  window.scrollTo(0, 0);
}

function allerA(n) {
  if (n < 0) return;
  if (n >= etapes.length) return fermerGuide(true);
  etape = n;
  $("guide-bulle").classList.add("change");
  setTimeout(() => {
    montrerEtape();
    $("guide-bulle").classList.remove("change");
  }, 120);
}

$("bouton-guide").addEventListener("click", () => ouvrirGuide(false));
$("guide-fermer").addEventListener("click", () => fermerGuide(false));
$("guide-precedent").addEventListener("click", () => allerA(etape - 1));
$("guide-suivant").addEventListener("click", () => allerA(etape + 1));
window.addEventListener("resize", placerGuide);
document.addEventListener("keydown", (e) => {
  if ($("guide").hidden) return;
  if (e.key === "Escape") fermerGuide(false);
  else if (e.key === "ArrowRight") allerA(etape + 1);
  else if (e.key === "ArrowLeft") allerA(etape - 1);
});

demarrer().catch((err) => afficherMessage($("message"), err.message, "erreur"));
