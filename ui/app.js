const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const VCP = {
  BRIGHTNESS: 0x10,
  CONTRAST: 0x12,
  COLOR_TEMP: 0x14,
  PICTURE_MODE: 0x15,
  RED_GAIN: 0x16,
  GREEN_GAIN: 0x18,
  BLUE_GAIN: 0x1a,
  INPUT_SOURCE: 0x60,
  VOLUME: 0x62,
  MUTE: 0x8d,
  POWER_MODE: 0xd6,
  ASPECT_RATIO: 0xf5,
  ENERGY_SAVING: 0xf6,
  RESPONSE_TIME: 0xf7,
  ADAPTIVE_SYNC: 0xf8,
  BLACK_STABILIZER: 0xf9,
};

const GPU_COLOR_TEMP_PRESETS = [
  { id: "neutral", label: "Neutral (6500K · Default)", rgb: [50, 50, 50] },
  { id: "warm", label: "Warm (5500K · Comfort)", rgb: [56, 48, 34] },
  { id: "reader", label: "Soft Reader (4800K · Eye Care)", rgb: [60, 46, 22] },
  { id: "cool", label: "Cool (7500K · Crisp)", rgb: [44, 49, 58] },
  { id: "vivid_cool", label: "Vivid Cool (9300K)", rgb: [38, 46, 66] },
  { id: "custom", label: "Custom (Manual R/G/B)", rgb: null },
];

let pendingConfirmResolve = null;
function showConfirmModal(title, message, okLabel = "Confirm") {
  return new Promise((resolve) => {
    pendingConfirmResolve = resolve;
    document.getElementById("confirm-title").textContent = title;
    document.getElementById("confirm-msg").textContent = message;
    document.getElementById("btn-confirm-ok").textContent = okLabel;
    document.getElementById("modal-confirm").classList.remove("hidden");
  });
}

function finishConfirmModal(result) {
  document.getElementById("modal-confirm").classList.add("hidden");
  if (pendingConfirmResolve) {
    const fn = pendingConfirmResolve;
    pendingConfirmResolve = null;
    fn(result);
  }
}

const appState = {
  monitors: [],
  selectedMonitorId: null,
  layouts: [],
  config: null,
  fiveNineActive: false,
  selectedZoneForSnap: null,
  revertTimerId: null,
  revertPrevDeg: null,
};

// Debounce timers for smooth DDC slider dragging without saturating I2C
const ddcTimers = {};
function debouncedSetVcp(code, value, delay = 70) {
  const mon = currentMonitor();
  if (!mon) return;
  const key = `${mon.geometry.id}_${code}`;
  clearTimeout(ddcTimers[key]);
  ddcTimers[key] = setTimeout(async () => {
    try {
      await invoke("set_vcp", {
        monitorId: mon.geometry.id,
        code,
        value: Number(value),
      });
    } catch (err) {
      showToast(`DDC write failed (0x${code.toString(16).toUpperCase()}): ${err}`);
    }
  }, delay);
}

function currentMonitor() {
  return (
    appState.monitors.find((m) => m.geometry.id === appState.selectedMonitorId) ||
    appState.monitors[0] ||
    null
  );
}

let toastTimer = null;
function showToast(msg, ms = 2600) {
  const el = document.getElementById("toast");
  el.textContent = msg;
  el.classList.remove("hidden");
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => el.classList.add("hidden"), ms);
}

function updateSliderVisual(sliderId, fillId, caretId, valId, value, max = 100) {
  const clamped = Math.max(0, Math.min(max, Number(value)));
  const pct = max > 0 ? (clamped / max) * 100 : 0;
  const slider = document.getElementById(sliderId);
  const fill = document.getElementById(fillId);
  const caret = caretId ? document.getElementById(caretId) : null;
  const valEl = document.getElementById(valId);

  if (slider) {
    slider.max = String(max);
    slider.value = String(clamped);
  }
  if (fill) fill.style.width = `${pct}%`;
  if (caret) caret.style.left = `${pct}%`;
  if (valEl) valEl.textContent = String(clamped);
}

function renderMonitorDock() {
  const dock = document.getElementById("monitor-dock");
  dock.innerHTML = "";
  const slots = 4;
  for (let i = 0; i < slots; i++) {
    const mon = appState.monitors[i];
    const btn = document.createElement("button");
    btn.className = "dock-mon-slot";
    if (!mon) {
      btn.classList.add("empty");
      btn.disabled = true;
      btn.innerHTML = `
        <svg class="dock-mon-icon" viewBox="0 0 36 28" width="34" height="26" fill="none" stroke="currentColor" stroke-width="1.6">
          <rect x="3" y="2" width="30" height="19" rx="2" />
          <line x1="12" y1="25" x2="24" y2="25" />
          <line x1="18" y1="21" x2="18" y2="25" />
        </svg>
        <span class="dock-mon-name">&nbsp;</span>
      `;
    } else {
      const isSelected = mon.geometry.id === appState.selectedMonitorId;
      if (isSelected) btn.classList.add("active");
      btn.title = `${mon.geometry.friendly_name} (${mon.geometry.width}×${mon.geometry.height} @ ${mon.geometry.refresh_rate}Hz)`;
      btn.innerHTML = `
        <svg class="dock-mon-icon" viewBox="0 0 36 28" width="34" height="26" fill="none" stroke="currentColor" stroke-width="1.7">
          <rect x="3" y="2" width="30" height="19" rx="2.2" />
          ${isSelected ? '<polyline points="13,11.5 16.5,15 23.5,8.5" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" />' : ""}
          <line x1="12" y1="25.5" x2="24" y2="25.5" stroke-linecap="round" />
          <line x1="18" y1="21" x2="18" y2="25.5" />
        </svg>
        <span class="dock-mon-name">${escapeHtml(mon.geometry.friendly_name)}</span>
      `;
      btn.addEventListener("click", async () => {
        appState.selectedMonitorId = mon.geometry.id;
        await invoke("set_selected_monitor", { monitorId: mon.geometry.id }).catch(() => {});
        renderAllForCurrentMonitor();
      });
    }
    dock.appendChild(btn);
  }
}

