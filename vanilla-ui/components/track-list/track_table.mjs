import { mountRatingStars, renderRatingStars } from "../shared/track_metadata_edits.mjs";
import { formatBpm, formatBpmRange, applyAnalyzeButtonState } from "../../track_utils.mjs";
import { cloneTemplate } from "../../ui_utils.mjs";
import { renderWaveforms } from "../../waveform.mjs";
import { t } from "../../ui_texts.mjs";
import { attachCoverFallbackHandlers, coverElement, coverUrl } from "./track_rows.mjs";

// The BPM cell: the formatted value in a pill, with the backend's
// `bpmSourceText` (where the BPM came from) as its tooltip, or "-" before
// analysis. A grid whose tempo changes within the track stacks its range in
// the same pill -- lowest BPM over the average over the highest, the two ends
// smaller -- and says so in the tooltip: `bpm` is the average then.
export function fillBpmCell(cell, track) {
  const rangeText = formatBpmRange(track);
  const bpmText = rangeText || formatBpm(track.bpm);
  if (!bpmText) {
    cell.textContent = "-";
    return;
  }
  const pill = cloneTemplate(cell.ownerDocument, "tplBpmPill");
  if (!rangeText) {
    pill.textContent = bpmText;
    if (track.bpmSourceText) pill.dataset.tooltip = track.bpmSourceText;
    cell.replaceChildren(pill);
    return;
  }
  pill.classList.add("variable-bpm");
  pill.dataset.tooltip = t("ui-track-row-bpm-variable-tooltip", {
    min: formatBpm(track.bpmMin),
    max: formatBpm(track.bpmMax)
  });
  // The stack is read as the average; the tooltip tells the rest, so the two
  // ends stay out of the cell's text.
  const line = (className, text, small) => {
    const span = cell.ownerDocument.createElement("span");
    span.className = className;
    span.textContent = text;
    if (small) span.setAttribute("aria-hidden", "true");
    return span;
  };
  pill.replaceChildren(
    line("bpm-min", formatBpm(track.bpmMin), true),
    line("bpm-average", formatBpm(track.bpm)),
    line("bpm-max", formatBpm(track.bpmMax), true)
  );
  cell.replaceChildren(pill);
}

// The year cell: the release year, or blank.
export function fillYearCell(cell, track) {
  cell.textContent = track.year ? String(track.year) : "";
}

const RATING_LABELS = [
  "ui-rating-1-star-aria-label",
  "ui-rating-2-stars-aria-label",
  "ui-rating-3-stars-aria-label",
  "ui-rating-4-stars-aria-label",
  "ui-rating-5-stars-aria-label",
];

// The rating cell: its stars (`rating`, 0 to 5), or blank without a rating.
// A library track's (`mountEditableCells`) are the clickable five.
export function fillRatingCell(cell, track) {
  const rating = track.rating || 0;
  const stars = cell.querySelector(".track-detail-rating");
  if (stars) {
    renderRatingStars(stars, rating);
    return;
  }
  cell.textContent = "\u2605".repeat(rating);
  if (rating) cell.setAttribute("aria-label", t(RATING_LABELS[rating - 1]));
  else cell.removeAttribute("aria-label");
}

const COLOR_LABELS = [
  "ui-colour-pink",
  "ui-colour-red",
  "ui-colour-orange",
  "ui-colour-yellow",
  "ui-colour-green",
  "ui-colour-aqua",
  "ui-colour-blue",
  "ui-colour-purple",
];

// The colour cell: a dot in the track's colour (`colorId`, 1 to 8) with its
// name as the tooltip, or blank without one. A library track's
// (`mountEditableCells`) is a button, with an empty dot shown under the pointer.
export function fillColorCell(cell, track) {
  const button = cell.querySelector(".track-color-btn");
  if (!track.colorId && !button) {
    cell.replaceChildren();
    return;
  }
  const dot = cloneTemplate(cell.ownerDocument, "tplColorDot");
  const name = t(track.colorId ? COLOR_LABELS[track.colorId - 1] : "ui-common-colour");
  dot.dataset.color = String(track.colorId || 0);
  dot.dataset.tooltip = name;
  dot.setAttribute("aria-label", name);
  (button ?? cell).replaceChildren(dot);
}

