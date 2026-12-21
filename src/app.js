const { invoke: tauriInvoke } = window.__TAURI__.core;

async function invoke(command, args) {
  const started = performance.now();
  try {
    return await tauriInvoke(command, args);
  } finally {
    // Preview timings are sampled separately to avoid an extra IPC per frame.
    if (command !== "capture_preview_frame" && command !== "frontend_diagnostic") {
      tauriInvoke("frontend_command_timing", {
        command, durationMs: performance.now() - started
      }).catch(() => {});
    }
  }
}

window.addEventListener("error", () => diagnostic("js_error"));
window.addEventListener("unhandledrejection", () => diagnostic("js_error"));
const { listen } = window.__TAURI__.event;

let connected = false;
let configChoices = { iso: null, shutterspeed: null, aperture: null };
let liveViewActive = false;
let liveViewTimer = null;
let liveViewGeneration = 0;
let lastPreviewDiagnostic = 0;
let frameWindowStart = 0;
let presentedFrames = 0;

function diagnostic(event, duration = 0) {
  // Diagnostic delivery must never interrupt camera operations.
  tauriInvoke("frontend_diagnostic", { event, durationMs: duration }).catch(() => {});
}
let activeRun = null; // 'sequence' | 'interval' | null
let shotsData = [];
let appConfig = { manual_save_dir: null, sequence_save_dir: null, interval_save_dir: null, saved_sequences: [] };

let lastAdvancedConfig = null;

// --- Éléments DOM ---
const statusDot = document.getElementById("status-dot");
const statusText = document.getElementById("status-text");
const btnConnect = document.getElementById("btn-connect");
const btnDisconnect = document.getElementById("btn-disconnect");
const globalMessage = document.getElementById("global-message");

const selIso = document.getElementById("sel-iso");
const selShutter = document.getElementById("sel-shutterspeed");
const selAperture = document.getElementById("sel-aperture");
const manualBulbWrap = document.getElementById("manual-bulb-wrap");
const manualBulbSecs = document.getElementById("manual-bulb-secs");
const btnRefreshConfig = document.getElementById("btn-refresh-config");
const btnPopupFlash = document.getElementById("btn-popup-flash");
const advancedSettingsBody = document.getElementById("advanced-settings-body");
const langSelect = document.getElementById("lang-select");

const inputSaveDir = document.getElementById("input-save-dir");
const btnPickSaveDir = document.getElementById("btn-pick-save-dir");
const btnCaptureSingle = document.getElementById("btn-capture-single");
const btnBulbCancel = document.getElementById("btn-bulb-cancel");
const manualCaptureLog = document.getElementById("manual-capture-log");

let liveviewImg = document.getElementById("liveview-img");
let liveviewBack = document.getElementById("liveview-img-next");
const liveviewPlaceholder = document.getElementById("liveview-placeholder");
const btnLiveStart = document.getElementById("btn-liveview-start");
const btnLiveStop = document.getElementById("btn-liveview-stop");
const btnLiveAf = document.getElementById("btn-liveview-af");
const btnLiveShoot = document.getElementById("btn-liveview-shoot");
const liveviewStatus = document.getElementById("liveview-status");

const shotsTbody = document.getElementById("shots-tbody");
const btnAddShot = document.getElementById("btn-add-shot");
const seqSaveDir = document.getElementById("seq-save-dir");
const btnPickSeqDir = document.getElementById("btn-pick-seq-dir");
const btnSeqStart = document.getElementById("btn-seq-start");
const btnSeqStop = document.getElementById("btn-seq-stop");
const seqProgress = document.getElementById("seq-progress");
const seqSavedSelect = document.getElementById("seq-saved-select");
const btnSeqLoad = document.getElementById("btn-seq-load");
const btnSeqDelete = document.getElementById("btn-seq-delete");
const seqName = document.getElementById("seq-name");
const btnSeqSave = document.getElementById("btn-seq-save");

const intInterval = document.getElementById("int-interval");
const intMode = document.getElementById("int-mode");
const intCountWrap = document.getElementById("int-count-wrap");
const intCount = document.getElementById("int-count");
const intDurationWrap = document.getElementById("int-duration-wrap");
const intDuration = document.getElementById("int-duration");
const intIso = document.getElementById("int-iso");
const intShutter = document.getElementById("int-shutterspeed");
const intAperture = document.getElementById("int-aperture");
const intBulbWrap = document.getElementById("int-bulb-wrap");
const intBulbSecs = document.getElementById("int-bulb-secs");
const intSaveDir = document.getElementById("int-save-dir");
const btnPickIntDir = document.getElementById("btn-pick-int-dir");
const btnIntStart = document.getElementById("btn-int-start");
const btnIntStop = document.getElementById("btn-int-stop");
const intProgress = document.getElementById("int-progress");

// --- Utilitaires ---

function escapeHtml(str) {
  const div = document.createElement("div");
  div.textContent = str ?? "";
  return div.innerHTML;
}

function setMessage(text, isError) {
  globalMessage.textContent = text;
  globalMessage.style.color = isError ? "var(--danger)" : "var(--text-dim)";
}

async function pickDirectory(targetInput, onPicked) {
  try {
    const dialog = window.__TAURI__.dialog;
    const selected = await dialog.open({ directory: true, multiple: false });
    if (selected) {
      targetInput.value = Array.isArray(selected) ? selected[0] : selected;
      if (onPicked) onPicked(targetInput.value);
    }
  } catch (e) {
    setMessage(t("msg_dialog_unavailable", { error: e }), true);
  }
}

