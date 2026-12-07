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