function renderPictureModes(mon) {
  const sidebar = document.getElementById("mode-sidebar");
  sidebar.innerHTML = "";

  const groups = [
    { key: "GENERAL", title: "GENERAL MODE" },
    { key: "GAME", title: "GAME MODE" },
    { key: "ADVANCED", title: "ADVANCED MODE" },
  ];

  const activeVal = mon.picture_mode ? mon.picture_mode.current : null;

  for (const g of groups) {
    const lbl = document.createElement("div");
    lbl.className = "mode-group-label";
    lbl.textContent = g.title;
    sidebar.appendChild(lbl);

    const items = (mon.picture_modes || []).filter((p) => p.group === g.key);
    for (const preset of items) {
      const btn = document.createElement("button");
      btn.className = "mode-item";
      if (activeVal === preset.vcp_value) btn.classList.add("active");
      btn.textContent = preset.label;
      btn.title = `VCP 0x15 = ${preset.vcp_value}`;
      btn.addEventListener("click", async () => {
        sidebar.querySelectorAll(".mode-item").forEach((b) => b.classList.remove("active"));
        btn.classList.add("active");
        try {
          const res = await invoke("set_picture_mode", {
            monitorId: mon.geometry.id,
            vcpValue: preset.vcp_value,
          });
          if (res.picture_mode) mon.picture_mode = res.picture_mode;
          else mon.picture_mode = { code: VCP.PICTURE_MODE, current: preset.vcp_value, max: 255 };
          if (res.brightness) {
            mon.brightness = res.brightness;
            updateSliderVisual("slider-brightness", "fill-brightness", "caret-brightness", "val-brightness", res.brightness.current, res.brightness.max || 100);
          }
          if (res.contrast) {
            mon.contrast = res.contrast;
            updateSliderVisual("slider-contrast", "fill-contrast", "caret-contrast", "val-contrast", res.contrast.current, res.contrast.max || 100);
          }
          if (res.black_stabilizer) {
            mon.black_stabilizer = res.black_stabilizer;
            updateSliderVisual("slider-black-stab", "fill-black-stab", "caret-black-stab", "val-black-stab", res.black_stabilizer.current, 100);
          }
          showToast(`Picture Mode → ${preset.label}`);
        } catch (err) {
          showToast(`Failed setting mode ${preset.label}: ${err}`);
        }
      });
      sidebar.appendChild(btn);
    }
  }

  // Safe 1-click Reset to Custom + Neutral RGB LUT
  const resetBtn = document.createElement("button");
  resetBtn.className = "mode-reset-btn";
  resetBtn.textContent = "Safe Reset (Custom + RGB)";
  resetBtn.title = "Safely switches back to Custom mode (11) and resets GPU RGB balance to 50/50/50";
  resetBtn.addEventListener("click", async () => {
    try {
      await invoke("set_rgb_gain", { monitorId: mon.geometry.id, red: 50, green: 50, blue: 50 });
      if (appState.config) {
        if (!appState.config.rgb_gains) appState.config.rgb_gains = {};
        appState.config.rgb_gains[mon.geometry.id] = [50, 50, 50];
      }
      const res = await invoke("set_picture_mode", { monitorId: mon.geometry.id, vcpValue: 11 });
      if (res.picture_mode) mon.picture_mode = res.picture_mode;
      if (res.brightness) mon.brightness = res.brightness;
      if (res.contrast) mon.contrast = res.contrast;
      if (res.black_stabilizer) mon.black_stabilizer = res.black_stabilizer;
      renderAllForCurrentMonitor();
      showToast("Restored Custom mode & neutral 50/50/50 RGB");
    } catch (err) {
      showToast(`Safe reset failed: ${err}`);
    }
  });
  sidebar.appendChild(resetBtn);
}

function populateSelect(selectId, options, currentValue) {
  const el = document.getElementById(selectId);
  if (!el) return;
  el.innerHTML = "";
  for (const opt of options) {
    const o = document.createElement("option");
    o.value = String(opt.value);
    o.textContent = opt.label;
    if (currentValue !== null && currentValue !== undefined && Number(opt.value) === Number(currentValue)) {
      o.selected = true;
    }
    el.appendChild(o);
  }
}

function renderScreenSettings(mon) {
  renderPictureModes(mon);

  // Brightness & Contrast
  const br = mon.brightness?.current ?? 50;
  const brMax = mon.brightness?.max || 100;
  updateSliderVisual("slider-brightness", "fill-brightness", "caret-brightness", "val-brightness", br, brMax);

  const ct = mon.contrast?.current ?? 50;
  const ctMax = mon.contrast?.max || 100;
  updateSliderVisual("slider-contrast", "fill-contrast", "caret-contrast", "val-contrast", ct, ctMax);

  // Orientation
  const deg = mon.geometry.orientation ?? 0;
  document.querySelectorAll("#orientation-bar .orient-btn").forEach((b) => {
    b.classList.toggle("active", Number(b.dataset.deg) === deg);
  });

  // Game controls
  populateSelect("select-response-time", mon.response_time_options || [], mon.response_time?.current);
  populateSelect("select-adaptive-sync", mon.adaptive_sync_options || [], mon.adaptive_sync?.current);

  const bs = mon.black_stabilizer?.current ?? 50;
  updateSliderVisual("slider-black-stab", "fill-black-stab", "caret-black-stab", "val-black-stab", bs, 100);
}