// --- Configuration persistante ---

async function persistConfig() {
  try {
    await invoke("save_config", { config: appConfig });
  } catch (e) {
    setMessage(t("config_save_error", { error: e }), true);
  }
}

function renderSavedSequencesSelect() {
  const previous = seqSavedSelect.value;
  seqSavedSelect.innerHTML = "";
  const newOpt = document.createElement("option");
  newOpt.value = "";
  newOpt.textContent = t("select_new_sequence");
  seqSavedSelect.appendChild(newOpt);
  for (const seq of appConfig.saved_sequences) {
    const opt = document.createElement("option");
    opt.value = seq.name;
    opt.textContent = seq.name;
    seqSavedSelect.appendChild(opt);
  }
  if (appConfig.saved_sequences.some((s) => s.name === previous)) {
    seqSavedSelect.value = previous;
  }
}

async function loadAppConfig() {
  try {
    appConfig = await invoke("load_config");
    appConfig.saved_sequences = appConfig.saved_sequences || [];
    if (appConfig.manual_save_dir) inputSaveDir.value = appConfig.manual_save_dir;
    if (appConfig.sequence_save_dir) seqSaveDir.value = appConfig.sequence_save_dir;
    if (appConfig.interval_save_dir) intSaveDir.value = appConfig.interval_save_dir;
    renderSavedSequencesSelect();
  } catch (e) {
    setMessage(t("config_load_error", { error: e }), true);
  }
}

function fillSelect(selectEl, choice, withUnchanged) {
  if (!selectEl) return;
  const previous = selectEl.value;
  selectEl.innerHTML = "";
  if (withUnchanged) {
    const opt = document.createElement("option");
    opt.value = "";
    opt.textContent = t("option_unchanged");
    selectEl.appendChild(opt);
  }
  if (choice) {
    for (const c of choice.choices) {
      const opt = document.createElement("option");
      opt.value = c;
      opt.textContent = c;
      selectEl.appendChild(opt);
    }
    if (!withUnchanged) {
      selectEl.value = choice.current;
    } else if (previous && choice.choices.includes(previous)) {
      selectEl.value = previous;
    }
  }
  selectEl.disabled = !choice;
}

function refreshAllSelects() {
  fillSelect(selIso, configChoices.iso, false);
  fillSelect(selShutter, configChoices.shutterspeed, false);
  fillSelect(selAperture, configChoices.aperture, false);
  fillSelect(intIso, configChoices.iso, true);
  fillSelect(intShutter, configChoices.shutterspeed, true);
  fillSelect(intAperture, configChoices.aperture, true);
  updateManualBulbVisibility();
  updateIntBulbVisibility();
  renderShotsTable();
}

// --- Onglets ---
document.querySelectorAll(".tab-btn").forEach((btn) => {
  btn.addEventListener("click", () => {
    document.querySelectorAll(".tab-btn").forEach((b) => b.classList.remove("active"));
    document.querySelectorAll(".tab-panel").forEach((p) => p.classList.remove("active"));
    btn.classList.add("active");
    document.getElementById("tab-" + btn.dataset.tab).classList.add("active");
  });
});

// --- Connexion ---
function setConnectedUi(isConnected, info) {
  connected = isConnected;
  statusDot.className = "dot " + (isConnected ? "dot-on" : "dot-off");
  statusText.textContent = isConnected
    ? t("status_connected", { model: info.model, port: info.port })
    : t("status_disconnected");
  btnConnect.disabled = isConnected;
  btnDisconnect.disabled = !isConnected;
  btnRefreshConfig.disabled = !isConnected;
  btnCaptureSingle.disabled = !isConnected;
  btnLiveStart.disabled = !isConnected;
  btnLiveShoot.disabled = !isConnected;
  btnLiveAf.disabled = true;
  btnPopupFlash.disabled = true;
  btnPopupFlash.classList.add("hidden");
  if (isConnected) {
    invoke("flash_available").then(available => {
      if (connected && available) {
        btnPopupFlash.classList.remove("hidden");
        btnPopupFlash.disabled = false;
      }
    }).catch(() => {});
    invoke("focus_available").then(available => {
      if (connected) btnLiveAf.disabled = !available;
    }).catch(() => {});
  }
  btnSeqStart.disabled = !isConnected;
  btnIntStart.disabled = !isConnected;
  if (!isConnected) {
    stopLiveView();
    [selIso, selShutter, selAperture, intIso, intShutter, intAperture].forEach((s) => {
      s.innerHTML = "";
      s.disabled = true;
    });
    lastAdvancedConfig = null;
    advancedSettingsBody.innerHTML = "";
    const hint = document.createElement("p");
    hint.className = "hint";
    hint.textContent = t("advanced_connect_hint");
    advancedSettingsBody.appendChild(hint);
  }
}

btnConnect.addEventListener("click", async () => {
  setMessage(t("msg_connecting"));
  try {
    const info = await invoke("connect_camera");
    setConnectedUi(true, info);
    setMessage(t("msg_connected_to", { model: info.model }));
    await loadConfigChoices();
  } catch (e) {
    setMessage(t("msg_connect_failed", { error: e }), true);
  }
});

btnDisconnect.addEventListener("click", async () => {
  try {
    if (focusActive) await releaseFocus();
    await invoke("disconnect_camera");
  } catch (e) {
    // ignore
  }
  clearTimeout(focusReleaseTimer);
  focusActive = false;
  btnLiveAf.textContent = "AF";
  setConnectedUi(false, {});
  setMessage(t("msg_disconnected"));
});

