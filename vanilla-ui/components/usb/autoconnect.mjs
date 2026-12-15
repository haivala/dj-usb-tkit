// Frontend adapter for the backend-owned USB autoconnect state. The backend
// owns detection, identity, policy, and selection; this module only mirrors
// its state into the UI and forwards user intents (refresh, manual select).

import {
  applyUsbDevices,
  applyUsbSelectionData,
  renderUsbRecentRoots,
  updateUsbConfigControlsVisibility,
  updateUsbRootText,
  usbSelectionChanged,
} from "./actions.mjs";

export function applyUsbAutoconnectState(ctx, payload) {
  if (!payload || typeof payload !== "object") return;
  const { state, el } = ctx;
  const generation = Number(payload.generation);
  if (Number.isFinite(generation) && generation < state.usbAutoconnectGeneration) return;
  if (Number.isFinite(generation)) state.usbAutoconnectGeneration = generation;

  if (Array.isArray(payload.drives)) applyUsbDevices(ctx, payload.drives);

  const selection = payload.selection || {};
  if (payload.selectionData) {
    if (selection.rootPath) state.usbRoot = selection.rootPath;
    state.usbRootConnected = true;
    applyUsbSelectionData(ctx, payload.selectionData, { interactive: false });
    if (selection.name) {
      state.usbDeviceName = selection.name;
      ctx.updateUsbNameBadge();
    }
  } else if (selection.rootPath) {
    // No selectionData means this is a plain state refresh, not a new
    // selection. Only a disconnected selection clears the USB-only views;
    // a connected one must keep the diagnostics/report already on screen.
    const name = selection.name || state.usbDeviceName || null;
    const rootChanged = state.usbRoot !== selection.rootPath;
    if (rootChanged || !selection.connected || !selection.valid) usbSelectionChanged(ctx);
    state.usbRoot = selection.rootPath;
    state.usbRootConnected = !!selection.connected;
    state.usbRootValid = !!selection.valid && !!selection.connected;
    state.usbDeviceName = name;
    state.usbNameTakenBy = null;
    ctx.updateUsbNameBadge();
    updateUsbRootText(ctx, state.usbRoot, state.usbRootValid);
    el.usbInitRow.classList.add("hidden");
    updateUsbConfigControlsVisibility(ctx);
    ctx.updateUsbSubNavDisabledState();
    ctx.updatePlaylistExportButtons();
  } else {
    state.usbRoot = null;
    state.usbRootConnected = false;
    state.usbRootValid = false;
    state.usbDeviceName = null;
    state.usbNameTakenBy = null;
    usbSelectionChanged(ctx);
    ctx.updateUsbNameBadge();
    updateUsbRootText(ctx, null, false);
    el.usbInitRow.classList.add("hidden");
    updateUsbConfigControlsVisibility(ctx);
    ctx.updateUsbSubNavDisabledState();
    ctx.updatePlaylistExportButtons();
  }
  // The connected chip depends on the selection, which may arrive after the
  // drive list, so re-render it once the selection state is settled.
  renderUsbRecentRoots(ctx);
  if (payload.statusNote) ctx.emitStatus(payload.statusNote);
}

export async function syncUsbAutoconnect(ctx) {
  try {
    const epoch = ctx.state.usbSelectionEpoch || 0;
    const data = await ctx.command("usb_autoconnect_snapshot");
    if ((ctx.state.usbSelectionEpoch || 0) !== epoch) return;
    applyUsbAutoconnectState(ctx, data);
  } catch (err) {
    console.warn("usb_autoconnect_snapshot failed:", err);
  }
}

// A manual refresh intent: asks the backend to rescan the drives now.
export async function refreshUsbAutoconnect(ctx) {
  try {
    const epoch = ctx.state.usbSelectionEpoch || 0;
    const data = await ctx.command("refresh_usb_drives");
    if ((ctx.state.usbSelectionEpoch || 0) !== epoch) return;
    applyUsbAutoconnectState(ctx, data);
  } catch (err) {
    console.warn("refresh_usb_drives failed:", err);
  }
}

export async function registerUsbAutoconnectEvents(ctx) {
  const { state } = ctx;
  await unregisterUsbAutoconnectEvents(ctx);
  if (ctx.isTauriRuntime()) {
    const listen = await ctx.getTauriEventListen();
    if (listen) {
      const unlisten = await listen("usb:drives-changed", (event) => {
        applyUsbAutoconnectState(ctx, event?.payload);
      });
      if (typeof unlisten === "function") state.unlistenUsbDrivesChanged = unlisten;
    }
  }
  await syncUsbAutoconnect(ctx);
}

export async function unregisterUsbAutoconnectEvents(ctx) {
  const { state } = ctx;
  const fn = state.unlistenUsbDrivesChanged;
  state.unlistenUsbDrivesChanged = null;
  if (typeof fn !== "function") return;
  try {
    await Promise.resolve(fn());
  } catch (err) {
    ctx.warn("Failed to unlisten usb drives event:", err);
  }
}