// Rating and colour are set on a library or app playlist row itself. The stars
// stay out of the Tab order (five per row); the cue editor and Edit have them too.
function mountEditableCells(doc, ratingCell, colorCell) {
  const stars = cloneTemplate(doc, "tplTrackRating");
  mountRatingStars(stars);
  for (const star of stars.children) star.tabIndex = -1;
  ratingCell.append(stars);
  colorCell.append(cloneTemplate(doc, "tplTrackColorButton"));
}

// The cue editor button: enabled once the track is analyzed (`ready`) and
// its row has a waveform to edit on -- a reanalysis clears the waveform, so
// the button waits for the new one. `ready` is kept on the button, because
// live patches of USB rows get the library track, which has no USB analysis.
// `mark` (`track.editMark`, library tracks only): the track has cues or a beat
// grid set by hand; the button is lit, with the backend's number and tooltip.
export function setCueButtonState(button, { ready = button.dataset.cueReady === "true", hasWaveform, mark }) {
  button.dataset.cueReady = String(ready);
  const enabled = ready && hasWaveform;
  button.disabled = !enabled;
  button.classList.toggle("is-marked", !!mark);
  button.querySelector(".cue-count").textContent = mark?.countText ?? "";
  button.setAttribute("aria-label", mark?.tooltip ?? t("ui-track-row-edit-cues-aria-label"));
  button.dataset.tooltip = enabled
    ? mark?.tooltip ?? t("ui-track-row-edit-cues-tooltip")
    : t("ui-track-row-edit-cues-analyze-first-tooltip");
}

// The key cell. The backend sends the label in the user's key notation
// (`keyDisplay`, Classic or Camelot), the wheel colour group (`keyColor`,
// 0..11) and where the key came from (`keySourceText`, the pill's tooltip);
// this only renders them. `key` itself is the classic value the
// backend stores and exports.
export function fillKeyCell(cell, track) {
  const label = track.keyDisplay || track.key;
  if (!label) {
    cell.textContent = "-";
    return;
  }
  const pill = cloneTemplate(cell.ownerDocument, "tplKeyPill");
  pill.textContent = label;
  // `keyColor`: Option<u8>, the key's hue 0..11.
  if (track.keyColor != null) pill.classList.add(`key-pill--h${track.keyColor}`);
  if (track.keySourceText) pill.dataset.tooltip = track.keySourceText;
  cell.replaceChildren(pill);
}

// Whether a row has a waveform to draw: the backend's preview (entries of
// height, low, mid, high) with any height above zero.
export function trackHasWaveform(track) {
  const preview = track.waveformPreview;
  if (!preview) return false;
  for (let i = 0; i < preview.length; i += 4) if (preview[i] > 0) return true;
  return false;
}

export function transportIcon(doc, playing) {
  return cloneTemplate(doc, playing ? "tplIconStop" : "tplIconPlay");
}

// The source icon next to the checkbox (backend-owned `track.fileSource`, sent
// with an app playlist's rows): which icon, red when the track isn't
// available, and the tooltip.
function fillTrackSource(row, track) {
  const source = track.fileSource;
  const cell = row.querySelector(".td-select");
  if (!source || !cell) return;
  const icon = cloneTemplate(row.ownerDocument, source.kind === "usb" ? "tplTrackSourceUsb" : "tplTrackSourceLocal");
  icon.classList.toggle("is-missing", source.missing);
  icon.dataset.tooltip = source.tooltip;
  icon.setAttribute("aria-label", source.tooltip);
  cell.append(icon);
}

// The identities a rendered row is keyed by: `renderTrackId` names the track
// (its local id where one resolved), `rowTrackId` names this list row (its
// playlist entry where it has one). A track may sit in a playlist twice, so
// row-level keys must keep the copies apart.
export function trackRowIdentity(track, origin) {
  const renderTrackId = String(origin === "local" ? track.localTrackId || track.id : track.id);
  const rowTrackId = String(track.entryId || renderTrackId);
  return { renderTrackId, rowTrackId };
}

