// The USB's Engine DJ library setting: per USB stick, whether this app writes
// the library Denon Prime and Numark Mixstream players read, and for which
// Engine DJ versions. Stored on the stick (drive.json) by the backend, which
// also decides its default and the hints; this module only shows the checkbox
// and the version choice and sends the user's change.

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
  el.usbEngineLibraryCheckbox.checked = data.enabled;
  el.usbEngineLibraryCheckbox.disabled = !data.writable;
  el.usbEngineLibraryHint.textContent = data.hint;
  el.usbEngineFirmwareRow.classList.toggle("hidden", !data.enabled);
  for (const radio of firmwareRadios(el)) {
    radio.checked = radio.value === data.firmware;
    radio.disabled = !data.writable;
  }
  el.usbEngineFirmwareHint.textContent = data.firmwareHint;
}

function firmwareRadios(el) {
  return el.usbEngineFirmwareChoice.querySelectorAll("input[type=radio]");
}

// Shows what the backend saved (a refused change shows the box as it was),
// then the diagnostics again: whether the library is up to date depends on it.
async function saveUsbEngineLibrary(ctx, change) {
  const { state } = ctx;
  const usbRoot = state.usbRoot;
  const { enabled, firmware } = { ...state.usbEngineLibrary, ...change };
  try {
    const data = await ctx.command("set_usb_engine_library", { usbRoot, enabled, firmware });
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
  const save = (change) =>
    saveUsbEngineLibrary(ctx, change).catch((err) => {
      console.error(err);
      ctx.emitStatus(errorText(err));
    });
  el.usbEngineLibraryCheckbox.addEventListener("change", (event) => {
    save({ enabled: event.target.checked });
  });
  for (const radio of firmwareRadios(el)) {
    radio.addEventListener("change", () => save({ firmware: radio.value }));
  }
}
