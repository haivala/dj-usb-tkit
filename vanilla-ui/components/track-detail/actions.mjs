// Opening the track-detail editor from the app: fetch a track's detail, open
// the editor (editor.mjs) on it, and save what it returns -- to the library,
// or to the USB and the library for a USB track.

import { createTrackDetailController } from "./editor.mjs";
import { saveLibraryMetadataEdits, saveUsbMetadataEdits } from "../shared/track_metadata_edits.mjs";
import { errorText } from "../../ui_utils.mjs";
import { markLastEditedRow } from "../track-list/track_table.mjs";
import { t } from "../../ui_texts.mjs";
import {
  STORAGE_KEY_CUE_START_ON_FIRST_BEAT,
  FRONTEND_DB_KEY_CUE_START_ON_FIRST_BEAT,
  STORAGE_KEY_CUE_BEATGRID_LEVEL,
  FRONTEND_DB_KEY_CUE_BEATGRID_LEVEL,
  STORAGE_KEY_CUE_QUANTIZE,
  FRONTEND_DB_KEY_CUE_QUANTIZE,
  STORAGE_KEY_CUE_METRONOME_MIX,
  FRONTEND_DB_KEY_CUE_METRONOME_MIX,
  STORAGE_KEY_CUE_FOLLOW_GRID,
  FRONTEND_DB_KEY_CUE_FOLLOW_GRID,
} from "../../settings_keys.mjs";
import { coverUrl } from "../track-list/track_rows.mjs";

/// The cue editor's remembered preferences, kept in app state and persisted
/// through the frontend settings.
export function createAppTrackDetailController(ctx) {
  return createTrackDetailController(ctx.el, {
    getStartOnFirstBeatPref: () => ctx.state.cueStartOnFirstBeat,
    setStartOnFirstBeatPref: (on) => {
      ctx.state.cueStartOnFirstBeat = on;
      ctx.persistSetting(STORAGE_KEY_CUE_START_ON_FIRST_BEAT, FRONTEND_DB_KEY_CUE_START_ON_FIRST_BEAT, on ? "1" : "0");
    },
    setPlaybackMetronome: (request) => ctx.command("set_playback_metronome", request),
    onClosed: (rowKey) => {
      if (rowKey) markLastEditedRow(ctx, rowKey);
    },
    getQuantizePref: () => ctx.state.cueQuantize,
    setQuantizePref: (on) => {
      ctx.state.cueQuantize = on;
      ctx.persistSetting(STORAGE_KEY_CUE_QUANTIZE, FRONTEND_DB_KEY_CUE_QUANTIZE, on ? "1" : "0");
    },
    getFollowGridPref: () => ctx.state.cueFollowGrid,
    setFollowGridPref: (on) => {
      ctx.state.cueFollowGrid = on;
      ctx.persistSetting(STORAGE_KEY_CUE_FOLLOW_GRID, FRONTEND_DB_KEY_CUE_FOLLOW_GRID, on ? "1" : "0");
    },
    getBeatgridLevelPref: () => ctx.state.cueBeatgridLevel,
    setBeatgridLevelPref: (level, { remember = false } = {}) => {
      ctx.state.cueBeatgridLevel = level;
      if (remember) {
        ctx.persistSetting(STORAGE_KEY_CUE_BEATGRID_LEVEL, FRONTEND_DB_KEY_CUE_BEATGRID_LEVEL, String(level));
      }
    },
    getMetronomeMixPref: () => ctx.state.cueMetronomeMix,
    setMetronomeMixPref: (mix, { remember = false } = {}) => {
      ctx.state.cueMetronomeMix = mix;
      if (remember) {
        ctx.persistSetting(STORAGE_KEY_CUE_METRONOME_MIX, FRONTEND_DB_KEY_CUE_METRONOME_MIX, String(mix));
      }
    },
  });
}

/// The editor's track detail from `commandName`, or null (and why, on the
/// status line) when it can't be read or the track has no detail waveform yet.
async function fetchTrackDetail(ctx, commandName, args) {
  let detail;
  try {
    detail = await ctx.command(commandName, args);
  } catch (err) {
    ctx.emitStatus(t("ui-track-detail-open-failed", { error: err.message }));
    return null;
  }
  if (!detail.detailWaveform) {
    ctx.emitStatus(t("ui-track-detail-analyze-first"));
    return null;
  }
  return detail;
}

/// After a save that also moves on (PageUp/PageDown): open the neighbouring
/// row's editor, the one after (`direction` 1) or before (-1) the saved one.
/// Rows outside the rendered window aren't reachable, so it stays put there.
function openSiblingTrackRow(ctx, rowKey, direction) {
  if (!rowKey) return;
  const rows = [...ctx.document.querySelectorAll(".track-grid-row")];
  const index = rows.findIndex((row) => row.dataset.playbackRow === rowKey);
  rows[index + direction]?.querySelector('[data-action="edit-track-detail"]')?.click();
}

/// Open the editor on `shown` (the track the view shows) with the backend's
/// `detail`. Resolves when the dialog closes: through `onSave`, which writes
/// the edits and reports whether they landed.
function openTrackDetailDialog(ctx, shown, detail, { coverSrc, rowKey, onSave }) {
  return ctx.trackDetailDialog.open({
    track: { ...shown, detailWaveform: detail.detailWaveform },
    firstBeatMs: detail.firstBeatMs,
    cues: detail.cues,
    durationMs: shown.durationMs,
    bpm: shown.bpm,
    key: shown.key,
    keyOptions: detail.keyOptions,
    maxHotCues: detail.maxHotCues,
    genre: detail.genre,
    rating: detail.rating,
    colorId: detail.colorId,
    releaseDate: detail.releaseDate,
    genreOptions: detail.genreOptions,
    coverSrc,
    rowKey,
    onSave,
  });
}