btnPopupFlash.addEventListener("click", async () => {
  btnPopupFlash.disabled = true;
  try {
    await invoke("popup_flash");
    setMessage(t("msg_popup_flash_requested"));
  } catch (e) {
    setMessage(t("msg_popup_flash_failed", { error: e }), true);
  } finally {
    btnPopupFlash.disabled = !connected;
  }
});

async function loadConfigChoices() {
  try {
    configChoices = await invoke("get_config_choices");
    refreshAllSelects();
  } catch (e) {
    setMessage(t("msg_config_read_failed", { error: e }), true);
  }
  await loadAdvancedConfigChoices();
}

async function loadAdvancedConfigChoices() {
  try {
    const advanced = await invoke("get_advanced_config_choices");
    lastAdvancedConfig = advanced;
    renderAdvancedSettings(advanced);
  } catch (e) {
    setMessage(t("msg_advanced_config_read_failed", { error: e }), true);
  }
}

function renderAdvancedSettings(advanced) {
  const keys = Object.keys(advanced);
  advancedSettingsBody.innerHTML = "";
  if (keys.length === 0) {
    const hint = document.createElement("p");
    hint.className = "hint";
    hint.textContent = t("advanced_none_available");
    advancedSettingsBody.appendChild(hint);
    return;
  }
  for (const key of keys) {
    const choice = advanced[key];
    const label = document.createElement("label");
    label.textContent = tAdvancedLabel(key);
    const select = document.createElement("select");
    for (const c of choice.choices) {
      const opt = document.createElement("option");
      opt.value = c;
      opt.textContent = c;
      if (c === choice.current) opt.selected = true;
      select.appendChild(opt);
    }
    select.addEventListener("change", () => applySetting(key, select.value));
    label.appendChild(select);
    advancedSettingsBody.appendChild(label);
  }
}

btnRefreshConfig.addEventListener("click", loadConfigChoices);

async function applySetting(name, value) {
  try {
    await invoke("set_config", { name, value });
    setMessage(`${name} = ${value}`);
  } catch (e) {
    setMessage(t("msg_setting_failed", { name, error: e }), true);
  }
}

function updateManualBulbVisibility() {
  manualBulbWrap.classList.toggle("hidden", selShutter.value !== "bulb");
}

function updateIntBulbVisibility() {
  intBulbWrap.classList.toggle("hidden", intShutter.value !== "bulb");
}

selIso.addEventListener("change", () => applySetting("iso", selIso.value));
selShutter.addEventListener("change", () => {
  applySetting("shutterspeed", selShutter.value);
  updateManualBulbVisibility();
});
selAperture.addEventListener("change", () => applySetting("aperture", selAperture.value));
intShutter.addEventListener("change", updateIntBulbVisibility);

// --- Capture manuelle ---
btnPickSaveDir.addEventListener("click", () =>
  pickDirectory(inputSaveDir, (value) => {
    appConfig.manual_save_dir = value;
    persistConfig();
  })
);
inputSaveDir.addEventListener("change", () => {
  appConfig.manual_save_dir = inputSaveDir.value.trim() || null;
  persistConfig();
});

btnCaptureSingle.addEventListener("click", async () => {
  await doManualCapture();
});

async function doManualCapture() {
  diagnostic("shoot_click");
  const saveDir = inputSaveDir.value.trim();
  if (!saveDir) {
    setMessage(t("msg_choose_save_dir"), true);
    return;
  }
  btnCaptureSingle.disabled = true;
  btnLiveShoot.disabled = true;
  const resumeLive = liveViewActive;
  const bulbSecs = selShutter.value === "bulb" ? Number(manualBulbSecs.value) || 30 : null;
  if (bulbSecs) {
    btnBulbCancel.classList.remove("hidden");
    setMessage(t("msg_bulb_running", { secs: bulbSecs }));
  }
  try {
    // Stop frame polling. The camera actor handles the viewfinder transition
    // immediately before capture in the same serialized operation.
    if (focusActive) await releaseFocus();
    if (focusActive) throw new Error(t("msg_af_release_failed"));
    if (resumeLive) await stopLiveView(false);
    const started = performance.now();
    const path = await invoke("capture_single", { saveDir, bulbSecs });
    diagnostic("shoot_ipc", performance.now() - started);
    const li = document.createElement("li");
    li.textContent = path;
    manualCaptureLog.prepend(li);
    setMessage(t("msg_photo_saved", { path }));
    viewerOnCapture(path);
  } catch (e) {
    diagnostic("shoot_error");
    const li = document.createElement("li");
    li.className = "error";
    li.textContent = t("msg_error_prefix", { error: e });
    manualCaptureLog.prepend(li);
    setMessage(t("msg_capture_failed", { error: e }), true);
  } finally {
    btnBulbCancel.classList.add("hidden");
    btnCaptureSingle.disabled = !connected;
    btnLiveShoot.disabled = !connected;
    if (resumeLive && connected) startLiveView();
  }
}

// Écourte la pose bulb en cours: l'obturateur est refermé immédiatement et
// l'image déjà exposée est téléchargée normalement.
btnBulbCancel.addEventListener("click", () => {
  btnBulbCancel.disabled = true;
  invoke("stop_running")
    .catch(() => {})
    .finally(() => {
      btnBulbCancel.disabled = false;
    });
});

