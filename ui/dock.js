const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

function esc(str) {
  return String(str ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

let loading = false;

async function refreshDockWindows() {
  if (loading) return;
  loading = true;
  try {
    const wins = await invoke("list_windows", { includeThumbnails: true });
    const list = document.getElementById("dock-list");
    if (!wins.length) {
      list.innerHTML = `<div class="dock-empty">No open desktop windows detected.</div>`;
      return;
    }
    list.innerHTML = "";
    for (const w of wins) {
      const card = document.createElement("div");
      card.className = "dock-card" + (w.is_minimized ? " is-minimized" : "");
      card.title = `${w.title}\nClick to focus in 16:9 workspace`;

      const iconHtml = w.icon_data_url
        ? `<img class="dock-placeholder-icon" src="${w.icon_data_url}" alt="" />`
        : `<div class="dock-placeholder-monogram">${esc((w.exe_name || "?").slice(0, 2).toUpperCase())}</div>`;

      const thumbHtml = w.thumbnail_data_url
        ? `<img class="dock-thumb-img" src="${w.thumbnail_data_url}" alt="${esc(w.title)}" />`
        : `<div class="dock-thumb-placeholder">
             ${iconHtml}
             <span class="dock-placeholder-label">${w.is_minimized ? "Minimized · Click to restore" : "Click to focus"}</span>
           </div>`;

      const minBadge = w.is_minimized
        ? `<span class="dock-min-badge">Minimized</span>`
        : "";

      const titleIcon = w.icon_data_url
        ? `<img class="dock-title-icon" src="${w.icon_data_url}" alt="" />`
        : "";

      card.innerHTML = `
        <div class="dock-thumb-wrap">
          ${thumbHtml}
          ${minBadge}
          <span class="dock-exe-badge">${esc(w.exe_name)}</span>
        </div>
        <div class="dock-card-title">${titleIcon}<span>${esc(w.title)}</span></div>
      `;

      card.addEventListener("click", async () => {
        await invoke("dock_focus_window", { hwnd: w.hwnd }).catch(() => {});
        setTimeout(refreshDockWindows, 350);
      });
      list.appendChild(card);
    }
  } catch (err) {
    console.error("Dock refresh error:", err);
  } finally {
    loading = false;
  }
}

document.getElementById("btn-snap-active").addEventListener("click", () => {
  invoke("dock_snap_active").catch(() => {});
});
document.getElementById("btn-dock-refresh").addEventListener("click", refreshDockWindows);
document.getElementById("btn-dock-close").addEventListener("click", () => {
  invoke("toggle_five_nine", { monitorId: null }).catch(() => {});
});

window.addEventListener("DOMContentLoaded", () => {
  refreshDockWindows();
  listen("dock-refresh", () => refreshDockWindows());
  setInterval(refreshDockWindows, 5000);
});