export function createTrackRow(ctx, track, options) {
  const { state } = ctx;
  const doc = ctx.document;
  const row = cloneTemplate(doc, "tplTrackRow");
  const cell = (name) => row.querySelector(`.td-${name}`);

  // Every row the backend sends has an id (`Track::id`, `UsbTrack::id`). A library row a
  // playlist add resolved without replacing it (a listed file) is known by its new local id.
  const { renderTrackId, rowTrackId } = trackRowIdentity(track, options.origin);
  const rowKey = `${options.origin || "unknown"}:${rowTrackId}`;
  const origin = options.origin || "usb";
  row.dataset.playbackRow = rowKey;
  row.dataset.trackId = rowTrackId;
  row.dataset.trackIndex = String(options.index);
  row.dataset.trackOrigin = options.origin || "unknown";

  const dragCell = cell("drag");
  if (!options.reservesDragColumn) {
    dragCell.remove();
  } else {
    const handle = dragCell.firstElementChild;
    if (options.usbOrderDragHandle) handle.dataset.usbOrderDragHandle = "";
    if (options.keepDragHandle) {
      delete handle.dataset.playlistTrackDragHandle;
      handle.draggable = false;
    } else if (!options.enableDragReorder) {
      if (options.dragDisabledTooltip) {
        handle.classList.add("disabled");
        handle.removeAttribute("draggable");
        delete handle.dataset.playlistTrackDragHandle;
        handle.dataset.tooltip = options.dragDisabledTooltip;
        handle.setAttribute("aria-label", options.dragDisabledTooltip);
      } else {
        handle.remove();
      }
    }
  }

  const checkbox = cell("select").firstElementChild;
  checkbox.dataset.id = rowTrackId;
  checkbox.checked = !!options.selectedIds?.has(rowTrackId);

  // The play button sits over the cover (see .cover-play).
  cell("cover").firstElementChild.prepend(coverElement(doc, coverUrl(track)));

  const transport = row.querySelector(".transport-btn");
  const playing = ctx.isTrackCurrentlyPlaying(track, rowKey);
  const label = t(playing ? "ui-track-row-stop" : "ui-common-play");
  transport.classList.toggle("is-playing", playing);
  Object.assign(transport.dataset, {
    action: options.secondaryActionType,
    index: String(options.index),
    id: renderTrackId,
    rowKey,
    origin,
    tooltip: label,
  });
  // The local id a USB row's playback resolves to (`updateTransportButtonsInDom`).
  if (track.localTrackId) transport.dataset.localTrackId = String(track.localTrackId);
  transport.setAttribute("aria-label", label);
  transport.append(transportIcon(doc, playing));

  const waveform = row.querySelector(".waveform");
  Object.assign(waveform.dataset, { index: String(options.index), id: renderTrackId, origin });
  const hasWaveform = trackHasWaveform(track);
  if (hasWaveform) {
    waveform.classList.add("waveform-canvas");
    waveform.dataset.peaks = (track.waveformPreview || []).join(",");
    waveform.prepend(cloneTemplate(doc, "tplWaveformCanvas"));
  }

  const cueButton = row.querySelector(".waveform-detail-btn");
  // Cue editing readiness is per-origin: local rows carry `analysisReady`;
  // USB rows (playlist/history) carry the serialized on-USB ANLZ path instead.
  const cueReady = options.origin === "usb" ? !!track.usbAnalysisPath : track.analysisReady;
  cueButton.dataset.index = String(options.index);
  cueButton.dataset.id = renderTrackId;
  setCueButtonState(cueButton, { ready: cueReady, hasWaveform, mark: track.editMark });

  row.querySelector(".track-title").textContent = track.title;
  row.querySelector(".track-artist").textContent = track.artist;
  fillTrackSource(row, track);
  cell("album").textContent = track.album ?? "";
  cell("genre").textContent = track.genre ?? "";
  fillYearCell(cell("year"), track);
  if (options.origin !== "usb") mountEditableCells(doc, cell("rating"), cell("color"));
  fillRatingCell(cell("rating"), track);
  fillColorCell(cell("color"), track);

  fillFormatCell(row.querySelector(".td-format"), track);
  cell("sampleRate").textContent = track.sampleRateText ?? "";
  cell("bitDepth").textContent = track.bitDepthText ?? "";
  cell("length").textContent = track.durationText ?? "";
  fillBpmCell(cell("bpm"), track);
  fillKeyCell(cell("key"), track);

  const [primary, analyze] = cell("action").querySelectorAll("button");
  primary.dataset.action = options.actionType;
  primary.dataset.index = String(options.index);
  primary.dataset.id = track.id;
  if (options.actionType === "remove-playlist-track") {
    const playlistName = state.playlists.find((p) => p.id === state.currentPlaylistId)?.name;
    primary.dataset.tooltip = playlistName
      ? t("ui-track-row-remove-from-tooltip", { playlist: playlistName })
      : t("ui-common-remove-from-playlist");
  } else {
    markAddBlocked(primary, track);
    setAddButtonState(primary, state.playlists.find((p) => p.id === state.currentPlaylistId));
  }
  primary.textContent = options.actionLabel;
  // Per-track analyze acts only on a local library copy, so USB playlist /
  // history rows don't get it.
  if (options.origin !== "usb") {
    analyze.dataset.id = renderTrackId;
    analyze.textContent = t(track.analysisReady ? "ui-common-reanalyze" : "ui-track-row-analyze");
    applyAnalyzeButtonState(state, analyze, renderTrackId, track.analysisReady);
  } else {
    analyze.remove();
  }

  return row;
}