// --- Live view ---
// Limit USB polling to 15 requests per second. Time spent capturing and
// decoding counts toward the interval, and frames never overlap.
const LIVE_VIEW_INTERVAL_MS = 1000 / 15;

async function liveViewLoop(generation) {
  if (!liveViewActive || generation !== liveViewGeneration) return;
  const started = performance.now();
  let failed = false;
  try {
    const b64 = await invoke("capture_preview_frame");
    if (!liveViewActive || generation !== liveViewGeneration) return;
    const now = performance.now();
    if (now - lastPreviewDiagnostic > 1000) {
      diagnostic("preview_ipc", now - started);
      lastPreviewDiagnostic = now;
    }
    const next = liveviewBack;
    next.dataset.requestStarted = String(started);
    const url = "data:image/jpeg;base64," + b64;
    if (typeof next.decode === "function") {
      next.src = url;
      await next.decode();
    } else {
      await new Promise((resolve, reject) => {
        next.onload = resolve;
        next.onerror = reject;
        next.src = url;
      });
      next.onload = null;
      next.onerror = null;
    }
    if (!liveViewActive || generation !== liveViewGeneration) return;
    await new Promise(resolve => requestAnimationFrame(resolve));
    if (!liveViewActive || generation !== liveViewGeneration) return;
    // Keep the previous frame visible until the decoded frame is ready.
    next.classList.add("visible");
    liveviewImg.classList.remove("visible");
    [liveviewImg, liveviewBack] = [next, liveviewImg];
    recordPresentedFrame(started);
    liveviewPlaceholder.classList.add("hidden");
    liveviewStatus.textContent = "";
  } catch (e) {
    if (!liveViewActive || generation !== liveViewGeneration) return;
    failed = true;
    liveviewStatus.textContent = t("msg_liveview_error", { error: e });
  }
  if (liveViewActive && generation === liveViewGeneration) {
    const delay = failed ? 500 : Math.max(0, LIVE_VIEW_INTERVAL_MS - (performance.now() - started));
    liveViewTimer = setTimeout(() => liveViewLoop(generation), delay);
  }
}

function recordPresentedFrame(started) {
  const now = performance.now();
  if (!frameWindowStart) frameWindowStart = now;
  presentedFrames++;
  if (now - frameWindowStart >= 1000) {
    diagnostic("preview_fps", presentedFrames * 1000 / (now - frameWindowStart));
    frameWindowStart = now;
    presentedFrames = 0;
  }
  if (now - lastPreviewDiagnostic < 100) {
    diagnostic("image_loaded", now - started);
  }
}

let focusStatusTimer = null;
let focusReleaseTimer = null;
let focusActive = false;
let focusChanging = false;
let focusReleasePromise = null;

function releaseFocus() {
  // Concurrent callers (capture, blur, timeout) share one release
  // instead of racing or giving up while it is in flight.
  if (focusReleasePromise) return focusReleasePromise;
  if (!focusActive) return Promise.resolve();
  focusReleasePromise = doReleaseFocus().finally(() => {
    focusReleasePromise = null;
  });
  return focusReleasePromise;
}

async function doReleaseFocus() {
  clearTimeout(focusReleaseTimer);
  focusChanging = true;
  try {
    await invoke("set_autofocus", { active: false });
    focusActive = false;
    btnLiveAf.textContent = "AF";
  } catch (e) {
    setMessage(String(e), true);
  } finally {
    focusChanging = false;
    btnLiveAf.disabled = !connected;
  }
}

btnLiveAf.addEventListener("click", async () => {
  if (focusChanging) return;
  if (focusActive) {
    await releaseFocus();
    return;
  }
  clearTimeout(focusStatusTimer);
  focusChanging = true;
  btnLiveAf.disabled = true;
  const focusStatus = document.getElementById("focus-status");
  focusStatus.textContent = t("msg_af_running");
  diagnostic("focus_start");
  try {
    await invoke("set_autofocus", { active: true });
    focusActive = true;
    btnLiveAf.textContent = t("btn_af_stop");
    focusStatus.textContent = t("msg_af_triggered");
    // Allow the lens more time to hunt. Release automatically if the user
    // leaves the operation running.
    focusReleaseTimer = setTimeout(releaseFocus, 5000);
  } catch (e) {
    focusStatus.textContent = t("msg_af_error");
    setMessage(String(e), true);
    diagnostic("focus_error");
  } finally {
    focusChanging = false;
    btnLiveAf.disabled = !connected;
    focusStatusTimer = setTimeout(() => { focusStatus.textContent = ""; }, 2500);
  }
});

window.addEventListener("blur", releaseFocus);

function startLiveView() {
  if (liveViewActive) return;
  liveViewActive = true;
  frameWindowStart = 0;
  presentedFrames = 0;
  btnLiveStart.disabled = true;
  btnLiveStop.disabled = false;
  diagnostic("live_start");
  liveViewLoop(++liveViewGeneration);
}

function stopLiveView(stopCamera = true) {
  const wasActive = liveViewActive;
  liveViewActive = false;
  liveViewGeneration++;
  if (wasActive) diagnostic("live_stop");
  if (liveViewTimer) clearTimeout(liveViewTimer);
  btnLiveStart.disabled = !connected;
  btnLiveStop.disabled = true;
  liveviewImg.classList.remove("visible");
  liveviewBack.classList.remove("visible");
  liveviewPlaceholder.classList.remove("hidden");
  liveviewStatus.textContent = "";
  if (stopCamera && wasActive && connected) {
    return invoke("stop_live_view");
  }
  return Promise.resolve();
}

