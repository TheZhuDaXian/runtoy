// Runtoy palette front end.
//
// This file is deliberately dumb: it renders the snapshot Rust sends and posts
// user intent back. It contains no search, ranking or execution logic, so the
// whole renderer can be replaced (or ported to another toolkit) without touching
// behaviour.
//
// The one thing it owns that is not cosmetic is IME discipline: while a Chinese
// (or any) input method is composing, Enter and the arrow keys belong to the
// candidate window, not to the palette. Getting that wrong makes the palette
// unusable in Chinese, so it is handled here explicitly and the checklist in
// docs/spike-ime-checklist.md exercises it.

const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;

const queryEl = document.getElementById("query");
const resultsEl = document.getElementById("results");
const noticeEl = document.getElementById("notice");
const spinnerEl = document.getElementById("spinner");
const chipEl = document.getElementById("group-chip");
const hintEl = document.getElementById("hint");

// True between compositionstart and compositionend. While true, keydown events
// are forwarded to the IME and never interpreted as palette commands.
let composing = false;

// The last frame received, so the DOM can be updated without a round trip.
let lastSnapshot = null;

/** Post one message to Rust and return the parsed response. */
async function send(message) {
  try {
    const raw = await invoke("runtow_dispatch", { message });
    return JSON.parse(raw);
  } catch (error) {
    console.error("runtow_dispatch failed", error);
    return null;
  }
}

/** Draw a frame. */
function render(snapshot, effects) {
  lastSnapshot = snapshot;

  if (document.activeElement !== queryEl) {
    // The window gains focus when shown; keep the caret in the box.
    queryEl.focus();
  }

  // Only write the value when it differs, otherwise the caret jumps to the end
  // mid-composition.
  if (queryEl.value !== snapshot.query) {
    queryEl.value = snapshot.query;
  }

  spinnerEl.hidden = !snapshot.loading;

  if (snapshot.group) {
    chipEl.hidden = false;
    chipEl.textContent = snapshot.group;
  } else {
    chipEl.hidden = true;
    chipEl.textContent = "";
  }

  noticeEl.hidden = !snapshot.notice;
  noticeEl.textContent = snapshot.notice ?? "";
  // An error notice must be readable even when the palette is otherwise quiet.
  noticeEl.classList.toggle("is-error", Boolean(snapshot.notice) && effects.includes("hide_window") === false && snapshot.items.length === 0);

  renderRows(snapshot);

  const effectTypes = new Set(effects.map((e) => e.type));
  if (effectTypes.has("hide_window")) {
    // Rust hides the native window; clearing the box here keeps the next summon
    // from flashing the previous query for one frame.
    queryEl.value = "";
  }
}

/** Rebuild the result list. */
function renderRows(snapshot) {
  resultsEl.replaceChildren();

  if (snapshot.items.length === 0) {
    const empty = document.createElement("li");
    empty.className = "empty";
    empty.textContent = snapshot.loading ? "搜索中…" : "没有匹配结果";
    resultsEl.append(empty);
    return;
  }

  for (const item of snapshot.items) {
    const row = document.createElement("li");
    row.className = "row";
    row.dataset.id = item.id;
    row.setAttribute("role", "option");
    row.setAttribute("aria-selected", item.selected ? "true" : "false");

    const icon = document.createElement("span");
    icon.className = "icon";
    icon.append(renderIcon(item.icon));

    const text = document.createElement("span");
    text.className = "text";

    const title = document.createElement("span");
    title.className = "title";
    title.textContent = item.title;
    text.append(title);

    if (item.subtitle) {
      const subtitle = document.createElement("span");
      subtitle.className = "subtitle";
      subtitle.textContent = item.subtitle;
      text.append(subtitle);
    }

    const action = document.createElement("span");
    action.className = "action";
    action.textContent = item.action_label;

    row.append(icon, text, action);
    resultsEl.append(row);
  }

  // Keep the selected row visible when the list scrolls.
  const selected = resultsEl.querySelector('[aria-selected="true"]');
  if (selected) {
    selected.scrollIntoView({ block: "nearest" });
  }
}

