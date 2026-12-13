// The first window: show the folder offered, let the person choose another,
// and start fotela there. Every command is the app's own (src/main.rs).
const { invoke } = window.__TAURI__.core;

const folder = document.getElementById("folder");
const free = document.getElementById("free");
const change = document.getElementById("change");
const start = document.getElementById("start");
const refusal = document.getElementById("refusal");

// The absolute path of the folder shown.
let chosen = null;

function show(place) {
  chosen = place.path;
  folder.value = place.shown;
  folder.title = place.path;
  free.textContent = place.free ? `${place.free} ` : "";
}

function busy(yes) {
  start.disabled = yes;
  change.disabled = yes;
  start.textContent = yes ? "Starting…" : "Start fotela";
}

invoke("first_window").then(show);

change.addEventListener("click", async () => {
  const place = await invoke("pick_folder", { current: chosen });
  if (place) {
    show(place);
    refusal.hidden = true;
  }
});

start.addEventListener("click", async () => {
  busy(true);
  refusal.hidden = true;
  try {
    // On success the app opens fotela in the browser and closes this window.
    await invoke("start", { folder: chosen });
  } catch (sentence) {
    refusal.textContent = String(sentence);
    refusal.hidden = false;
    busy(false);
  }
});