btnLiveStart.addEventListener("click", startLiveView);
btnLiveStop.addEventListener("click", () => stopLiveView().catch(e => setMessage(t("msg_liveview_stop_error", { error: e }), true)));
btnLiveShoot.addEventListener("click", async () => {
  if (!inputSaveDir.value.trim()) {
    setMessage(t("msg_choose_save_dir_liveview"), true);
    return;
  }
  await doManualCapture();
});

// --- Séquence ---
// Chaque plan porte des valeurs concrètes: pas d'option « (inchangé) »
// (source d'erreurs, notamment un plan héritant silencieusement de la
// vitesse bulb sans durée). Les champs vides sont comblés par
// normalizeShotsData avant affichage et avant lancement.
function buildSelectEl(field, currentValue, choice) {
  const select = document.createElement("select");
  select.dataset.field = field;
  fillSelect(select, choice, false);
  if (choice && currentValue && choice.choices.includes(currentValue)) {
    select.value = currentValue;
  }
  return select;
}

// Comble les champs vides d'un plan: valeurs du plan précédent, sinon
// réglages courants du boîtier (premier plan). Les plans déjà renseignés ne
// sont jamais modifiés. Sans appareil connecté (pas de choix connus), les
// champs restent vides et le lancement est refusé.
function normalizeShotsData() {
  shotsData.forEach((shot, i) => {
    for (const field of ["iso", "shutterspeed", "aperture"]) {
      if (shot[field]) continue;
      if (i > 0 && shotsData[i - 1][field]) {
        shot[field] = shotsData[i - 1][field];
      } else if (configChoices[field] && configChoices[field].current) {
        shot[field] = configChoices[field].current;
      }
    }
    if (i > 0 && shot.shutterspeed === "bulb" && !shot.bulb && shotsData[i - 1].bulb) {
      shot.bulb = shotsData[i - 1].bulb;
    }
  });
}

// Construit chaque ligne via les API DOM (et non innerHTML + interpolation de
// chaîne): les valeurs saisies par l'utilisateur (ex. l'étiquette d'un plan)
// sont assignées comme propriétés (`.value`), jamais insérées dans un
// fragment HTML sérialisé, pour exclure toute injection HTML/JS.
function renderShotsTable() {
  normalizeShotsData();
  shotsTbody.innerHTML = "";
  shotsData.forEach((shot, i) => {
    const tr = document.createElement("tr");
    tr.dataset.index = String(i);

    const tdIndex = document.createElement("td");
    tdIndex.textContent = String(i + 1);
    tr.appendChild(tdIndex);

    const tdLabel = document.createElement("td");
    const labelInput = document.createElement("input");
    labelInput.type = "text";
    labelInput.dataset.field = "label";
    labelInput.value = shot.label;
    labelInput.placeholder = t("placeholder_shot", { n: i + 1 });
    tdLabel.appendChild(labelInput);
    tr.appendChild(tdLabel);

    const tdIso = document.createElement("td");
    tdIso.appendChild(buildSelectEl("iso", shot.iso, configChoices.iso));
    tr.appendChild(tdIso);

    const tdShutter = document.createElement("td");
    tdShutter.appendChild(buildSelectEl("shutterspeed", shot.shutterspeed, configChoices.shutterspeed));
    tr.appendChild(tdShutter);

    const tdAperture = document.createElement("td");
    tdAperture.appendChild(buildSelectEl("aperture", shot.aperture, configChoices.aperture));
    tr.appendChild(tdAperture);

    const tdDelay = document.createElement("td");
    const delayInput = document.createElement("input");
    delayInput.type = "number";
    delayInput.min = "0";
    delayInput.step = "100";
    delayInput.dataset.field = "delay";
    delayInput.value = shot.delay;
    tdDelay.appendChild(delayInput);
    tr.appendChild(tdDelay);

    const tdBulb = document.createElement("td");
    const bulbInput = document.createElement("input");
    bulbInput.type = "number";
    bulbInput.min = "0";
    bulbInput.dataset.field = "bulb";
    bulbInput.value = shot.bulb;
    tdBulb.appendChild(bulbInput);
    tr.appendChild(tdBulb);

    const tdActions = document.createElement("td");
    tdActions.innerHTML = `
      <button class="row-btn" data-action="up" title="${escapeHtml(t("title_move_up"))}">▲</button>
      <button class="row-btn" data-action="down" title="${escapeHtml(t("title_move_down"))}">▼</button>
      <button class="row-btn" data-action="remove" title="${escapeHtml(t("title_remove"))}">✕</button>
    `;
    tr.appendChild(tdActions);

    shotsTbody.appendChild(tr);
  });
}

shotsTbody.addEventListener("input", (e) => {
  const tr = e.target.closest("tr");
  if (!tr) return;
  const i = Number(tr.dataset.index);
  const field = e.target.dataset.field;
  if (!field) return;
  if (field === "delay" || field === "bulb") {
    shotsData[i][field] = Number(e.target.value) || 0;
  } else {
    shotsData[i][field] = e.target.value;
  }
});

