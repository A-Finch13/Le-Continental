// Le-Continental : page de connexion et demande de compte.

const connexion = document.getElementById("connexion");
const demande = document.getElementById("demande");
const onglets = document.querySelectorAll("#onglets-connexion [data-vue]");

function montrer(vue) {
  onglets.forEach((b) => b.setAttribute("aria-selected", String(b.dataset.vue === vue)));
  connexion.hidden = vue !== "connexion";
  demande.hidden = vue !== "demande";
  (vue === "connexion" ? connexion : demande).identifiant.focus();
}

onglets.forEach((b) => b.addEventListener("click", () => montrer(b.dataset.vue)));
if (location.hash === "#demande") montrer("demande");

async function envoyer(adresse, formulaire) {
  const reponse = await fetch(adresse, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(Object.fromEntries(new FormData(formulaire))),
  }).catch(() => null);
  if (!reponse) return { ok: false, erreur: "Serveur injoignable." };
  const donnees = await reponse.json().catch(() => ({}));
  return { ok: reponse.ok, erreur: donnees.erreur || "Erreur du serveur.", codeRequis: Boolean(donnees.code_requis) };
}

connexion.addEventListener("submit", async (e) => {
  e.preventDefault();
  const message = document.getElementById("message");
  message.textContent = "";
  const resultat = await envoyer("/api/connexion", connexion);
  if (resultat.ok) {
    location.href = "/";
    return;
  }
  message.textContent = resultat.erreur;
  if (resultat.codeRequis) {
    // Double authentification : le mot de passe est bon, on demande le code (le mot de passe est gardé).
    document.getElementById("champ-code").hidden = false;
    connexion.code.disabled = false;
    connexion.code.value = "";
    connexion.code.focus();
    return;
  }
  connexion.mot_de_passe.value = "";
  connexion.mot_de_passe.focus();
});

// Changer d'identifiant ou de mot de passe : le code n'est plus demandé tant que le serveur ne le redemande pas.
for (const nom of ["identifiant", "mot_de_passe"]) {
  connexion[nom].addEventListener("input", () => {
    document.getElementById("champ-code").hidden = true;
    connexion.code.disabled = true;
  });
}

demande.addEventListener("submit", async (e) => {
  e.preventDefault();
  const message = document.getElementById("message-demande");
  if (demande.mot_de_passe.value !== demande.confirmation.value) {
    message.textContent = "Les deux mots de passe ne correspondent pas.";
    message.className = "message erreur";
    return;
  }
  const resultat = await envoyer("/api/demande", demande);
  if (resultat.ok) {
    const identifiant = demande.identifiant.value;
    demande.reset();
    message.textContent = `Demande envoyée. Dès que l'admin l'accepte, tu pourras te connecter avec « ${identifiant} ».`;
    message.className = "message ok";
  } else {
    message.textContent = resultat.erreur;
    message.className = "message erreur";
  }
});