/// Save the editor's `payload`: the cue / beat-grid / BPM / key part with
/// `analysisCommand`, the genre / rating / colour / release-date part with
/// `saveMetadata`. A metadata-only edit leaves the analysis alone; a failed
/// analysis save stops there. True when everything requested was written: a
/// false keeps the editor open on the edits, so nothing is lost to a write the
/// device refused. A USB save's response can carry `cueWarning` (the device
/// came back without some of the memory cues): shown instead of the status,
/// and the save counts as failed so the editor stays open.
async function saveTrackDetailEdits(ctx, payload, { analysisCommand, analysisArgs, saveMetadata }) {
  const { emitStatus } = ctx;
  const metadataEdited = Object.keys(payload.metadataEdits || {}).length > 0;
  if (payload.analysisEdited || !metadataEdited) {
    try {
      const saved = await ctx.command(analysisCommand, analysisArgs);
      // The edited track's rows, and on a USB save the library track the
      // backend also wrote (it resolves that one itself) with the app
      // playlists holding it.
      ctx.showTrackRow(saved.track);
      ctx.showTrackRow(saved.localTrack);
      if (saved.cueWarning) {
        emitStatus(saved.cueWarning);
        return false;
      }
      emitStatus(saved.statusText);
    } catch (err) {
      emitStatus(errorText(err));
      return false;
    }
  }
  if (metadataEdited) {
    try {
      const saved = await saveMetadata(payload.metadataEdits);
      if (!payload.analysisEdited) emitStatus(saved.statusText);
    } catch (err) {
      emitStatus(errorText(err));
      return false;
    }
  }
  return true;
}

/// Open the editor for a track from a USB view (playlists or history): fetch the
/// detail straight off the on-device ANLZ bundle and, on Save, write the edit
/// onto that USB *and* into the local master. The USB must be connected — a
/// not-connected row is blocked here, never silently downgraded to local-only.
async function openUsbTrackDetail(ctx, track, { rowKey = null } = {}) {
  const { emitStatus, state } = ctx;

  if (!state.usbRootValid || !state.usbRoot) {
    emitStatus(t("ui-track-detail-connect-usb-first"));
    return;
  }
  const usbAnalysisPathRaw = track.usbAnalysisPathRaw;
  if (!usbAnalysisPathRaw) {
    emitStatus(t("ui-track-detail-analyze-first"));
    return;
  }

  const detail = await fetchTrackDetail(ctx, "get_usb_track_detail", {
    usbRoot: state.usbRoot,
    usbAnalysisPathRaw,
    usbMediaPathRaw: track.usbMediaPath || null,
  });
  if (!detail) return;
  // The root as opened: the editor can stay open while another stick is
  // selected, and the save must still go to this one.
  const usbRoot = state.usbRoot;

  const onSave = async (payload) => {
    // A running job blocks USB changes (an export, diagnostics, another
    // save): wait for it instead of dropping the edits.
    if (ctx.actionBlockedReason("usb")) {
      emitStatus(t("ui-track-detail-waiting-for-usb-job"));
      await ctx.whenActionUnblocked("usb");
    }
    return saveTrackDetailEdits(ctx, payload, {
      analysisCommand: "save_usb_track_analysis_edits",
      analysisArgs: {
        usbRoot,
        usbAnalysisPathRaw,
        usbMediaPathRaw: track.usbMediaPath,
        bpm: payload.gridEdited ? payload.bpm : null,
        key: payload.keyEdited ? payload.key : null,
        durationMs: track.durationMs,
        firstBeatMs: payload.gridEdited ? payload.firstBeatMs : null,
        cues: payload.cuesEdited ? payload.cues : null,
        localTrackId: track.localTrackId,
      },
      saveMetadata: (edits) => saveUsbMetadataEdits(ctx, [track], edits),
    });
  };
  const result = await openTrackDetailDialog(ctx, track, detail, {
    coverSrc: coverUrl(track),
    rowKey,
    onSave,
  });
  if (result?.direction) openSiblingTrackRow(ctx, rowKey, result.direction);
}

/// Open the editor for a track: resolve to a local id, fetch detail, and on Save
/// persist the edits.
export async function openTrackDetail(ctx, track, opts = {}) {
  if (track.origin === "usb") {
    return openUsbTrackDetail(ctx, track, opts);
  }

  let localId = null;
  try {
    localId = await ctx.resolveLocalTrackIdAsync(track);
  } catch {
    localId = null;
  }
  if (!localId) {
    ctx.emitStatus(t("ui-track-detail-analyze-first"));
    return;
  }

  const detail = await fetchTrackDetail(ctx, "get_track_detail", { trackId: localId });
  if (!detail) return;
  const result = await openTrackDetailDialog(ctx, detail.track, detail, {
    coverSrc: coverUrl(track),
    rowKey: opts.rowKey || null,
    onSave: (payload) =>
      saveTrackDetailEdits(ctx, payload, {
        analysisCommand: "save_track_analysis_edits",
        analysisArgs: {
          trackId: localId,
          firstBeatMs: payload.gridEdited ? payload.firstBeatMs : null,
          bpm: payload.gridEdited ? payload.bpm : null,
          key: payload.keyEdited ? payload.key : null,
          cues: payload.cues,
        },
        saveMetadata: (edits) => saveLibraryMetadataEdits(ctx, [localId], edits),
      }),
  });
  if (result?.direction) openSiblingTrackRow(ctx, opts.rowKey || null, result.direction);
}