// The skeleton row's shimmer cycle; matches the animation in styles.css.
const SKELETON_SHIMMER_MS = 1600;

// One row of a track table, at `options.index` in the whole list: the
// track's row, or a skeleton while its page isn't loaded (`track` undefined).
// Rows are striped by that index, not by DOM position, since the table only
// holds the rows around the viewport.
// A row's "+": enabled, and saying where it adds, only with an active
// `playlist` (as the header shows it). Also redrawn on rows already shown
// when the active playlist or the playlist list changes
// (`updateAddToPlaylistButtons`). Off for good on a track playlists don't
// take, with the backend's reason (`markAddBlocked`).
export function setAddButtonState(button, playlist) {
  const blocked = button.dataset.addBlocked;
  if (blocked !== undefined) {
    button.disabled = true;
    button.dataset.tooltip = blocked;
    return;
  }
  button.disabled = !playlist;
  button.dataset.tooltip = playlist
    ? t("ui-track-row-add-to-tooltip", { playlist: playlist.name })
    : t("ui-track-row-add-no-playlist-tooltip");
}

// Backend-owned `formatCompat.addBlocked`: the track's format can never go
// on a USB, so its "+" stays off and shows the format warning.
function markAddBlocked(button, track) {
  const compat = track.formatCompat;
  if (compat?.addBlocked) button.dataset.addBlocked = compat.warning ?? "";
}

export function buildTrackTableRow(ctx, track, options) {
  let row;
  if (!track) {
    row = cloneTemplate(ctx.document, "tplTrackRowSkeleton");
    // Join the shimmer where the rows already on screen are, not at its start.
    row.style.setProperty("--skeleton-phase", `${-(performance.now() % SKELETON_SHIMMER_MS)}ms`);
  } else {
    try {
      row = createTrackRow(ctx, track, options);
    } catch (error) {
      row = cloneTemplate(ctx.document, "tplTrackRowFallback");
      if (!options.reservesDragColumn) row.querySelector(".td-drag").remove();
      row.querySelector(".td-track").textContent = track.title;
      ctx.emitStatus(`Track render fallback used: ${error?.message || "unknown render error"}`);
    }
  }
  row.dataset.trackIndex = String(options.index);
  row.classList.toggle("is-alt", options.index % 2 === 1);
  return row;
}