shotsTbody.addEventListener("click", (e) => {
  const btn = e.target.closest("button[data-action]");
  if (!btn) return;
  const tr = btn.closest("tr");
  const i = Number(tr.dataset.index);
  if (btn.dataset.action === "remove") {
    shotsData.splice(i, 1);
  } else if (btn.dataset.action === "up" && i > 0) {
    [shotsData[i - 1], shotsData[i]] = [shotsData[i], shotsData[i - 1]];
  } else if (btn.dataset.action === "down" && i < shotsData.length - 1) {
    [shotsData[i + 1], shotsData[i]] = [shotsData[i], shotsData[i + 1]];
  }
  renderShotsTable();
});

btnAddShot.addEventListener("click", () => {
  // Le nouveau plan part des valeurs du plan précédent (via
  // normalizeShotsData au rendu): plus prévisible que « (inchangé) ».
  const previous = shotsData[shotsData.length - 1];
  shotsData.push({
    label: "",
    iso: "",
    shutterspeed: "",
    aperture: "",
    delay: previous ? previous.delay : 0,
    bulb: 0,
  });
  renderShotsTable();
});
// Un premier plan par défaut
shotsData.push({ label: "", iso: "", shutterspeed: "", aperture: "", delay: 0, bulb: 0 });
renderShotsTable();

btnPickSeqDir.addEventListener("click", () =>
  pickDirectory(seqSaveDir, (value) => {
    appConfig.sequence_save_dir = value;
    persistConfig();
  })
);
seqSaveDir.addEventListener("change", () => {
  appConfig.sequence_save_dir = seqSaveDir.value.trim() || null;
  persistConfig();
});

function shotToPayload(s) {
  return {
    label: s.label || null,
    iso: s.iso || null,
    shutterspeed: s.shutterspeed || null,
    aperture: s.aperture || null,
    delay_before_ms: s.delay || 0,
    bulb_secs: s.shutterspeed === "bulb" && s.bulb ? s.bulb : null,
  };
}

function shotFromSaved(s) {
  return {
    label: s.label || "",
    iso: s.iso || "",
    shutterspeed: s.shutterspeed || "",
    aperture: s.aperture || "",
    delay: s.delay_before_ms || 0,
    bulb: s.bulb_secs || 0,
  };
}

btnSeqSave.addEventListener("click", async () => {
  const name = seqName.value.trim();
  if (!name) {
    setMessage(t("msg_sequence_name_required"), true);
    return;
  }
  if (shotsData.length === 0) {
    setMessage(t("msg_add_shot_before_save"), true);
    return;
  }
  const shots = shotsData.map(shotToPayload);
  const existingIndex = appConfig.saved_sequences.findIndex((s) => s.name === name);
  if (existingIndex >= 0) {
    appConfig.saved_sequences[existingIndex] = { name, shots };
  } else {
    appConfig.saved_sequences.push({ name, shots });
  }
  await persistConfig();
  renderSavedSequencesSelect();
  seqSavedSelect.value = name;
  setMessage(t("msg_sequence_saved", { name }));
});

btnSeqLoad.addEventListener("click", () => {
  const name = seqSavedSelect.value;
  if (!name) return;
  const saved = appConfig.saved_sequences.find((s) => s.name === name);
  if (!saved) return;
  shotsData = saved.shots.map(shotFromSaved);
  if (shotsData.length === 0) {
    shotsData.push({ label: "", iso: "", shutterspeed: "", aperture: "", delay: 0, bulb: 0 });
  }
  seqName.value = saved.name;
  renderShotsTable();
  setMessage(t("msg_sequence_loaded", { name }));
});

btnSeqDelete.addEventListener("click", async () => {
  const name = seqSavedSelect.value;
  if (!name) return;
  appConfig.saved_sequences = appConfig.saved_sequences.filter((s) => s.name !== name);
  await persistConfig();
  renderSavedSequencesSelect();
  setMessage(t("msg_sequence_deleted", { name }));
});

function renderProgress(container, p) {
  const pct = p.total > 0 ? Math.round((p.current / p.total) * 100) : p.done ? 100 : 0;
  const shotsWord = p.current > 1 ? t("shots_plural") : t("shots_singular");
  let html = `<div>${escapeHtml(p.label)} ${p.total ? `(${p.current}/${p.total})` : `(${p.current} ${escapeHtml(shotsWord)})`}</div>`;
  html += `<div class="progress-bar"><div class="progress-bar-fill" style="width:${pct}%"></div></div>`;
  if (p.error) html += `<div style="color:var(--danger)">${escapeHtml(t("progress_error", { error: p.error }))}</div>`;
  if (p.file_path) html += `<div class="hint">${escapeHtml(t("progress_last_file", { path: p.file_path }))}</div>`;
  container.innerHTML = html;
}

function setRunButtonsState() {
  const running = activeRun !== null;
  btnSeqStart.disabled = running || !connected;
  btnSeqStop.disabled = activeRun !== "sequence";
  btnIntStart.disabled = running || !connected;
  btnIntStop.disabled = activeRun !== "interval";
}

listen("capture-progress", (event) => {
  const p = event.payload;
  if (activeRun === "sequence") renderProgress(seqProgress, p);
  else if (activeRun === "interval") renderProgress(intProgress, p);
  if (p.file_path) viewerOnCapture(p.file_path);
  if (p.done) {
    activeRun = null;
    setRunButtonsState();
  }
});