function renderExtraDdc(mon) {
  const vol = mon.volume?.current ?? 20;
  updateSliderVisual("slider-volume", "fill-volume", "caret-volume", "val-volume", vol, mon.volume?.max || 100);

  const isMuted = mon.mute?.current === 1;
  const muteBtn = document.getElementById("btn-mute");
  muteBtn.classList.toggle("muted", isMuted);
  document.getElementById("mute-label").textContent = isMuted ? "Muted" : "Unmuted";

  // Input source pills
  const inputWrap = document.getElementById("input-pills");
  inputWrap.innerHTML = "";
  const curInput = mon.input_source?.current;
  for (const opt of mon.input_options || []) {
    const btn = document.createElement("button");
    btn.className = "input-pill-btn";
    if (curInput === opt.value) btn.classList.add("active");
    btn.textContent = opt.label;
    btn.addEventListener("click", async () => {
      if (curInput === opt.value) return;
      const ok = await showConfirmModal(
        "Switch Monitor Input?",
        `Switch "${mon.geometry.friendly_name}" input source to ${opt.label}? Your current video signal will switch away.`,
        `Switch to ${opt.label}`
      );
      if (!ok) return;
      try {
        await invoke("set_vcp", {
          monitorId: mon.geometry.id,
          code: VCP.INPUT_SOURCE,
          value: opt.value,
        });
        mon.input_source = { code: VCP.INPUT_SOURCE, current: opt.value, max: 255 };
        renderExtraDdc(mon);
        showToast(`Input switched to ${opt.label}`);
      } catch (err) {
        showToast(`Input switch failed: ${err}`);
      }
    });
    inputWrap.appendChild(btn);
  }

  populateSelect("select-aspect", mon.aspect_ratio_options || [], mon.aspect_ratio?.current);
  populateSelect("select-energy", mon.energy_saving_options || [], mon.energy_saving?.current);

  const savedRgb = appState.config?.rgb_gains?.[mon.geometry.id] || [50, 50, 50];
  renderGpuColorTempSelect(savedRgb);
  updateSliderVisual("slider-red", "fill-red", null, "val-red", savedRgb[0], 100);
  updateSliderVisual("slider-green", "fill-green", null, "val-green", savedRgb[1], 100);
  updateSliderVisual("slider-blue", "fill-blue", null, "val-blue", savedRgb[2], 100);
}

function renderGpuColorTempSelect(rgb) {
  const el = document.getElementById("select-color-temp");
  if (!el) return;
  const matched =
    GPU_COLOR_TEMP_PRESETS.find(
      (p) => p.rgb && p.rgb[0] === rgb[0] && p.rgb[1] === rgb[1] && p.rgb[2] === rgb[2]
    )?.id || "custom";
  el.innerHTML = "";
  for (const p of GPU_COLOR_TEMP_PRESETS) {
    const o = document.createElement("option");
    o.value = p.id;
    o.textContent = p.label;
    if (p.id === matched) o.selected = true;
    el.appendChild(o);
  }
}

// Screen Split SVG wireframe generator
function buildLayoutIconSvg(layout) {
  if (layout.id === "full") {
    return `
      <svg viewBox="0 0 60 36">
        <rect x="2" y="2" width="56" height="32" rx="2" fill="rgba(148,163,184,0.22)" stroke="rgba(148,163,184,0.45)" stroke-width="1" />
        <path d="M34.5 14.5A6.5 6.5 0 1 0 36 20" fill="none" stroke="#e2f1ff" stroke-width="1.8" stroke-linecap="round" />
        <polyline points="32,11.5 35.5,14.5 32,17" fill="none" stroke="#e2f1ff" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" />
      </svg>`;
  }

  const W = 60, H = 36, pad = 2, gap = 2;
  let rects = "";
  for (const z of layout.zones) {
    const x = pad + z.x * (W - pad * 2) + (z.x > 0 ? gap / 2 : 0);
    const y = pad + z.y * (H - pad * 2) + (z.y > 0 ? gap / 2 : 0);
    const w = z.w * (W - pad * 2) - (z.w < 0.99 ? gap / 2 : 0);
    const h = z.h * (H - pad * 2) - (z.h < 0.99 ? gap / 2 : 0);
    const fill = z.is_pip ? "rgba(168, 85, 247, 0.55)" : "rgba(148, 163, 184, 0.34)";
    const stroke = z.is_pip ? "#c084fc" : "rgba(15, 23, 42, 0.85)";
    rects += `<rect x="${x.toFixed(1)}" y="${y.toFixed(1)}" width="${Math.max(4, w).toFixed(1)}" height="${Math.max(4, h).toFixed(1)}" rx="1.2" fill="${fill}" stroke="${stroke}" stroke-width="1.2" />`;
  }
  return `<svg viewBox="0 0 ${W} ${H}">${rects}</svg>`;
}

function getActiveSplitId(mon) {
  if (!mon || !appState.config) return "full";
  return appState.config.active_splits?.[mon.geometry.id] || "full";
}

function renderSplitTab() {
  const mon = currentMonitor();
  const activeId = getActiveSplitId(mon);
  const buckets = {
    full: document.getElementById("split-group-full"),
    "2": document.getElementById("split-group-2"),
    "3": document.getElementById("split-group-3"),
    "4": document.getElementById("split-group-4"),
    "6_8": document.getElementById("split-group-6_8"),
    pip: document.getElementById("split-group-pip"),
  };
  Object.values(buckets).forEach((el) => { if (el) el.innerHTML = ""; });

  for (const layout of appState.layouts) {
    const container = buckets[layout.category];
    if (!container) continue;
    const btn = document.createElement("button");
    btn.className = "split-preset-btn";
    if (layout.id === activeId) btn.classList.add("active");
    btn.title = layout.name;
    btn.innerHTML = buildLayoutIconSvg(layout);
    btn.addEventListener("click", async () => {
      if (!mon) return;
      try {
        const count = await invoke("apply_split_layout", {
          monitorId: mon.geometry.id,
          layoutId: layout.id,
        });
        if (!appState.config.active_splits) appState.config.active_splits = {};
        appState.config.active_splits[mon.geometry.id] = layout.id;
        renderSplitTab();
        showToast(
          count > 0
            ? `${layout.name} active — arranged ${count} window(s)`
            : `${layout.name} active — drag any window to snap into zones`
        );
      } catch (err) {
        showToast(`Split failed: ${err}`);
      }
    });
    container.appendChild(btn);
  }

  renderSplitPreview(mon, activeId);
}