/** Turn an icon description into an element. */
function renderIcon(icon) {
  const fragment = document.createDocumentFragment();

  if (!icon || icon.kind === "none") {
    fragment.append(document.createTextNode("•"));
    return fragment;
  }

  if (icon.kind === "glyph") {
    fragment.append(document.createTextNode(icon.value));
    return fragment;
  }

  if (icon.kind === "file") {
    // File icons come from the OS association, which the WebView cannot draw;
    // fall back to a neutral mark rather than a broken image.
    // TODO(ui): convert file icons to a data URL in Rust.
    fragment.append(document.createTextNode("▣"));
    return fragment;
  }

  if (icon.kind === "url") {
    const img = document.createElement("img");
    img.src = icon.value;
    img.alt = "";
    img.addEventListener("error", () => {
      img.replaceWith(document.createTextNode("▣"));
    });
    fragment.append(img);
    return fragment;
  }

  fragment.append(document.createTextNode("•"));
  return fragment;
}

/** Ask Rust for the current frame. */
async function requestFrame() {
  const response = await send({ type: "ready" });
  if (response) {
    render(response.snapshot, response.effects);
  }
}

// ---------------------------------------------------------------- input wiring

queryEl.addEventListener("input", async (event) => {
  // An IME composition also fires \`input\`, with intermediate text. Forwarding it
  // is what makes results update live while typing Chinese; the final committed
  // text arrives as one more input event after compositionend.
  const text = event.target.value;
  const response = await send({ type: "query_changed", text });
  if (response) {
    render(response.snapshot, response.effects);
  }
});

queryEl.addEventListener("compositionstart", () => {
  composing = true;
});

queryEl.addEventListener("compositionend", async (event) => {
  composing = false;
  // Composition may end without a following input event; push the committed text
  // explicitly so the list is never one keystroke stale.
  const response = await send({ type: "query_changed", text: event.target.value });
  if (response) {
    render(response.snapshot, response.effects);
  }
});

document.addEventListener("keydown", async (event) => {
  // While composing, every key belongs to the IME: Enter commits the candidate,
  // arrows move inside the candidate window. Intercepting them here is the single
  // most common way a Chinese launcher breaks.
  if (composing || event.isComposing) {
    return;
  }

  switch (event.key) {
    case "ArrowDown":
      event.preventDefault();
      await apply(await send({ type: "move_selection", delta: 1 }));
      break;
    case "ArrowUp":
      event.preventDefault();
      await apply(await send({ type: "move_selection", delta: -1 }));
      break;
    case "Enter":
      event.preventDefault();
      // A bare "settings" is how the panel is reached without a command system:
      // typing it and pressing Enter opens the settings view.
      if (queryEl.value.trim().toLowerCase() === "settings") {
        await openSettings();
        break;
      }
      await apply(await send({ type: "execute" }));
      break;
    case "Escape":
      event.preventDefault();
      // Escape unwinds one level at a time: settings first, then the palette.
      if (settingsOpen) {
        closeSettings();
        break;
      }
      await apply(await send({ type: "hide" }));
      break;
    default:
      break;
  }
});

/** Render a response if there is one. */
async function apply(response) {
  if (response) {
    render(response.snapshot, response.effects);
  }
}

resultsEl.addEventListener("click", async (event) => {
  const row = event.target.closest(".row");
  if (!row) {
    return;
  }
  const index = Array.prototype.indexOf.call(resultsEl.children, row);
  if (index < 0) {
    return;
  }
  await apply(await send({ type: "select_index", index }));
});

resultsEl.addEventListener("dblclick", async (event) => {
  const row = event.target.closest(".row");
  if (!row) {
    return;
  }
  const index = Array.prototype.indexOf.call(resultsEl.children, row);
  if (index < 0) {
    return;
  }
  await apply(await send({ type: "execute_index", index }));
});

// Frames pushed from Rust (a hotkey-triggered show, a status change).
listen("runtoy://frame", (event) => {
  try {
    const response = JSON.parse(event.payload);
    render(response.snapshot, response.effects);
  } catch (error) {
    console.error("bad frame from host", error);
  }
});

// The window is shown and hidden repeatedly; refocusing the box keeps typing
// working without the user having to click it.
window.addEventListener("focus", () => {
  queryEl.focus();
});

// Ask for the first frame once everything is wired.
requestFrame();

// Apply the saved opacity before the first paint is meaningful. get_config also
// answers with a frame, so this doubles as an early connectivity check.
void (async () => {
  const response = await send({ type: "get_config" });
  if (response && response.config) {
    const percent = Math.round((response.config.appearance?.panel_alpha ?? 0.92) * 100);
    previewAlpha(percent);
  }
})();

