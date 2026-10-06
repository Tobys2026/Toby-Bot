const { invoke } = window.__TAURI__.core;
const input = document.getElementById("text");
const hide = () => invoke("close_capture_window").catch(() => {});

document.getElementById("form").addEventListener("submit", (e) => {
  e.preventDefault();
  const text = input.value.trim();
  if (!text) return hide();
  input.value = "";
  // Filing happens in the background; a notification confirms it.
  invoke("quick_capture", { text }).catch(() => {});
  hide();
});
window.addEventListener("keydown", (e) => { if (e.key === "Escape") hide(); });
window.addEventListener("blur", () => { if (!input.value.trim()) hide(); });
window.__TAURI__.event.listen("capture-reset", () => { input.value = ""; input.focus(); });
window.addEventListener("focus", () => input.focus());
