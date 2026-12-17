// Le-Continental : page « Hors ligne » (affichée par le service worker quand le serveur ne répond pas).
const recharger = () => location.reload();
document.getElementById("reessayer").addEventListener("click", recharger);
window.addEventListener("online", recharger);