function renderSplitPreview(mon, activeId) {
  const screen = document.getElementById("split-preview-screen");
  const assignBox = document.getElementById("split-zone-assign");
  screen.innerHTML = "";
  const layout = appState.layouts.find((l) => l.id === activeId) || appState.layouts[0];
  if (!layout) return;

  layout.zones.forEach((z, idx) => {
    const div = document.createElement("div");
    div.className = "preview-zone-box" + (z.is_pip ? " is-pip" : "");
    div.style.left = `${z.x * 100}%`;
    div.style.top = `${z.y * 100}%`;
    div.style.width = `${z.w * 100}%`;
    div.style.height = `${z.h * 100}%`;
    div.textContent = z.is_pip ? "PIP" : String(idx + 1);
    div.title = `Click to snap an open window into Zone ${idx + 1}`;
    div.addEventListener("click", async () => {
      if (!mon) return;
      const wins = await invoke("list_windows", { includeThumbnails: false }).catch(() => []);
      assignBox.innerHTML = "";
      if (!wins.length) {
        assignBox.innerHTML = `<span class="zone-hint">No open windows found to snap.</span>`;
        return;
      }
      const sel = document.createElement("select");
      sel.className = "posea-select";
      sel.style.padding = "6px 28px 6px 8px";
      sel.style.fontSize = "11.5px";
      const placeholder = document.createElement("option");
      placeholder.textContent = `Snap window → Zone ${idx + 1}...`;
      placeholder.value = "";
      sel.appendChild(placeholder);
      for (const w of wins) {
        const o = document.createElement("option");
        o.value = String(w.hwnd);
        o.textContent = `${w.title.slice(0, 34)} (${w.exe_name})`;
        sel.appendChild(o);
      }
      sel.addEventListener("change", async () => {
        if (!sel.value) return;
        try {
          await invoke("snap_window_zone", {
            monitorId: mon.geometry.id,
            layoutId: layout.id,
            zoneIndex: idx,
            hwnd: Number(sel.value),
            activate: true,
          });
          showToast(`Snapped window to Zone ${idx + 1}`);
        } catch (err) {
          showToast(`Snap failed: ${err}`);
        }
      });
      assignBox.appendChild(sel);
    });
    screen.appendChild(div);
  });
}

function renderAllForCurrentMonitor() {
  renderMonitorDock();
  const mon = currentMonitor();
  const hdrBadge = document.getElementById("hdr-badge");
  if (hdrBadge) {
    hdrBadge.classList.toggle("hidden", !mon?.geometry?.hdr_enabled);
  }
  if (!mon) return;
  renderScreenSettings(mon);
  renderExtraDdc(mon);
  renderSplitTab();
}

function updateFiveNineBtn() {
  const btn = document.getElementById("btn-5-9");
  btn.classList.toggle("active", appState.fiveNineActive);
}

// Orientation safe revert countdown
function startOrientationRevertCountdown(monitorId, prevDegrees) {
  clearInterval(appState.revertTimerId);
  appState.revertPrevDeg = { monitorId, prevDegrees };
  let remaining = 15;
  const banner = document.getElementById("revert-banner");
  const timerEl = document.getElementById("revert-timer");
  timerEl.textContent = String(remaining);
  banner.classList.remove("hidden");

  appState.revertTimerId = setInterval(async () => {
    remaining -= 1;
    timerEl.textContent = String(remaining);
    if (remaining <= 0) {
      clearInterval(appState.revertTimerId);
      banner.classList.add("hidden");
      await revertOrientationNow();
    }
  }, 1000);
}

async function revertOrientationNow() {
  clearInterval(appState.revertTimerId);
  document.getElementById("revert-banner").classList.add("hidden");
  if (!appState.revertPrevDeg) return;
  const { monitorId, prevDegrees } = appState.revertPrevDeg;
  appState.revertPrevDeg = null;
  try {
    await invoke("set_orientation", { monitorId, degrees: prevDegrees });
    await reloadMonitors();
    showToast(`Orientation reverted to ${prevDegrees}°`);
  } catch (err) {
    showToast(`Revert failed: ${err}`);
  }
}

async function reloadMonitors(showSpin = false) {
  const refBtn = document.getElementById("btn-refresh");
  if (showSpin) refBtn.classList.add("spinning");
  try {
    const monitors = await invoke("get_monitors");
    appState.monitors = monitors;
    if (
      !appState.selectedMonitorId ||
      !monitors.some((m) => m.geometry.id === appState.selectedMonitorId)
    ) {
      const cfgSel = appState.config?.selected_monitor_id;
      appState.selectedMonitorId =
        (cfgSel && monitors.some((m) => m.geometry.id === cfgSel) && cfgSel) ||
        monitors[0]?.geometry.id ||
        null;
    }
    renderAllForCurrentMonitor();
  } catch (err) {
    showToast(`Monitor probe failed: ${err}`);
  } finally {
    if (showSpin) refBtn.classList.remove("spinning");
  }
}

// Application Position Modal Logic
async function openAppPositionModal() {
  const modal = document.getElementById("modal-app-pos");
  modal.classList.remove("hidden");

  const runningSel = document.getElementById("ap-running-pick");
  const wins = await invoke("list_windows", { includeThumbnails: false }).catch(() => []);
  runningSel.innerHTML = `<option value="">-- Select open window --</option>`;
  for (const w of wins) {
    const o = document.createElement("option");
    o.value = JSON.stringify({ name: w.exe_name.replace(/\.exe$/i, ""), exe: w.exe_path });
    o.textContent = `${w.title.slice(0, 38)} (${w.exe_name})`;
    runningSel.appendChild(o);
  }

  const layoutSel = document.getElementById("ap-layout");
  layoutSel.innerHTML = "";
  for (const l of appState.layouts) {
    const o = document.createElement("option");
    o.value = l.id;
    o.textContent = l.name;
    if (l.id === getActiveSplitId(currentMonitor())) o.selected = true;
    layoutSel.appendChild(o);
  }
  updateApZoneOptions();
  renderAppPositionRules();
}