export function renderEmptyTrackTable(ctx, tbody) {
  tbody.replaceChildren(cloneTemplate(tbody.ownerDocument, "tplTrackRowEmpty"));
}

// Mark the row the cue editor was just closed on (`is-last-edited`) in every
// list, and unmark the previous one.
export function markLastEditedRow(ctx, rowKey) {
  ctx.state.lastEditedRowKey = rowKey;
  for (const row of ctx.document.querySelectorAll(".track-grid-row")) {
    row.classList.toggle("is-last-edited", row.dataset.playbackRow === rowKey);
  }
}

// Wire up rows just put in the table: cover placeholders, transport state,
// waveforms. A rebuilt row of the playing track takes the playhead back --
// the row it had was dropped when it left the rendered window.
export async function finishTrackRows(ctx, rows) {
  const { state } = ctx;
  const waveforms = [];
  for (const row of rows) {
    attachCoverFallbackHandlers(row);
    ctx.updateTransportButtonsInDom(row);
    row.classList.toggle("is-last-edited", !!state.lastEditedRowKey && row.dataset.playbackRow === state.lastEditedRowKey);
    waveforms.push(...row.querySelectorAll(".waveform.waveform-canvas"));
    const playingHere = state.playbackActive
      && state.playbackRowKey
      && row.dataset.playbackRow === state.playbackRowKey
      && !state.activeWaveform?.isConnected;
    if (playingHere) {
      ctx.moveActiveWaveform(row.querySelector(".waveform"))
        .catch((err) => ctx.warn("Playhead re-attach failed:", err));
    }
  }
  await renderWaveforms(waveforms);
}

// The FMT cell: the format badge, then the track's transcodes. Also redraws a
// row already shown.
//
// Backend-owned `track.formatCompat` (see service::format_compat): the
// badge's text and tooltip (the file's details and its CDJ-compatibility
// warning) and the severity that picks its style.
//
// Backend-owned `track.exportFile` (an app playlist read for the selected
// USB): what export puts on that USB when it isn't the track's own file. The
// badge and its tooltip are then the backend's: the format that goes, and
// the track's own file as its source.
export function fillFormatCell(cell, track) {
  const badge = cell?.querySelector(".format-badge");
  if (!badge) return;
  badge.classList.remove("autofix", "warn", "export-convert");
  cell.querySelectorAll(".format-transcode").forEach((line) => line.remove());
  const { exportFile } = track;
  if (exportFile) {
    badge.textContent = exportFile.badge;
    badge.dataset.tooltip = exportFile.tooltip;
    badge.classList.toggle("export-convert", exportFile.kind === "convert");
    if (exportFile.kind === "refused") {
      badge.classList.add("warn");
      badge.textContent += " ⚠";
    }
  } else {
    const compat = track.formatCompat;
    if (compat.tooltip) badge.dataset.tooltip = compat.tooltip;
    else delete badge.dataset.tooltip;
    badge.textContent = compat.badge || "";
    if (compat.severity === "autofix" || compat.severity === "warn") {
      badge.classList.add(compat.severity);
      badge.textContent += compat.severity === "autofix" ? " ⟳" : " ⚠";
    }
  }
  appendTranscodeLines(badge, track);
}

// Backend-owned `track.transcodes` (the track's other files, made from the
// library): one small line each under the format badge, except the one
// export puts on the USB (`exported`), which the badge itself shows.
function appendTranscodeLines(badge, track) {
  // A library row's `transcodes`; a USB row has none.
  const transcodes = track.transcodes || [];
  const doc = badge.ownerDocument;
  for (const transcode of transcodes) {
    if (transcode.exported) continue;
    const line = cloneTemplate(doc, "tplFormatTranscode");
    line.textContent = transcode.badge;
    line.dataset.tooltip = transcode.tooltip;
    line.classList.toggle("outdated", transcode.outdated);
    badge.after(line);
    badge = line;
  }
}