btnSeqStart.addEventListener("click", async () => {
  const saveDir = seqSaveDir.value.trim();
  if (!saveDir) {
    setMessage(t("msg_choose_save_dir_sequence"), true);
    return;
  }
  if (shotsData.length === 0) {
    setMessage(t("msg_add_shot_required"), true);
    return;
  }
  normalizeShotsData();
  for (let i = 0; i < shotsData.length; i++) {
    const s = shotsData[i];
    if (!s.iso || !s.shutterspeed || !s.aperture) {
      setMessage(t("msg_shot_fields_required", { n: i + 1 }), true);
      return;
    }
    if (s.shutterspeed === "bulb" && !(Number(s.bulb) > 0)) {
      setMessage(t("msg_shot_bulb_secs_required", { n: i + 1 }), true);
      return;
    }
  }
  const shots = shotsData.map(shotToPayload);
  activeRun = "sequence";
  setRunButtonsState();
  seqProgress.innerHTML = "";
  try {
    await invoke("run_sequence", { shots, saveDir });
  } catch (e) {
    setMessage(t("msg_sequence_error", { error: e }), true);
    activeRun = null;
    setRunButtonsState();
  }
});

btnSeqStop.addEventListener("click", async () => {
  await invoke("stop_running");
});

// --- Intervallomètre ---
intMode.addEventListener("change", () => {
  intCountWrap.classList.toggle("hidden", intMode.value !== "count");
  intDurationWrap.classList.toggle("hidden", intMode.value !== "duration");
});

btnPickIntDir.addEventListener("click", () =>
  pickDirectory(intSaveDir, (value) => {
    appConfig.interval_save_dir = value;
    persistConfig();
  })
);
intSaveDir.addEventListener("change", () => {
  appConfig.interval_save_dir = intSaveDir.value.trim() || null;
  persistConfig();
});

btnIntStart.addEventListener("click", async () => {
  const saveDir = intSaveDir.value.trim();
  if (!saveDir) {
    setMessage(t("msg_choose_save_dir_interval"), true);
    return;
  }
  const params = {
    interval_secs: Number(intInterval.value) || 1,
    count: intMode.value === "count" ? Number(intCount.value) || 1 : null,
    duration_secs: intMode.value === "duration" ? (Number(intDuration.value) || 1) * 60 : null,
    save_dir: saveDir,
    iso: intIso.value || null,
    shutterspeed: intShutter.value || null,
    aperture: intAperture.value || null,
    bulb_secs: intShutter.value === "bulb" ? Number(intBulbSecs.value) || 30 : null,
  };
  activeRun = "interval";
  setRunButtonsState();
  intProgress.innerHTML = "";
  try {
    await invoke("run_intervalometer", { params });
  } catch (e) {
    setMessage(t("msg_interval_error", { error: e }), true);
    activeRun = null;
    setRunButtonsState();
  }
});

btnIntStop.addEventListener("click", async () => {
  await invoke("stop_running");
});

// --- Visualiseur ---
const viewerDir = document.getElementById("viewer-dir");
const btnPickViewerDir = document.getElementById("btn-pick-viewer-dir");
const viewerRawMode = document.getElementById("viewer-raw-mode");
const viewerImg = document.getElementById("viewer-img");
const viewerPlaceholder = document.getElementById("viewer-placeholder");
const viewerLoading = document.getElementById("viewer-loading");
const viewerFilename = document.getElementById("viewer-filename");
const viewerStrip = document.getElementById("viewer-strip");

let viewerFiles = [];
let viewerSelectedPath = null;
// Générations: seule la demande la plus récente a le droit de toucher au
// DOM. viewerLoadToken protège l'image principale (un rendu RAW de 4 s ne
// doit pas écraser une sélection plus récente), viewerStripGen protège la
// pellicule (un changement de dossier doit stopper net le chargement de
// vignettes de l'ancien dossier).
let viewerLoadToken = 0;
let viewerStripGen = 0;
// Cache des aperçus déjà calculés (clé: chemin|mode). Rend le va-et-vient
// JPEG ↔ RAW instantané au lieu de recoûter un dématriçage à chaque bascule.
const viewerPreviewCache = new Map();
const VIEWER_CACHE_MAX = 8;

function viewerLocalError(text) {
  // Les messages du visualiseur restent DANS le visualiseur: setMessage
  // écraserait la progression d'une séquence en cours dans la barre globale.
  viewerFilename.textContent = text;
}

function viewerMakeCell(file) {
  const cell = document.createElement("button");
  cell.className = "viewer-thumb";
  cell.title = file.name;
  cell.dataset.path = file.path;
  cell.addEventListener("click", () => viewerShow(file.path));
  return cell;
}

async function viewerLoadThumb(cell) {
  if (cell.dataset.loaded) return;
  try {
    const b64 = await invoke("viewer_get_thumbnail", { path: cell.dataset.path });
    const img = document.createElement("img");
    img.src = "data:image/jpeg;base64," + b64;
    img.alt = "";
    cell.appendChild(img);
    cell.dataset.loaded = "1";
  } catch (e) {
    cell.classList.add("viewer-thumb-error");
    cell.textContent = "\u2715";
    cell.dataset.loaded = "1";
  }
}

// Charge les vignettes par petits lots: assez de parallélisme pour remplir
// vite un grand dossier, sans rafale illimitée de commandes; la génération
// interrompt les lots dès que la pellicule est reconstruite.
async function viewerLoadThumbs(gen) {
  const cells = Array.from(viewerStrip.children);
  const BATCH = 4;
  for (let i = 0; i < cells.length; i += BATCH) {
    if (gen !== viewerStripGen) return;
    await Promise.all(cells.slice(i, i + BATCH).map(viewerLoadThumb));
  }
}

