// Genre / rating / colour / release-date saves -- the cue editor's (one track) and
// the selection bar's Edit (many) -- and the track-table updates after them.
// Library and app-playlist tracks save by local id; USB playlist / history
// rows save to the stick (and the matched library tracks) by their media
// path. Each save answers with the saved tracks' whole rows, which the tables
// show as they are.

import { t, tCount } from "../../ui_texts.mjs";
import { createDialogLifecycle } from "./dialog_lifecycle.mjs";
import { showTracks } from "./transcodes.mjs";
import { catchErr, cloneTemplate, errorText, openPopover } from "../../ui_utils.mjs";

// The 1-5 star rating the cue editor and the selection bar's Edit share:
// `mountRatingStars` fills an empty radiogroup with the stars,
// `renderRatingStars` lights the stars up to `rating` (0 = none) and
// `toggledRating` is the rating a star click sets -- the current rating's own
// star clears it.
export function mountRatingStars(container) {
  container.replaceChildren(...cloneTemplate(container.ownerDocument, "tplRatingStars").children);
}

export function renderRatingStars(container, rating) {
  for (const star of container.querySelectorAll("[data-rating]")) {
    const n = Number(star.dataset.rating);
    star.classList.toggle("is-on", n <= rating);
    star.setAttribute("aria-checked", String(n === rating));
  }
}

export function toggledRating(current, clicked) {
  const n = Math.max(0, Math.min(5, Math.round(Number(clicked) || 0)));
  return n === current ? 0 : n;
}

// The colour dots the two share, "no colour" (0) first: `mountColorDots` fills
// an empty radiogroup, `renderColorDots` marks `colorId`'s dot (null: none of
// them, the tracks differ).
export function mountColorDots(container) {
  container.replaceChildren(...cloneTemplate(container.ownerDocument, "tplColorDots").children);
}

export function renderColorDots(container, colorId) {
  for (const dot of container.querySelectorAll("[data-color]")) {
    dot.setAttribute("aria-checked", String(Number(dot.dataset.color) === colorId));
  }
}

// The shape of a release date the editors send: YYYY, YYYY-MM or YYYY-MM-DD
// (month and day may have one digit). The backend checks it is a real date
// in range.
export const RELEASE_DATE_PATTERN = /^\d{4}(-\d{1,2}(-\d{1,2})?)?$/;

// A USB row as the save takes it: the on-stick path plus the row's library
// hints, as the cue editor has always sent them.
function usbEditTrack(row) {
  return {
    usbMediaPathRaw: row.usbMediaPath,
    localTrackId: row.localTrackId || null,
    title: row.title || null,
    artist: row.artist || null,
    album: row.album || null,
  };
}

// `edits`: { genre?, rating?, colorId?, releaseDate? } -- only the fields to change;
// an empty genre or release date clears it.
export async function saveLibraryMetadataEdits(ctx, trackIds, edits) {
  const saved = await ctx.command("save_track_metadata_edits", { trackIds, ...edits });
  showTracks(ctx, saved.tracks, saved.replaced);
  const ids = saved.tracks.map((track) => track.id);
  for (const ctl of [ctx.libraryTracksCtl, ctx.playlistTracksCtl]) ctl.followEdits(ids, edits);
  return saved;
}

// A rating or colour set on a library or app playlist row, saved at once. The
// row stays where it is, also in a list sorted by what changed.
function saveRowEdits(ctx, track, edits) {
  return saveLibraryMetadataEdits(ctx, [String(track.localTrackId || track.id)], edits)
    .then((saved) => ctx.emitStatus(saved.statusText))
    .catch(catchErr(ctx.emitStatus));
}

export function rateRow(ctx, track, clicked) {
  return saveRowEdits(ctx, track, { rating: toggledRating(track.rating || 0, clicked) });
}

// The colour dots under a row's colour cell (`anchor`): a click on one sets it.
// Escape, a press elsewhere or scrolling the list closes them.
export function openRowColorPopover(ctx, anchor, track) {
  const { document } = ctx;
  const pop = ctx.el.trackColorPopover;
  if (!pop.hidden) {
    pop.closePopover();
    return;
  }
  mountColorDots(pop);
  renderColorDots(pop, track.colorId || 0);
  const closePop = openPopover(pop, anchor);
  const onKey = (event) => {
    if (event.key !== "Escape") return;
    close();
    anchor.focus();
  };
  const close = () => {
    closePop();
    document.removeEventListener("keydown", onKey);
    document.removeEventListener("scroll", close, true);
  };
  pop.closePopover = close;
  document.addEventListener("keydown", onKey);
  document.addEventListener("scroll", close, true);
  pop.onclick = (event) => {
    const dot = event.target.closest("[data-color]");
    if (!dot) return;
    close();
    anchor.focus();
    const colorId = Number(dot.dataset.color);
    if (colorId !== (track.colorId || 0)) void saveRowEdits(ctx, track, { colorId });
  };
  pop.querySelector('[aria-checked="true"]').focus({ preventScroll: true });
}