/* ========================================================================== */
/* Settings view                                                              */
/*                                                                           */
/* Lives in the same document as the search box; opening it only toggles a    */
/* class, so the WebView never reloads and the IME session survives.          */
/* ========================================================================== */

const paletteEl = document.getElementById("palette");
const settingsEl = document.getElementById("settings");
const settingsNoticeEl = document.getElementById("settings-notice");

const optAlpha = document.getElementById("opt-alpha");
const optAlphaOut = document.getElementById("opt-alpha-out");
const optBackdrop = document.getElementById("opt-backdrop");
const optTheme = document.getElementById("opt-theme");
const optRounded = document.getElementById("opt-rounded");
const optMax = document.getElementById("opt-max");
const optHideBlur = document.getElementById("opt-hide-blur");
const optHotkey = document.getElementById("opt-hotkey");

let settingsOpen = false;

/** Show a short status line under the settings list. */
function settingsSay(message) {
  if (!settingsNoticeEl) return;
  settingsNoticeEl.hidden = !message;
  settingsNoticeEl.textContent = message || "";
}

/** Reflect the panel opacity in CSS without a round trip. */
function previewAlpha(percent) {
  document.documentElement.style.setProperty("--panel-alpha", String(percent / 100));
  if (optAlphaOut) optAlphaOut.textContent = percent + "%";
}

/** Send one settings patch to Rust. */
async function patchSettings(patch) {
  const response = await send({ type: "set_config", payload: patch });
  if (response) {
    apply(response);
    settingsSay("已保存");
  } else {
    settingsSay("保存失败，请查看日志");
  }
}

/** Fill the form from the current configuration. */
function fillSettings(config) {
  if (!config) return;
  const alpha = Math.round((config.appearance?.panel_alpha ?? 0.92) * 100);
  if (optAlpha) optAlpha.value = String(alpha);
  previewAlpha(alpha);
  if (optBackdrop) optBackdrop.value = config.appearance?.backdrop ?? "none";
  if (optTheme) optTheme.value = config.theme ?? "system";
  if (optRounded) optRounded.checked = Boolean(config.appearance?.rounded_corners ?? true);
  if (optMax) optMax.value = String(config.max_results ?? 8);
  if (optHideBlur) optHideBlur.checked = Boolean(config.panel?.hide_on_focus_loss ?? false);
  if (optHotkey) optHotkey.value = config.hotkey ?? "Alt+Space";
}

/** Open the settings view. */
async function openSettings() {
  if (!paletteEl || !settingsEl) return;
  settingsOpen = true;
  paletteEl.classList.add("is-settings");
  const response = await send({ type: "get_config" });
  // get_config answers with a frame carrying the config for this form.
  if (response && response.config) fillSettings(response.config);
  settingsSay("");
}

/** Close the settings view and return to search. */
function closeSettings() {
  if (!paletteEl) return;
  settingsOpen = false;
  paletteEl.classList.remove("is-settings");
  if (queryEl) queryEl.focus();
}

if (optAlpha) {
  optAlpha.addEventListener("input", () => previewAlpha(Number(optAlpha.value)));
  optAlpha.addEventListener("change", () =>
    patchSettings({ panel_alpha: Number(optAlpha.value) / 100 }),
  );
}

if (optBackdrop) {
  optBackdrop.addEventListener("change", () => patchSettings({ backdrop: optBackdrop.value }));
}

if (optTheme) {
  optTheme.addEventListener("change", () => patchSettings({ theme: optTheme.value }));
}

if (optRounded) {
  optRounded.addEventListener("change", () => patchSettings({ rounded_corners: optRounded.checked }));
}

if (optMax) {
  optMax.addEventListener("change", () => {
    const value = Number(optMax.value);
    if (Number.isFinite(value) && value >= 1) patchSettings({ max_results: value });
  });
}

if (optHideBlur) {
  optHideBlur.addEventListener("change", () =>
    patchSettings({ hide_on_focus_loss: optHideBlur.checked }),
  );
}

if (optHotkey) {
  optHotkey.addEventListener("change", () => {
    const text = optHotkey.value.trim();
    if (text) patchSettings({ hotkey: text });
  });
}

// Esc leaves settings first, then hides the palette - the usual nesting.
window.addEventListener(
  "keydown",
  (event) => {
    if (event.key === "Escape" && settingsOpen) {
      event.preventDefault();
      event.stopPropagation();
      closeSettings();
    }
  },
  true,
);
