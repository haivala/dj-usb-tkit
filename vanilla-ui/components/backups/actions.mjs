// USB DB backup snapshot list/restore/delete UI logic.

import { cloneTemplate, errorText } from "../../ui_utils.mjs";
import { t } from "../../ui_texts.mjs";

function showBackupsMessage(list, text) {
  const row = cloneTemplate(list.ownerDocument, "tplLogMessageRow");
  row.firstElementChild.textContent = text;
  list.replaceChildren(row);
}

export async function renderBackups(ctx) {
  const { state, el, command } = ctx;

  let data;
  try {
    data = await command("list_usb_backups", { usbRoot: state.usbRoot });
  } catch (err) {
    el.backupsSummary.textContent = t("ui-backups-load-failed");
    showBackupsMessage(el.backupsList, errorText(err));
    return;
  }
  applyBackups(ctx, data);
}

// A backups list as list_usb_backups, a restore or a delete answers it.
function applyBackups(ctx, data) {
  const { state, el } = ctx;
  const { items } = data;
  state.usbBackups = items;
  el.backupsSummary.textContent = data.summaryText;
  if (!items.length) {
    showBackupsMessage(el.backupsList, data.emptyText);
    return;
  }

  el.backupsList.replaceChildren(...items.map((item) => {
    const row = cloneTemplate(el.backupsList.ownerDocument, "tplBackupRow");
    row.dataset.timestamp = item.timestamp;
    row.querySelector(".event-log-time").textContent = item.timeText;
    row.querySelector(".event-log-source").textContent = item.reasonText;
    row.querySelector(".event-log-message").textContent = item.detailText;
    row.querySelectorAll("button").forEach((btn) => { btn.dataset.timestamp = item.timestamp; });
    return row;
  }));
}

// Confirm, then run `commandName` on the backup at `timestamp`. The backend's
// answer, or null when cancelled or failed (the list is then read again: some
// of its files may be gone).
async function runBackupCommand(ctx, timestamp, commandName, confirm) {
  const { state, command, openConfirmDialog, emitStatus } = ctx;
  if (!(await openConfirmDialog(confirm))) return null;
  let data;
  try {
    data = await command(commandName, { usbRoot: state.usbRoot, timestamp });
  } catch (err) {
    emitStatus(errorText(err));
    await renderBackups(ctx);
    return null;
  }
  emitStatus(data.statusText);
  return data;
}

const backupAt = (ctx, timestamp) => ctx.state.usbBackups.find((b) => b.timestamp === timestamp);

export async function restoreUsbBackup(ctx, timestamp) {
  const data = await runBackupCommand(ctx, timestamp, "restore_usb_backup", {
    title: t("ui-backups-restore-title"),
    message: backupAt(ctx, timestamp).restoreConfirmText,
    confirmLabel: t("ui-backups-restore")
  });
  if (!data) return;
  // The restored files may no longer match the diagnostics report, lists or
  // player menu on screen. The same drive is still selected, so the lists read
  // again when their page opens.
  ctx.clearUsbDiagnostics();
  ctx.usbContentChanged();
  ctx.applyPlaylistsState(data);
  await ctx.renderCurrentPlaylistTracksFromState();
  applyBackups(ctx, data.backups);
  // The restored databases get the check USB select runs, so Health &
  // Diagnostics and Edit order (which waits for it) follow them. The
  // status line still says what the restore did.
  await ctx.runUsbDiagnostics();
  ctx.emitStatus(data.statusText);
}

export async function deleteUsbBackup(ctx, timestamp) {
  const data = await runBackupCommand(ctx, timestamp, "delete_usb_backup", {
    title: t("ui-backups-delete-title"),
    message: backupAt(ctx, timestamp).deleteConfirmText,
    confirmLabel: t("ui-common-delete")
  });
  if (data) applyBackups(ctx, data.backups);
}