async function viewerRefreshDir() {
  const dir = viewerDir.value.trim();
  if (!dir) return;
  const gen = ++viewerStripGen;
  let files;
  try {
    files = await invoke("viewer_list_images", { dir });
  } catch (e) {
    if (gen === viewerStripGen) viewerLocalError(t("msg_viewer_error", { error: e }));
    return;
  }
  if (gen !== viewerStripGen) return; // un rafraîchissement plus récent a gagné
  viewerFiles = files;
  viewerStrip.innerHTML = "";
  if (viewerFiles.length === 0) {
    viewerLocalError(t("msg_viewer_empty_dir"));
    return;
  }
  for (const f of viewerFiles) {
    viewerStrip.appendChild(viewerMakeCell(f));
  }
  viewerLoadThumbs(gen);
  if (!viewerSelectedPath || !viewerFiles.some((f) => f.path === viewerSelectedPath)) {
    viewerShow(viewerFiles[0].path);
  } else {
    for (const cell of viewerStrip.children) {
      cell.classList.toggle("selected", cell.dataset.path === viewerSelectedPath);
    }
  }
}

async function viewerFetchPreview(path, rawMode) {
  const key = path + "|" + (rawMode ? "raw" : "jpeg");
  if (viewerPreviewCache.has(key)) return viewerPreviewCache.get(key);
  const b64 = await invoke("viewer_get_preview", { path, rawMode });
  viewerPreviewCache.set(key, b64);
  if (viewerPreviewCache.size > VIEWER_CACHE_MAX) {
    viewerPreviewCache.delete(viewerPreviewCache.keys().next().value);
  }
  return b64;
}

// `autoMode`: affichage déclenché par une capture (séquence, intervallo-
// mètre…) — toujours en aperçu embarqué, même si l'interrupteur RAW est
// actif: un dématriçage de plusieurs secondes par prise s'accumulerait plus
// vite que les captures n'arrivent.
async function viewerShow(path, autoMode = false) {
  const token = ++viewerLoadToken;
  viewerSelectedPath = path;
  for (const cell of viewerStrip.children) {
    cell.classList.toggle("selected", cell.dataset.path === path);
  }
  const rawMode = autoMode ? false : viewerRawMode.checked;
  viewerLoading.classList.remove("hidden");
  viewerRawMode.disabled = true;
  try {
    const b64 = await viewerFetchPreview(path, rawMode);
    if (token !== viewerLoadToken) return;
    viewerImg.src = "data:image/jpeg;base64," + b64;
    viewerImg.classList.add("visible");
    viewerImg.classList.remove("zoom100");
    viewerPlaceholder.classList.add("hidden");
    viewerFilename.textContent = path.split("/").pop();
  } catch (e) {
    if (token !== viewerLoadToken) return;
    // Échec: ne pas laisser l'image précédente passer pour le fichier
    // sélectionné — on la retire et on nomme l'erreur.
    viewerImg.classList.remove("visible");
    viewerImg.removeAttribute("src");
    viewerPlaceholder.classList.remove("hidden");
    viewerLocalError(path.split("/").pop() + " — " + t("msg_viewer_error", { error: e }));
  } finally {
    if (token === viewerLoadToken) {
      viewerLoading.classList.add("hidden");
      viewerRawMode.disabled = false;
    }
  }
}

function viewerSameDir(a, b) {
  const norm = (d) => d.replace(/\/+$/, "");
  return norm(a) === norm(b);
}

// Appelé après chaque capture réussie: insertion incrémentale (une cellule
// en tête de pellicule), jamais de reconstruction complète — un
// intervallomètre de N prises dans un dossier de M images coûterait sinon
// N×M extractions de vignettes.
function viewerOnCapture(path) {
  if (!path || !path.includes("/")) return;
  const dir = path.slice(0, path.lastIndexOf("/"));
  if (!viewerDir.value.trim()) {
    viewerDir.value = dir;
    // Pré-sélectionner le chemin fait tomber viewerRefreshDir dans sa
    // branche « déjà sélectionné », qui n'appelle pas viewerShow: il faut
    // afficher explicitement la capture une fois la pellicule construite.
    viewerSelectedPath = path;
    viewerRefreshDir().then(() => {
      if (viewerSelectedPath === path) viewerShow(path, true);
    });
    return;
  }
  if (!viewerSameDir(viewerDir.value.trim(), dir)) return;
  if (viewerFiles.some((f) => f.path === path)) return;
  const file = { name: path.split("/").pop(), path, modified_ms: Date.now() };
  viewerFiles.unshift(file);
  const cell = viewerMakeCell(file);
  viewerStrip.prepend(cell);
  viewerLoadThumb(cell);
  viewerShow(path, true);
}

btnPickViewerDir.addEventListener("click", () => pickDirectory(viewerDir, viewerRefreshDir));
viewerDir.addEventListener("change", viewerRefreshDir);
viewerRawMode.addEventListener("change", () => {
  if (viewerSelectedPath) viewerShow(viewerSelectedPath);
});
viewerImg.addEventListener("click", () => {
  viewerImg.classList.toggle("zoom100");
});

// --- Langue ---
function onLanguageChanged() {
  refreshAllSelects();
  renderSavedSequencesSelect();
  if (lastAdvancedConfig) {
    renderAdvancedSettings(lastAdvancedConfig);
  }
}

langSelect.value = currentLang;
langSelect.addEventListener("change", () => setLanguage(langSelect.value));

// --- État initial ---
applyStaticTranslations();
setConnectedUi(false, {});
loadAppConfig();