export async function saveUsbMetadataEdits(ctx, rows, edits) {
  // A running job blocks USB changes (an export, diagnostics, another save):
  // wait for it instead of dropping the edits.
  if (ctx.actionBlockedReason("usb")) {
    ctx.emitStatus(t("ui-group-edit-waiting-for-usb-job"));
    await ctx.whenActionUnblocked("usb");
  }
  const saved = await ctx.command("save_usb_track_metadata_edits", {
    usbRoot: ctx.state.usbRoot,
    tracks: rows.map(usbEditTrack),
    ...edits,
  });
  // Every loaded row of these files, and the library tracks also written.
  for (const track of [...saved.tracks, ...saved.localTracks]) ctx.showTrackRow(track);
  return saved;
}

// The selection bar's Edit: what the selected tracks share (backend-owned,
// over the whole selection, not just loaded rows), the dialog, then one save
// for all of them.
export async function editTrackSelection(ctx, view, ids, rows) {
  const usb = view === "usbPlaylist" || view === "usbHistory";
  const summary = usb
    ? await ctx.command("get_usb_tracks_metadata_summary", {
      usbRoot: ctx.state.usbRoot,
      usbMediaPathsRaw: rows.map((row) => row.usbMediaPath).filter(Boolean),
    })
    : await ctx.command("get_tracks_metadata_summary", { trackIds: ids });
  const edits = await ctx.groupEditDialog.open(summary);
  if (!edits || !Object.keys(edits).length) return;
  try {
    const saved = usb
      ? await saveUsbMetadataEdits(ctx, rows, edits)
      : await saveLibraryMetadataEdits(ctx, ids, edits);
    ctx.emitStatus(saved.statusText);
  } catch (err) {
    ctx.emitStatus(errorText(err));
  }
}

// The Edit dialog. `open(summary)` shows each field's shared value, or
// "Mixed"; it resolves with only the fields the user changed (`{ genre?,
// releaseDate?, rating?, colorId? }`; an empty genre / release date clears it), or null
// on cancel.
export function createGroupEditDialogController(el, document) {
  const dialog = createDialogLifecycle(el.groupEditOverlay);
  const { close } = dialog;
  let touched = new Set();
  let rating = 0;
  let colorId = null;

  mountRatingStars(el.groupEditRating);
  const renderRating = () => renderRatingStars(el.groupEditRating, rating);
  mountColorDots(el.groupEditColor);

  function apply() {
    const edits = {};
    if (touched.has("genre")) edits.genre = el.groupEditGenre.value.trim();
    if (touched.has("releaseDate")) {
      const text = el.groupEditReleaseDate.value.trim();
      if (text && !RELEASE_DATE_PATTERN.test(text)) {
        el.groupEditReleaseDate.setAttribute("aria-invalid", "true");
        el.groupEditReleaseDate.focus();
        return;
      }
      edits.releaseDate = text;
    }
    if (touched.has("rating")) edits.rating = rating;
    if (touched.has("colorId")) edits.colorId = colorId;
    close(edits);
  }

  el.groupEditGenre.addEventListener("input", () => touched.add("genre"));
  el.groupEditReleaseDate.addEventListener("input", () => {
    touched.add("releaseDate");
    el.groupEditReleaseDate.removeAttribute("aria-invalid");
  });
  el.groupEditRating.addEventListener("click", (event) => {
    const star = event.target.closest("[data-rating]");
    if (!star) return;
    rating = toggledRating(rating, star.dataset.rating);
    touched.add("rating");
    el.groupEditRatingMixed.hidden = true;
    renderRating();
  });
  el.groupEditColor.addEventListener("click", (event) => {
    const dot = event.target.closest("[data-color]");
    if (!dot) return;
    colorId = Number(dot.dataset.color);
    touched.add("colorId");
    el.groupEditColorMixed.hidden = true;
    renderColorDots(el.groupEditColor, colorId);
  });
  el.groupEditApplyBtn.addEventListener("click", apply);
  el.groupEditCancelBtn.addEventListener("click", () => close(null));
  document.addEventListener("keydown", (event) => {
    if (!dialog.isOpen()) return;
    if (event.key === "Enter" && event.target?.tagName === "INPUT") {
      event.preventDefault();
      apply();
    }
  });

  return {
    isOpen: dialog.isOpen,
    close,
    open(summary) {
      close();
      touched = new Set();
      const { count } = summary;
      el.groupEditTitle.textContent = tCount("ui-group-edit-title-count", count);
      const list = el.groupEditGenreOptions;
      const { Option } = list.ownerDocument.defaultView;
      list.replaceChildren(...summary.genreOptions.map((name) => new Option(name)));
      const field = (input, shared, emptyHint = "") => {
        input.value = shared.mixed ? "" : shared.value ?? "";
        input.placeholder = shared.mixed ? t("ui-group-edit-mixed") : emptyHint;
        input.removeAttribute("aria-invalid");
      };
      field(el.groupEditGenre, summary.genre);
      field(el.groupEditReleaseDate, summary.releaseDate, t("ui-group-edit-release-date-placeholder"));
      rating = summary.rating.mixed ? 0 : summary.rating.value ?? 0;
      el.groupEditRatingMixed.hidden = !summary.rating.mixed;
      renderRating();
      colorId = summary.colorId.mixed ? null : summary.colorId.value;
      el.groupEditColorMixed.hidden = !summary.colorId.mixed;
      renderColorDots(el.groupEditColor, colorId);
      return dialog.open(el.groupEditGenre);
    },
  };
}