function updateApZoneOptions() {
  const lid = document.getElementById("ap-layout").value;
  const layout = appState.layouts.find((l) => l.id === lid);
  const zSel = document.getElementById("ap-zone");
  zSel.innerHTML = "";
  const count = layout ? layout.zones.length : 1;
  for (let i = 0; i < count; i++) {
    const o = document.createElement("option");
    o.value = String(i);
    o.textContent = layout?.zones[i]?.is_pip ? `Zone ${i + 1} (PIP)` : `Zone ${i + 1}`;
    zSel.appendChild(o);
  }
}

function renderAppPositionRules() {
  const list = document.getElementById("ap-rules-list");
  const rules = appState.config?.app_positions || [];
  if (!rules.length) {
    list.innerHTML = `<div class="zone-hint" style="padding:10px 0;">No saved application positions yet. Pick a running app above and click Save Rule.</div>`;
    return;
  }
  list.innerHTML = "";
  for (const r of rules) {
    const layoutName = appState.layouts.find((l) => l.id === r.layout_id)?.name || r.layout_id;
    const row = document.createElement("div");
    row.className = "ap-rule-item";
    row.innerHTML = `
      <div>
        <div><strong>${escapeHtml(r.app_name)}</strong> &rarr; ${escapeHtml(layoutName)} · Zone ${r.zone_index + 1}</div>
        <div class="ap-rule-meta">${escapeHtml(r.exe_path || "(match by name)")} ${r.auto_launch ? "· Auto-Launch" : ""}</div>
      </div>
      <button class="btn-danger-sm">Delete</button>
    `;
    row.querySelector("button").addEventListener("click", async () => {
      appState.config.app_positions = await invoke("delete_app_position", { ruleId: r.id });
      renderAppPositionRules();
      showToast(`Removed rule for ${r.app_name}`);
    });
    list.appendChild(row);
  }
}

// Settings & VCP Diagnostics Modal
async function openPrefsModal() {
  const modal = document.getElementById("modal-prefs");
  modal.classList.remove("hidden");

  if (appState.config) {
    document.getElementById("pref-min-tray").checked = !!appState.config.minimize_to_tray;
    document.getElementById("pref-startup").checked = !!appState.config.launch_on_startup;
    document.getElementById("pref-auto-arrange").checked = !!appState.config.auto_arrange_on_split;
    document.getElementById("pref-drag-snap").checked = appState.config.drag_snap_enabled !== false;
    document.getElementById("pref-shift-snap").checked = !!appState.config.shift_drag_snap;
  }

  renderDiagnosticsMeta();
  renderModeOverridesForm();
}

function renderDiagnosticsMeta() {
  const mon = currentMonitor();
  const meta = document.getElementById("diag-meta");
  const caps = document.getElementById("diag-caps-raw");
  if (!mon) return;
  meta.innerHTML = `
    <span class="diag-chip">Model: <strong>${escapeHtml(mon.geometry.friendly_name)}</strong></span>
    <span class="diag-chip">EDID: ${escapeHtml(mon.geometry.manufacturer)}${escapeHtml(mon.geometry.product_code)}</span>
    <span class="diag-chip">Panel: ${mon.geometry.width}×${mon.geometry.height} @ ${mon.geometry.refresh_rate}Hz</span>
    <span class="diag-chip">Firmware Token: ${escapeHtml(mon.model_hint || "N/A")}</span>
    <span class="diag-chip">MCCS: ${escapeHtml(mon.mccs_version || "N/A")}</span>
  `;
  caps.textContent = mon.capabilities_raw || "(Capabilities string unavailable)";
}

async function loadVcpDiagnosticsTable() {
  const mon = currentMonitor();
  if (!mon) return;
  const tbody = document.getElementById("diag-tbody");
  tbody.innerHTML = `<tr><td colspan="4">Reading DDC/CI registers...</td></tr>`;
  try {
    const rows = await invoke("get_vcp_diagnostics", { monitorId: mon.geometry.id });
    tbody.innerHTML = "";
    for (const r of rows) {
      const tr = document.createElement("tr");
      tr.innerHTML = `
        <td><code>${r.code_hex}</code></td>
        <td>${escapeHtml(r.name)}</td>
        <td>${r.current !== null && r.current !== undefined ? `${r.current} (0x${r.current.toString(16).toUpperCase()})` : "—"}</td>
        <td>${r.max !== null && r.max !== undefined ? r.max : "—"}</td>
      `;
      tbody.appendChild(tr);
    }
  } catch (err) {
    tbody.innerHTML = `<tr><td colspan="4">Error: ${escapeHtml(String(err))}</td></tr>`;
  }
}

function renderModeOverridesForm() {
  const mon = currentMonitor();
  const container = document.getElementById("diag-mode-overrides");
  container.innerHTML = "";
  if (!mon) return;
  for (const preset of mon.picture_modes || []) {
    const row = document.createElement("div");
    row.className = "mode-override-row";
    row.innerHTML = `
      <span>${escapeHtml(preset.label)}</span>
      <input type="number" class="posea-input-xs mode-ov-input" data-mode-id="${preset.id}" value="${preset.vcp_value}" min="0" max="255" />
    `;
    container.appendChild(row);
  }
}

