const titleElement = document.getElementById("title");
const detailElement = document.getElementById("detail");

function show(title, detail) {
  titleElement.textContent = String(title ?? "PeriHub");
  detailElement.textContent = String(detail ?? "");
}

window.__showAlert = show;
if (window.__perihubAlert) show(window.__perihubAlert.title, window.__perihubAlert.detail);
