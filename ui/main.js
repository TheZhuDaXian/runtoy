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
      await apply(await send({ type: "execute" }));
      break;
    case "Escape":
      event.preventDefault();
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
