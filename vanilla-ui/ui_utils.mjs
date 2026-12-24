export function openExternalUrl(window, url) {
  if (window.__TAURI__?.opener?.openUrl) {
    window.__TAURI__.opener.openUrl(url);
  } else if (window.__TAURI_INTERNALS__?.invoke) {
    window.__TAURI_INTERNALS__.invoke("plugin:opener|open_url", { url });
  } else {
    window.open(url, "_blank");
  }
}

export function cssEscape(value) {
  return CSS.escape(String(value || ""));
}

// A fresh copy of the (single) element inside `<template id="…">` in index.html,
// owned by `doc` (a plain clone would belong to the template's inert document).
// A segmented choice: radio inputs in one group element, which hears their
// "change" events. Its checked value, and checking the one with `value`.
export function choiceValue(group) {
  return group.querySelector("input:checked")?.value ?? "";
}

export function setChoiceValue(group, value) {
  for (const input of group.querySelectorAll("input[type=radio]")) input.checked = input.value === value;
}

export function cloneTemplate(doc, id) {
  return doc.importNode(doc.getElementById(id).content.firstElementChild, true);
}

// An error's text for the status line or the Event Log.
// Shows `pop` (positioned inside its offset parent) under `anchor`, or above it
// where the window ends, until a press outside the two. Returns its close.
export function openPopover(pop, anchor) {
  const doc = pop.ownerDocument;
  pop.hidden = false;
  const base = pop.offsetParent.getBoundingClientRect();
  const rect = anchor.getBoundingClientRect();
  const { innerWidth, innerHeight } = doc.defaultView;
  const left = Math.max(8, Math.min(rect.left, innerWidth - pop.offsetWidth - 8));
  const below = rect.bottom + 4;
  const top = below + pop.offsetHeight > innerHeight ? rect.top - pop.offsetHeight - 4 : below;
  pop.style.left = `${left - base.left}px`;
  pop.style.top = `${top - base.top}px`;
  const close = () => {
    pop.hidden = true;
    doc.removeEventListener("mousedown", dismiss, true);
  };
  const dismiss = (event) => {
    if (!pop.contains(event.target) && !anchor.contains(event.target)) close();
  };
  doc.addEventListener("mousedown", dismiss, true);
  return close;
}

export function errorText(err) {
  return err?.message || String(err);
}

// A .catch() handler: logs the error and shows it on the status line, as is or
// inside the text `statusText` makes of it.
export function catchErr(emitStatus, statusText = (error) => error) {
  return (err) => {
    console.error(err);
    emitStatus(statusText(errorText(err)));
  };
}

// Follow a pointer drag on `target` (often the window): `onMove` for each
// pointermove, `onEnd` on pointerup or pointercancel. Returns the function
// that stops listening; `onEnd` must call it.
export function listenPointerDrag(target, { onMove = null, onEnd, capture = false }) {
  const listeners = new AbortController();
  const options = { capture, signal: listeners.signal };
  if (onMove) target.addEventListener("pointermove", onMove, options);
  target.addEventListener("pointerup", onEnd, options);
  target.addEventListener("pointercancel", onEnd, options);
  return () => listeners.abort();
}

export function setActiveListItem(container, activeButton) {
  container.querySelectorAll("button").forEach((btn) => btn.classList.remove("active"));
  if (activeButton) activeButton.classList.add("active");
}

export function renderEmptyState(container, { icon, heading, body, actionLabel, onAction, extraActions = [] }) {
  const document = container.ownerDocument;
  const tpl = document.getElementById("emptyStateTemplate");
  if (!tpl) return;
  const clone = tpl.content.cloneNode(true);
  const iconEl = clone.querySelector(".empty-state-icon");
  const headingEl = clone.querySelector(".empty-state-heading");
  const bodyEl = clone.querySelector(".empty-state-body");
  const actionEl = clone.querySelector(".empty-state-action");
  if (iconEl) iconEl.textContent = icon || "";
  if (headingEl) headingEl.textContent = heading || "";
  if (bodyEl) bodyEl.textContent = body || "";
  if (actionLabel && onAction && actionEl) {
    actionEl.textContent = actionLabel;
    actionEl.classList.remove("hidden");
    actionEl.addEventListener("click", onAction, { once: true });
  }
  container.replaceChildren();
  container.appendChild(clone);
  const actionsEl = container.querySelector(".empty-state-actions") || container;
  for (const extra of extraActions) {
    if (!extra.label || !extra.onAction) continue;
    // A secondary copy of the template's action button.
    const btn = tpl.content.querySelector(".empty-state-action").cloneNode(true);
    btn.classList.remove("hidden");
    btn.removeAttribute("data-primary");
    btn.textContent = extra.label;
    btn.addEventListener("click", extra.onAction, { once: true });
    actionsEl.appendChild(btn);
  }
}
