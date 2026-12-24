import { t } from "../../ui_texts.mjs";
import { catchErr } from "../../ui_utils.mjs";
import { openRowColorPopover, rateRow } from "../shared/track_metadata_edits.mjs";
import { scrubRatioFromPointer } from "../../waveform.mjs";

// Resolve the track a row action/click targets, from the array the table
// currently shows (`controller.view`). Every rendered row carries both its
// position in that view (`data-index` on the control, `data-track-index` on
// the row) and a stable identity (`data-id` / `data-track-id`, the playlist
// entry on a playlist row). All four
// track-list views (library, app playlist, USB playlist, USB history) render
// `view` in exact order, so the index is the primary key; identity is the
// fallback for a row that was patched in place out of order.
export function resolveRowActionTrack(view, el) {
  const row = el.closest(".track-grid-row");
  const attrEl = el.closest("[data-index],[data-id]");

  const idx = Number(attrEl?.dataset.index ?? row?.dataset.trackIndex);
  if (Number.isInteger(idx) && idx >= 0 && idx < view.length) return view[idx];

  // The row's identity is its entry in a playlist, its track id elsewhere.
  // Prefer the row's own identity: an action control's data-id is the track
  // id, which is shared by repeated playlist occurrences.
  const id = row?.dataset.trackId ?? attrEl?.dataset.id;
  if (id) {
    return view.find((t) => t?.entryId === id || t?.id === id || t?.localTrackId === id) ?? null;
  }
  return null;
}

// What a click in a track list hit: the action control (null for a plain row
// click), its action, the row's playback key, and the track from the list's
// `view`.
export function rowActionAt(view, event) {
  const target = event.target.closest("[data-action]");
  const row = (target || event.target).closest(".track-grid-row");
  return {
    target,
    action: target?.dataset.action,
    rowKey: row?.dataset.playbackRow || null,
    track: resolveRowActionTrack(view, target || event.target),
  };
}

// Handles add / analyze / rate / colour / play / scrub track table actions; other actions are
// left to the caller.
export function handleTrackAction({ action, track, origin, target, event, rowKey, ctx }) {
  const {
    addTracksToCurrentPlaylist,
    analyzeSingleTrack,
    isTrackCurrentlyPlaying,
    stopPlaybackFromUi,
    playTrackFromOrigin,
  } = ctx;
  const { emitStatus } = ctx;

  if (action === "add-library" || action === "add-usb" || action === "add-history") {
    addTracksToCurrentPlaylist([track]).catch(catchErr(emitStatus));
    return;
  }

  if (action === "analyze-track") {
    analyzeSingleTrack(track).catch(catchErr(emitStatus, (error) => t("ui-common-analyze-failed", { error })));
    return;
  }

  if (action === "rate-track") {
    const star = event.target.closest("[data-rating]");
    if (star) void rateRow(ctx, track, star.dataset.rating);
    return;
  }

  if (action === "color-track") {
    openRowColorPopover(ctx, target, track);
    return;
  }

  if (action === "edit-track-detail") {
    // Tag the row's origin so the editor knows whether to edit the local
    // master (Library / app playlist) or the on-USB bundle directly. The row
    // is marked as last edited when the editor closes.
    ctx.openTrackDetail({ ...track, origin }, { rowKey }).catch(catchErr(emitStatus));
    return;
  }

  if (action === "play-library" || action === "play-usb" || action === "play-history") {
    if (isTrackCurrentlyPlaying(track, rowKey)) {
      stopPlaybackFromUi().catch(catchErr(emitStatus, (error) => t("ui-track-table-stop-failed", { error })));
      return;
    }
    const waveformEl = target.closest(".track-grid-row")?.querySelector(".waveform");
    playTrackFromOrigin(track, origin, { waveformEl, rowKey })
      .catch(catchErr(emitStatus, (error) => t("ui-common-playback-failed", { error })));
    return;
  }

  if (action === "scrub-play") {
    const waveformEl = target.closest(".waveform");
    const startRatio = scrubRatioFromPointer(event, waveformEl);
    playTrackFromOrigin(track, target.dataset.origin || origin, { startRatio, waveformEl, rowKey })
      .catch(catchErr(emitStatus, (error) => t("ui-common-playback-failed", { error })));
  }
}