function escapeHtml(str) {
  return String(str ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function wireEvents() {
  // Top navigation tabs
  document.querySelectorAll(".nav-tab").forEach((tabBtn) => {
    tabBtn.addEventListener("click", () => {
      const target = tabBtn.dataset.tab;
      document.querySelectorAll(".nav-tab").forEach((b) => b.classList.remove("active"));
      document.querySelectorAll(".tab-panel").forEach((p) => p.classList.remove("active"));
      tabBtn.classList.add("active");
      document.getElementById(`panel-${target}`).classList.add("active");
    });
  });

  // Window controls
  document.getElementById("btn-minimize").addEventListener("click", (e) => {
    e.stopPropagation();
    invoke("window_minimize").catch((err) => showToast(`Minimize failed: ${err}`));
  });
  document.getElementById("btn-close").addEventListener("click", (e) => {
    e.stopPropagation();
    invoke("window_close_action").catch((err) => showToast(`Close failed: ${err}`));
  });

  // Header utility actions
  document.getElementById("btn-identify").addEventListener("click", async () => {
    const mon = currentMonitor();
    if (!mon) return;
    await invoke("flash_monitor_identify", { monitorId: mon.geometry.id }).catch(() => {});
  });

  document.getElementById("btn-5-9").addEventListener("click", async () => {
    const mon = currentMonitor();
    try {
      const res = await invoke("toggle_five_nine", {
        monitorId: mon ? mon.geometry.id : null,
      });
      appState.fiveNineActive = res.active;
      updateFiveNineBtn();
    } catch (err) {
      showToast(`5:9 mode error: ${err}`);
    }
  });

  document.getElementById("btn-refresh").addEventListener("click", () => reloadMonitors(true));
  document.getElementById("btn-help").addEventListener("click", () => {
    document.getElementById("modal-help").classList.remove("hidden");
  });
  document.getElementById("btn-prefs").addEventListener("click", openPrefsModal);

  // Modal close buttons
  document.querySelectorAll(".modal-close").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (btn.dataset.close) {
        document.getElementById(btn.dataset.close)?.classList.add("hidden");
      }
    });
  });

  // Modal inner tabs (Settings / VCP Diagnostics)
  document.querySelectorAll(".modal-tab").forEach((t) => {
    t.addEventListener("click", () => {
      document.querySelectorAll(".modal-tab").forEach((x) => x.classList.remove("active"));
      document.querySelectorAll(".mtab-pane").forEach((x) => x.classList.remove("active"));
      t.classList.add("active");
      document.getElementById(`mtab-${t.dataset.mtab}`).classList.add("active");
      if (t.dataset.mtab === "vcp") {
        loadVcpDiagnosticsTable();
      }
    });
  });

  // Sliders — Screen Settings
  const bindSlider = (sliderId, fillId, caretId, valId, vcpCode, stateField) => {
    const el = document.getElementById(sliderId);
    el.addEventListener("input", () => {
      const v = Number(el.value);
      const max = Number(el.max) || 100;
      updateSliderVisual(sliderId, fillId, caretId, valId, v, max);
      const mon = currentMonitor();
      if (mon && stateField) {
        mon[stateField] = { code: vcpCode, current: v, max };
      }
      debouncedSetVcp(vcpCode, v, 65);
    });
  };

  bindSlider("slider-brightness", "fill-brightness", "caret-brightness", "val-brightness", VCP.BRIGHTNESS, "brightness");
  bindSlider("slider-contrast", "fill-contrast", "caret-contrast", "val-contrast", VCP.CONTRAST, "contrast");
  bindSlider("slider-black-stab", "fill-black-stab", "caret-black-stab", "val-black-stab", VCP.BLACK_STABILIZER, "black_stabilizer");
  bindSlider("slider-volume", "fill-volume", "caret-volume", "val-volume", VCP.VOLUME, "volume");

  // Real-time GPU LUT RGB sliders (works reliably even on LG panels that ignore DDC 0x16/18/1A)
  let rgbTimer = null;
  const applyRgbFromSliders = () => {
    const mon = currentMonitor();
    if (!mon) return;
    const r = Number(document.getElementById("slider-red").value);
    const g = Number(document.getElementById("slider-green").value);
    const b = Number(document.getElementById("slider-blue").value);
    updateSliderVisual("slider-red", "fill-red", null, "val-red", r, 100);
    updateSliderVisual("slider-green", "fill-green", null, "val-green", g, 100);
    updateSliderVisual("slider-blue", "fill-blue", null, "val-blue", b, 100);
    if (appState.config) {
      if (!appState.config.rgb_gains) appState.config.rgb_gains = {};
      appState.config.rgb_gains[mon.geometry.id] = [r, g, b];
    }
    renderGpuColorTempSelect([r, g, b]);
    clearTimeout(rgbTimer);
    rgbTimer = setTimeout(async () => {
      try {
        await invoke("set_rgb_gain", { monitorId: mon.geometry.id, red: r, green: g, blue: b });
      } catch (err) {
        showToast(`RGB update failed: ${err}`);
      }
    }, 16);
  };
  document.getElementById("slider-red").addEventListener("input", applyRgbFromSliders);
  document.getElementById("slider-green").addEventListener("input", applyRgbFromSliders);
  document.getElementById("slider-blue").addEventListener("input", applyRgbFromSliders);

  // Dropdowns — Screen Settings & Extra DDC
  const bindSelect = (selectId, vcpCode, stateField, friendlyName) => {
    const el = document.getElementById(selectId);
    el.addEventListener("change", async () => {
      const mon = currentMonitor();
      if (!mon) return;
      const val = Number(el.value);
      try {
        await invoke("set_vcp", { monitorId: mon.geometry.id, code: vcpCode, value: val });
        if (stateField) mon[stateField] = { code: vcpCode, current: val, max: 255 };
        showToast(`${friendlyName} → ${el.options[el.selectedIndex]?.text || val}`);
      } catch (err) {
        showToast(`Failed updating ${friendlyName}: ${err}`);
      }
    });
  };

  bindSelect("select-response-time", VCP.RESPONSE_TIME, "response_time", "Response Time");
  bindSelect("select-aspect", VCP.ASPECT_RATIO, "aspect_ratio", "Aspect Ratio");
  bindSelect("select-energy", VCP.ENERGY_SAVING, "energy_saving", "Smart Energy Saving");

  // Guarded Adaptive-Sync / VRR (briefly resets HDMI/DP link)
  document.getElementById("select-adaptive-sync").addEventListener("change", async (e) => {
    const mon = currentMonitor();
    if (!mon) return;
    const el = e.target;
    const prevVal = mon.adaptive_sync?.current ?? 0;
    const nextVal = Number(el.value);
    const nextLabel = el.options[el.selectedIndex]?.text || String(nextVal);
    const ok = await showConfirmModal(
      "Change Adaptive-Sync / VRR?",
      `Switching Adaptive-Sync to "${nextLabel}" will briefly renegotiate the HDMI/DisplayPort link (1–3 second blackout). Continue?`,
      `Set ${nextLabel}`
    );
    if (!ok) {
      el.value = String(prevVal);
      return;
    }
    try {
      await invoke("set_vcp", { monitorId: mon.geometry.id, code: VCP.ADAPTIVE_SYNC, value: nextVal });
      mon.adaptive_sync = { code: VCP.ADAPTIVE_SYNC, current: nextVal, max: 3 };
      showToast(`Adaptive-Sync / VRR → ${nextLabel}`);
    } catch (err) {
      el.value = String(prevVal);
      showToast(`Adaptive-Sync failed: ${err}`);
    }
  });

  // Safe GPU Color Temperature presets (never touches buggy LG VCP 0x14)
  document.getElementById("select-color-temp").addEventListener("change", async (e) => {
    const mon = currentMonitor();
    if (!mon) return;
    const preset = GPU_COLOR_TEMP_PRESETS.find((p) => p.id === e.target.value);
    if (!preset || !preset.rgb) return;
    const [r, g, b] = preset.rgb;
    try {
      await invoke("set_rgb_gain", { monitorId: mon.geometry.id, red: r, green: g, blue: b });
      if (appState.config) {
        if (!appState.config.rgb_gains) appState.config.rgb_gains = {};
        appState.config.rgb_gains[mon.geometry.id] = [r, g, b];
      }
      updateSliderVisual("slider-red", "fill-red", null, "val-red", r, 100);
      updateSliderVisual("slider-green", "fill-green", null, "val-green", g, 100);
      updateSliderVisual("slider-blue", "fill-blue", null, "val-blue", b, 100);
      showToast(`Color Temp → ${preset.label}`);
    } catch (err) {
      showToast(`Color Temp failed: ${err}`);
    }
  });

  // Confirm modal buttons
  document.getElementById("btn-confirm-ok").addEventListener("click", () => finishConfirmModal(true));
  document.getElementById("btn-confirm-cancel").addEventListener("click", () => finishConfirmModal(false));
  document.getElementById("btn-confirm-x").addEventListener("click", () => finishConfirmModal(false));

  // Orientation buttons
  document.querySelectorAll("#orientation-bar .orient-btn").forEach((btn) => {
    btn.addEventListener("click", async () => {
      const mon = currentMonitor();
      if (!mon) return;
      const deg = Number(btn.dataset.deg);
      if (deg === mon.geometry.orientation) return;
      try {
        const prev = await invoke("set_orientation", {
          monitorId: mon.geometry.id,
          degrees: deg,
        });
        mon.geometry.orientation = deg;
        renderScreenSettings(mon);
        startOrientationRevertCountdown(mon.geometry.id, prev);
      } catch (err) {
        showToast(`Orientation change failed: ${err}`);
      }
    });
  });

  document.getElementById("btn-keep-orient").addEventListener("click", () => {
    clearInterval(appState.revertTimerId);
    appState.revertPrevDeg = null;
    document.getElementById("revert-banner").classList.add("hidden");
    showToast("Display orientation saved");
  });
  document.getElementById("btn-revert-orient").addEventListener("click", revertOrientationNow);

  // Mute toggle
  document.getElementById("btn-mute").addEventListener("click", async () => {
    const mon = currentMonitor();
    if (!mon) return;
    const currentlyMuted = mon.mute?.current === 1;
    const nextVal = currentlyMuted ? 2 : 1; // MCCS 0x8D: 1 = mute, 2 = unmute
    try {
      await invoke("set_vcp", { monitorId: mon.geometry.id, code: VCP.MUTE, value: nextVal });
      mon.mute = { code: VCP.MUTE, current: nextVal, max: 2 };
      renderExtraDdc(mon);
      showToast(nextVal === 1 ? "Monitor Audio Muted" : "Monitor Audio Unmuted");
    } catch (err) {
      showToast(`Mute toggle failed: ${err}`);
    }
  });

  // Reset RGB
  document.getElementById("btn-reset-rgb").addEventListener("click", async () => {
    const mon = currentMonitor();
    if (!mon) return;
    try {
      await invoke("set_rgb_gain", { monitorId: mon.geometry.id, red: 50, green: 50, blue: 50 });
      if (appState.config) {
        if (!appState.config.rgb_gains) appState.config.rgb_gains = {};
        appState.config.rgb_gains[mon.geometry.id] = [50, 50, 50];
      }
      renderExtraDdc(mon);
      showToast("RGB Gains reset to 50 / 50 / 50");
    } catch (err) {
      showToast(`RGB reset failed: ${err}`);
    }
  });

  // Monitor Standby (guarded)
  document.getElementById("btn-standby").addEventListener("click", async () => {
    const mon = currentMonitor();
    if (!mon) return;
    const ok = await showConfirmModal(
      "Put Monitor in Standby?",
      `Turn off display "${mon.geometry.friendly_name}" now? Move your mouse or press the monitor power button to wake it.`,
      "Enter Standby"
    );
    if (!ok) return;
    try {
      await invoke("set_vcp", { monitorId: mon.geometry.id, code: VCP.POWER_MODE, value: 4 });
    } catch (err) {
      showToast(`Standby failed: ${err}`);
    }
  });

  // Screen Split buttons
  document.getElementById("btn-auto-arrange").addEventListener("click", async () => {
    const mon = currentMonitor();
    if (!mon) return;
    const lid = getActiveSplitId(mon);
    try {
      const count = await invoke("auto_arrange_windows", {
        monitorId: mon.geometry.id,
        layoutId: lid,
      });
      showToast(`Arranged ${count} windows across ${lid}`);
    } catch (err) {
      showToast(`Auto-arrange failed: ${err}`);
    }
  });

  document.getElementById("btn-app-position").addEventListener("click", openAppPositionModal);
  document.getElementById("ap-layout").addEventListener("change", updateApZoneOptions);
  document.getElementById("ap-running-pick").addEventListener("change", (e) => {
    if (!e.target.value) return;
    const parsed = JSON.parse(e.target.value);
    document.getElementById("ap-name").value = parsed.name;
    document.getElementById("ap-exe").value = parsed.exe;
  });

  document.getElementById("btn-ap-add").addEventListener("click", async () => {
    const mon = currentMonitor();
    if (!mon) return;
    const name = document.getElementById("ap-name").value.trim();
    const exe = document.getElementById("ap-exe").value.trim();
    if (!name && !exe) {
      showToast("Select or enter an application first");
      return;
    }
    const rule = {
      id: `rule_${Date.now()}`,
      app_name: name || exe.split(/[\\/]/).pop(),
      exe_path: exe,
      monitor_id: mon.geometry.id,
      layout_id: document.getElementById("ap-layout").value,
      zone_index: Number(document.getElementById("ap-zone").value),
      auto_launch: document.getElementById("ap-autolaunch").checked,
    };
    try {
      appState.config.app_positions = await invoke("save_app_position", { rule });
      renderAppPositionRules();
      showToast(`Saved position rule for ${rule.app_name}`);
    } catch (err) {
      showToast(`Save failed: ${err}`);
    }
  });

  document.getElementById("btn-ap-apply-now").addEventListener("click", async () => {
    try {
      const count = await invoke("apply_saved_app_positions", { allowLaunch: true });
      showToast(`Applied positions to ${count} application(s)`);
    } catch (err) {
      showToast(`Apply failed: ${err}`);
    }
  });

  // Preferences save & Quit
  document.getElementById("btn-save-prefs").addEventListener("click", async () => {
    if (!appState.config) return;
    const updated = {
      ...appState.config,
      minimize_to_tray: document.getElementById("pref-min-tray").checked,
      launch_on_startup: document.getElementById("pref-startup").checked,
      auto_arrange_on_split: document.getElementById("pref-auto-arrange").checked,
      drag_snap_enabled: document.getElementById("pref-drag-snap").checked,
      shift_drag_snap: document.getElementById("pref-shift-snap").checked,
    };
    try {
      appState.config = await invoke("update_config", { newConfig: updated });
      document.getElementById("modal-prefs").classList.add("hidden");
      showToast("Settings saved");
    } catch (err) {
      showToast(`Failed saving settings: ${err}`);
    }
  });

  document.getElementById("btn-quit-app").addEventListener("click", () => invoke("app_exit"));

  // VCP Diagnostics tools
  document.getElementById("btn-diag-refresh").addEventListener("click", loadVcpDiagnosticsTable);
  document.getElementById("btn-detect-mode").addEventListener("click", async () => {
    const mon = currentMonitor();
    if (!mon) return;
    try {
      const reading = await invoke("read_vcp_code", {
        monitorId: mon.geometry.id,
        code: VCP.PICTURE_MODE,
      });
      showToast(`Live VCP 0x15 = ${reading.current} (0x${reading.current.toString(16).toUpperCase()})`, 4500);
    } catch (err) {
      showToast(`Read 0x15 failed: ${err}`);
    }
  });

  document.getElementById("btn-raw-vcp-send").addEventListener("click", async () => {
    const mon = currentMonitor();
    if (!mon) return;
    const rawCode = document.getElementById("raw-vcp-code").value.trim();
    const code = rawCode.startsWith("0x") ? parseInt(rawCode, 16) : parseInt(rawCode, 10);
    const value = Number(document.getElementById("raw-vcp-val").value);
    if (Number.isNaN(code) || Number.isNaN(value)) {
      showToast("Invalid VCP code or value");
      return;
    }
    try {
      await invoke("set_vcp", { monitorId: mon.geometry.id, code, value });
      showToast(`Wrote VCP 0x${code.toString(16).toUpperCase()} = ${value}`);
      loadVcpDiagnosticsTable();
    } catch (err) {
      showToast(`Write failed: ${err}`);
    }
  });

  document.getElementById("btn-save-mode-map").addEventListener("click", async () => {
    if (!appState.config) return;
    const overrides = { ...(appState.config.picture_mode_overrides || {}) };
    document.querySelectorAll(".mode-ov-input").forEach((inp) => {
      overrides[inp.dataset.modeId] = Number(inp.value);
    });
    const updated = { ...appState.config, picture_mode_overrides: overrides };
    try {
      appState.config = await invoke("update_config", { newConfig: updated });
      await reloadMonitors();
      showToast("Picture Mode VCP mapping saved");
    } catch (err) {
      showToast(`Save mapping failed: ${err}`);
    }
  });
}

async function init() {
  wireEvents();

  // Listen to backend/tray events
  await listen("five-nine-changed", (ev) => {
    appState.fiveNineActive = !!ev.payload?.active;
    updateFiveNineBtn();
  });
  await listen("tray-monitor-selected", (ev) => {
    appState.selectedMonitorId = ev.payload;
    renderAllForCurrentMonitor();
  });
  await listen("tray-orientation-changed", () => reloadMonitors());
  await listen("tray-split-changed", (ev) => {
    if (appState.config && ev.payload) {
      if (!appState.config.active_splits) appState.config.active_splits = {};
      appState.config.active_splits[ev.payload.monitor_id] = ev.payload.layout_id;
      renderSplitTab();
    }
  });

  const [cfg, layouts, fnStatus] = await Promise.all([
    invoke("get_config"),
    invoke("get_split_layouts"),
    invoke("get_five_nine_status"),
  ]);

  appState.config = cfg;
  appState.layouts = layouts;
  appState.fiveNineActive = !!fnStatus?.active;
  updateFiveNineBtn();

  await reloadMonitors(true);
}

window.addEventListener("DOMContentLoaded", init);
