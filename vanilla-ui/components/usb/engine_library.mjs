// The USB's Engine DJ library setting: per USB stick, whether this app writes
// the library Denon Prime and Numark Mixstream players read. Stored on the
// stick (drive.json) by the backend, which also decides its default; this
// module only shows the checkbox and sends the user's change.

import { errorText } from "../../ui_utils.mjs";

// The selected USB's setting (`select_usb`'s `engineLibrary`; null without a
// valid USB).
export function applyUsbEngineLibrary(ctx, data) {
  ctx.state.usbEngineLibrary = data || null;
  renderUsbEngineLibrary(ctx);
}

export function renderUsbEngineLibrary(ctx) {
  const { state, el } = ctx;
  const data = state.usbEngineLibrary;
  el.usbEngineLibraryRow.classList.toggle("hidden", !data);
  if (!data) return;
  el.usbEngineLibraryCheckbox.checked = !!data.enabled;
  el.usbEngineLibraryCheckbox.disabled = !data.writable;
  el.usbEngineLibraryHint.textContent = data.hint || "";
}

// Shows what the backend saved (a refused change shows the box as it was),
// then the diagnostics again: whether the library is up to date depends on it.
async function saveUsbEngineLibrary(ctx, enabled) {
  const { state } = ctx;
  const usbRoot = state.usbRoot;
  try {
    const data = await ctx.command("set_usb_engine_library", { usbRoot, enabled });
    if (state.usbRoot !== usbRoot) return;
    state.usbEngineLibrary = data;
  } finally {
    renderUsbEngineLibrary(ctx);
  }
  await ctx.runUsbDiagnostics();
}

// The diagnostics' "Write Engine DJ Library Now": writes it, then shows the
// diagnostics again.
export async function writeUsbEngineLibrary(ctx) {
  const { state, emitStatus } = ctx;
  const data = await ctx.command("write_usb_engine_library", { usbRoot: state.usbRoot });
  await ctx.runUsbDiagnostics();
  emitStatus(data.statusText);
}

export function bindUsbEngineLibraryEvents(ctx) {
  const { el } = ctx;
  el.usbEngineLibraryCheckbox.addEventListener("change", (event) => {
    saveUsbEngineLibrary(ctx, !!event.target.checked).catch((err) => {
      console.error(err);
      ctx.emitStatus(errorText(err));
    });
  });
}
