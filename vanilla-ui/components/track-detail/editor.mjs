// Track-detail editor: cue points + beat-grid ("first beat") editing.
//
// This app targets CDJ playback directly, so a cue is just a position + name +
// colour. The list is capped at 8; on save each becomes a memory point + a
// hot-cue pad. The waveform is the full-detail PWV5 colour waveform with
// scroll-to-zoom (see editor_view.mjs, waveform_detail.mjs).
//
// "Start the playback on first beat" adds one more cue on top of those: the
// playback-start cue (`playbackStart: true`), a memory point only (no pad, no
// colour), never later than any hot cue, so the CDJ loads there instead of on
// cue A. With no cues at all the CDJ already starts at the first audio, so
// the toggle is then disabled and shown checked, purely informational.
//
// The pieces: cue_model.mjs (the cue and grid rules), undo_history.mjs,
// editor_view.mjs (the waveform area) and editor_panel.mjs (the controls).
// This file holds the editor's state and the edits on it.

import {
  RELEASE_DATE_PATTERN,
  mountColorDots,
  mountRatingStars,
  toggledRating,
} from "../shared/track_metadata_edits.mjs";
import { t } from "../../ui_texts.mjs";
import {
  nextColorId,
  fillBlankColors,
  createCueModel,
  hasOwnColor,
  newTempId,
  byPosition,
} from "./cue_model.mjs";
import { createUndoHistory } from "./undo_history.mjs";
import { createEditorView, DEFAULT_SPAN_MS } from "./editor_view.mjs";
import { createEditorPanel } from "./editor_panel.mjs";
import { attachCoverFallbackHandlers, coverElement } from "../track-list/track_rows.mjs";

const BPM_NUDGE_STEP = 0.01;

/// The beat grid, key and cues of a save payload, without genre, rating,
/// colour and release date.
function analysisPart({ genre: _genre, rating: _rating, colorId: _colorId, releaseDate: _releaseDate, ...analysis }) {
  return analysis;
}

export function createTrackDetailController(el, prefs = {}) {
  const {
    getStartOnFirstBeatPref = () => false,
    setStartOnFirstBeatPref = () => {},
    getBeatgridLevelPref = () => 35,
    setBeatgridLevelPref = () => {},
    getQuantizePref = () => true,
    setQuantizePref = () => {},
    getFollowGridPref = () => false,
    setFollowGridPref = () => {},
    // The native engine mixes the clicks into the track (`set_playback_metronome`).
    setPlaybackMetronome = () => Promise.resolve(),
    getMetronomeMixPref = () => 50,
    setMetronomeMixPref = () => {},
    // (rowKey) -> void  -- the editor closed; rowKey is the list row it was
    // opened from (null when not known)
    onClosed = () => {},
  } = prefs;
  if (el.trackDetailRating) mountRatingStars(el.trackDetailRating);
  if (el.trackDetailColor) mountColorDots(el.trackDetailColor);
  let resolveFn = null;
  let open = false;
  // The list row the editor was opened from (see `onClosed`).
  let openedRowKey = null;
  // While the editor is open it is the only usable part of the window: the
  // page it covers, the sidebar and the top bar are inert (they still update).
  let inertNodes = [];

  const working = {
    track: null,
    durationMs: 0,
    bpm: null,
    key: null,
    // The key picker's `{ label, keys }` groups, from the backend's track detail.
    keyGroups: [],
    // How many hot cues the editor offers (its A–H slots), from the backend's track detail.
    maxHotCues: 0,
    genre: null,
    rating: 0, // stars, 0 (none) to 5
    colorId: 0, // 0 (none) to 8
    releaseDate: null, // YYYY, YYYY-MM or YYYY-MM-DD, or null for none
    // Existing genres the genre field suggests, from the backend's track detail.
    genreOptions: [],
    firstBeatMs: null,
    cues: [],
    view: { startMs: 0, endMs: 0 },
    bytes: null, // decoded PWV5 Uint8Array
    waveNorm: null, // whole-track {lo, hi} amplitude reference (fixed across zoom)
    draggingTempId: null, // cue whose marker is being dragged on the waveform
    selectedTempId: null, // the cue ←/→ moves: last added, clicked, dragged or jumped to
  };
  const openListeners = [];
  // The save payload as opened; anything else is an unsaved edit.
  let openedPayloadJson = "";
  // Its cue list alone: a save that didn't edit cues leaves a USB's cues as
  // they are (see `cuesEdited`).
  let openedCuesJson = "";
  // The analysis part (beat grid, key, cues) and the genre / rating / colour /
  // release date as opened: each is saved only when it changed (see `analysisEdited`).
  let openedAnalysisJson = "";
  let openedKey = null;
  let openedGridJson = "";
  let openedGenre = null;
  let openedRating = 0;
  let openedColorId = 0;
  let openedReleaseDate = null;

  let dragSeq = 0;
  let nudgeSeq = 0;
  // The caller's save writer, and whether one is running: the dialog closes on
  // its success, never before it, so a failed write keeps the edits on screen.
  let saveHandler = null;
  let saving = false;
  // Bumped by every open, so a save that finishes late can't close a newer one.
  let openSeq = 0;
  // Metronome: off on every open (a sound should never start by surprise).
  const metronome = { on: false, sent: "" };

  const model = createCueModel(working, { getFollowGridPref });
  const {
    hotCues, withoutStartCue, startCue, orderedCues, memoryCues, positionFree,
    enforceStartOrder, addStartCue, beatIntervalMs, hasGrid, snapToBeat, gridBefore,
    moveCuesWithGrid,
  } = model;
  const view = createEditorView({ el, working, model, isOpen: () => open, getBeatgridLevelPref });
  const panel = createEditorPanel({
    el, working, model, metronome,
    prefs: { getQuantizePref, getFollowGridPref, getMetronomeMixPref },
  });

  function setPageInert(on) {
    for (const node of inertNodes) node.inert = false;
    inertNodes = [];
    if (!on) return;
    const doc = el.trackDetailView.ownerDocument;
    inertNodes = [
      doc.querySelector("main > .panel.active"),
      el.navSidebar,
      el.sidebarExpandBtn,
      doc.querySelector(".topbar"),
    ].filter(Boolean);
    for (const node of inertNodes) node.inert = true;
  }

  // --- Undo/redo ---------------------------------------------------------

  const history = createUndoHistory({
    snapshot: () => JSON.stringify({
      bpm: working.bpm,
      key: working.key,
      genre: working.genre,
      rating: working.rating,
      colorId: working.colorId,
      releaseDate: working.releaseDate,
      firstBeatMs: working.firstBeatMs,
      cues: working.cues,
    }),
    restore(json) {
      const s = JSON.parse(json);
      working.bpm = s.bpm;
      working.key = s.key;
      working.genre = s.genre;
      working.rating = s.rating;
      working.colorId = s.colorId;
      working.releaseDate = s.releaseDate;
      working.firstBeatMs = s.firstBeatMs;
      working.cues = s.cues;
      working.draggingTempId = null;
      if (!working.cues.some((c) => c.tempId === working.selectedTempId)) {
        working.selectedTempId = null;
      }
    },
    onChange: () => renderUndo(),
  });
  const { mutate } = history;

  function renderUndo() {
    el.trackDetailUndo.disabled = !history.canUndo();
    el.trackDetailRedo.disabled = !history.canRedo();
  }

  /// Whether this placement snaps: Quantize on, unless Shift (`free`) is held;
  /// Quantize off, only with Shift.
  function snaps(free) {
    return hasGrid() && getQuantizePref() !== !!free;
  }

  /// A new cue's position: `positionMs`, or the playhead without one; on the
  /// nearest beat when it snaps; within the track. At a running playhead it
  /// snaps with Quantize off too: the playhead is ahead of what is heard by the
  /// output's delay.
  function placementMs(positionMs, free) {
    const given = Number.isFinite(positionMs);
    let ms = given ? positionMs : view.currentPositionMs();
    const forced = !given && hasGrid() && !getQuantizePref() && view.isPlaying();
    if (forced || snaps(free)) ms = snapToBeat(ms);
    return Math.max(0, Math.min(working.durationMs, Math.round(ms)));
  }

  // --- Metronome -----------------------------------------------------------

  /// Tell the engine the metronome state and grid whenever either changes
  /// (toggle, BPM/first-beat edits, undo, open/close). The clicks are mixed
  /// into the track's own samples, so they sit exactly on the heard beat.
  function syncMetronome() {
    const request = {
      enabled: open && metronome.on && hasGrid(),
      firstBeatMs: working.firstBeatMs ?? 0,
      bpm: working.bpm ?? 0,
      mix: getMetronomeMixPref() / 100,
    };
    const key = JSON.stringify(request);
    if (key === metronome.sent) return;
    metronome.sent = key;
    Promise.resolve(setPlaybackMetronome(request)).catch(() => {});
  }

  function render() {
    if (!open) return;
    panel.renderFields();
    view.renderView();
    panel.renderCueList();
    panel.renderStartChoice();
    panel.renderHint();
    panel.renderTools();
    renderUndo();
    syncMetronome();
  }

  const api = {
    isOpen: () => open,
    getWorking: () => working,
    getView: () => ({ ...working.view }),
    isPlaying: view.isPlaying,
    isPaused: view.isPaused,
    isPlayheadLocked: view.playheadLocked,
    currentPositionMs: view.currentPositionMs,
    render,
    beatIntervalMs,
    viewRatioToTrackRatio: view.viewRatioToTrackRatio,
    setView: view.setView,
    zoomAt: view.zoomAt,
    centerViewAtRatio: view.centerViewAtRatio,
    stoppedAtTrackEnd: view.stoppedAtTrackEnd,
    notePlaybackStarted: view.notePlaybackStarted,
    setPlayheadDrag: view.setPlayheadDrag,

    fitView() {
      view.setView(0, working.durationMs || DEFAULT_SPAN_MS);
    },

    /// Called after every open, once the editor is shown.
    onOpened(listener) {
      openListeners.push(listener);
    },

    setFirstBeatMs(ms) {
      mutate(null, () => {
        const before = gridBefore();
        const clamped = Math.max(0, Math.round(Number(ms) || 0));
        working.firstBeatMs = working.durationMs
          ? Math.min(clamped, working.durationMs - 1)
          : clamped;
        // Before the start-cue rule below: an untouched start cue sits on
        // the first beat either way, and must not move twice.
        moveCuesWithGrid(before);
        // An untouched playback-start cue follows the first beat (not onto
        // a memory cue: then it stays put until the first beat moves on).
        const start = startCue();
        if (start?.followsFirstBeat && positionFree(start, working.firstBeatMs)) {
          start.positionMs = working.firstBeatMs;
          enforceStartOrder();
        }
      });
      render();
    },

    nudgeFirstBeat(direction) {
      const interval = beatIntervalMs();
      if (!interval) return;
      const base = working.firstBeatMs == null ? 0 : working.firstBeatMs;
      api.setFirstBeatMs(base + direction * interval);
    },

    setBpm(bpm) {
      const parsed = Number.parseFloat(bpm);
      if (!Number.isFinite(parsed) || parsed <= 0) return;
      mutate(null, () => {
        const before = gridBefore();
        working.bpm = Math.max(0.01, Math.round(Math.min(999, parsed) * 100) / 100);
        moveCuesWithGrid(before);
      });
      render();
    },

    /// ×2 / ÷2: fix a half- or double-tempo analysis in one step.
    scaleBpm(factor) {
      if (working.bpm == null) return;
      api.setBpm(working.bpm * factor);
    },

    nudgeBpm(direction) {
      const base = working.bpm == null ? 0 : working.bpm;
      api.setBpm(base + direction * BPM_NUDGE_STEP);
    },

    setKey(key) {
      const trimmed = key.trim();
      mutate(null, () => {
        working.key = trimmed ? trimmed.slice(0, 16) : null;
      });
      render();
    },

    setGenre(genre) {
      const trimmed = genre.trim();
      mutate(null, () => {
        working.genre = trimmed ? trimmed.slice(0, 64) : null;
      });
      render();
    },

    /// Set the release date from the field's text: YYYY, YYYY-MM or
    /// YYYY-MM-DD, or empty for none. Anything else puts the field back to
    /// the current date (the backend checks it is a real date in range on
    /// save).
    setReleaseDate(text) {
      const trimmed = text.trim();
      if (trimmed && !RELEASE_DATE_PATTERN.test(trimmed)) {
        el.trackDetailReleaseDate.value = working.releaseDate || "";
        return;
      }
      mutate(null, () => {
        working.releaseDate = trimmed || null;
      });
      render();
    },

    /// Set the star rating; the current rating's own star clears it.
    setRating(stars) {
      mutate(null, () => {
        working.rating = toggledRating(working.rating, stars);
      });
      render();
    },

    setColor(colorId) {
      mutate(null, () => {
        working.colorId = colorId;
      });
      render();
    },

    /// Step to the next/previous key option. A current value outside the
    /// list (a legacy/non-canonical stored key) jumps onto the nearest end
    /// instead of stepping relative to a position it doesn't have.
    nudgeKey(direction) {
      const options = panel.keyOptions();
      const count = options.length;
      if (!count) return;
      const index = working.key == null ? -1 : options.indexOf(working.key);
      const nextIndex = index === -1
        ? (direction > 0 ? 0 : count - 1)
        : (index + direction + count) % count;
      api.setKey(options[nextIndex]);
    },

    /// Add a cue. With an explicit `positionMs` it lands there (double-click on
    /// the waveform); with no argument it lands at the current playhead ("+ Hot cue"),
    /// or where playback was paused.
    /// Name and colour default to "Cue N" / a palette colour no other cue on the
    /// track has (see `nextColorId`) — assigned once at creation, never
    /// renumbered later, and always user-editable afterward.
    /// The first cue on a track also applies the remembered "Start the
    /// playback on first beat" setting.
    /// Where it lands: see `placementMs`.
    /// On a memory cue it turns that one into the hot cue (a hot cue is a
    /// memory point too), keeping its name and colour if it had them.
    addCue(positionMs, { free = false } = {}) {
      const ordinal = hotCues().length;
      if (ordinal >= working.maxHotCues) return null;
      const cue = {
        tempId: newTempId(),
        positionMs: placementMs(positionMs, free),
        colorId: nextColorId(working.cues),
        name: `Cue ${ordinal + 1}`,
        playbackStart: false,
        memory: false,
      };
      const memory = working.cues.find((c) => c.memory && c.positionMs === cue.positionMs);
      if (memory) {
        if (memory.name) cue.name = memory.name;
        if (hasOwnColor(memory)) cue.colorId = memory.colorId;
      }
      mutate(null, () => {
        if (memory) working.cues = working.cues.filter((c) => c !== memory);
        working.cues.push(cue);
        if (ordinal === 0 && getStartOnFirstBeatPref()) addStartCue();
        enforceStartOrder();
      });
      working.selectedTempId = cue.tempId;
      render();
      return cue;
    },

    /// Add a memory cue at `positionMs`, or at the playhead ("+" or M), unnamed
    /// and coloured like a hot cue unless `colorId` says otherwise, and select
    /// it. The first one also adds the playback-start cue on the first beat.
    /// Where it lands: see `placementMs`. Null when another cue already sits exactly there.
    addMemoryCue(positionMs, { free = false, colorId = null } = {}) {
      const cue = {
        tempId: newTempId(),
        positionMs: placementMs(positionMs, free),
        colorId: colorId ?? nextColorId(working.cues),
        name: "",
        playbackStart: false,
        memory: true,
      };
      if (!positionFree(cue, cue.positionMs)) return null;
      const first = !memoryCues().length;
      mutate(null, () => {
        working.cues.push(cue);
        // The first memory cue always brings the playback-start cue: with
        // memory cues the CDJ loads on the earliest memory point, so the
        // start is set explicitly (on the first beat).
        if (first) addStartCue();
      });
      working.selectedTempId = cue.tempId;
      render();
      return cue;
    },

    /// ◀ ▶: select the previous / next memory cue, like a CDJ's CUE/LOOP
    /// CALL. From the selected memory cue, or with none selected from the
    /// playhead. Returns the cue (the caller plays from it), or null.
    stepMemoryCue(direction) {
      const memory = memoryCues();
      const selected = memory.find((c) => c.tempId === working.selectedTempId);
      const from = selected ? selected.positionMs : view.currentPositionMs();
      // From the playhead, one exactly there counts as the next.
      const cue = direction > 0
        ? memory.find((c) => (selected ? c.positionMs > from : c.positionMs >= from))
        : memory.filter((c) => c.positionMs < from).pop();
      if (!cue) return null;
      api.selectCue(cue.tempId);
      return cue;
    },

    hotCueCount: () => hotCues().length,

    /// The "Q" toggle (remembered): snap new and dragged cues to the grid.
    toggleQuantize() {
      setQuantizePref(!getQuantizePref());
      panel.renderTools();
    },

    /// The "cues follow grid" toggle (remembered): BPM and first-beat edits
    /// move every cue with the grid instead of leaving it in place.
    toggleFollowGrid() {
      setFollowGridPref(!getFollowGridPref());
      panel.renderTools();
    },

    /// The metronome toggle: the engine clicks on the grid while playing.
    toggleMetronome() {
      metronome.on = !metronome.on;
      panel.renderTools();
      syncMetronome();
    },

    /// Only toggles classes: re-rendering the list would destroy a name
    /// input being focused, or the swatch a colour popover is anchored to.
    /// The memory-cue slot shows the selected memory cue, so it re-renders
    /// when the selection changes (never while its own name is being typed:
    /// that keeps the same selection).
    selectCue(tempId) {
      if (!working.cues.some((c) => c.tempId === tempId)) return;
      const changed = working.selectedTempId !== tempId;
      working.selectedTempId = tempId;
      for (const host of [el.trackDetailCueMarkers, el.trackDetailCueList, el.trackDetailStartCue]) {
        for (const node of host?.querySelectorAll("[data-temp-id]") || []) {
          node.classList.toggle("is-selected", node.dataset.tempId === tempId);
        }
      }
      if (changed) panel.renderMemorySlot();
    },

    /// Hot cue by letter order (0 = A); null when there is no such cue.
    hotCueAt(index) {
      return hotCues().sort(byPosition)[index] || null;
    },

    /// ←/→: move the selected cue one beat (onto the next grid line with
    /// Quantize on), or a fine step with `fine` (Shift) or without a grid.
    /// Each press is an undo step; a held key's auto-repeat joins its press.
    nudgeSelectedCue(direction, { fine = false, repeat = false } = {}) {
      const cue = working.cues.find((c) => c.tempId === working.selectedTempId);
      if (!cue) return false;
      if (!repeat) nudgeSeq += 1;
      const target = model.nudgedPositionMs(cue, direction, { fine, quantize: getQuantizePref() });
      if (!positionFree(cue, target)) return true;
      mutate(`nudge:${nudgeSeq}`, () => {
        cue.positionMs = target;
        if (cue.playbackStart) cue.followsFirstBeat = false;
        enforceStartOrder();
      });
      render();
      return true;
    },

    canUndo: history.canUndo,

    undo() {
      if (!history.undo()) return false;
      render();
      return true;
    },

    redo() {
      if (!history.redo()) return false;
      render();
      return true;
    },

    /// The "Beat grid" slider (0-100): how strongly the grid shows over the
    /// waveform. `remember` saves it (on release, not every drag step).
    setBeatgridLevel(value, { remember = false } = {}) {
      const n = Number(value);
      const level = Number.isFinite(n) ? Math.max(0, Math.min(100, Math.round(n))) : 35;
      setBeatgridLevelPref(level, { remember });
      view.renderBeatgrid();
    },

    /// The metronome "Mix" slider (0-100): music only, both at full level at
    /// 50, clicks only. Applies live while playing; `remember` saves it (on
    /// release, not every drag step).
    setMetronomeMix(value, { remember = false } = {}) {
      const n = Number(value);
      const mix = Number.isFinite(n) ? Math.max(0, Math.min(100, Math.round(n))) : 50;
      setMetronomeMixPref(mix, { remember });
      panel.renderTools();
      syncMetronome();
    },

    /// The "Playback starts at" choice: First beat adds the playback-start
    /// cue, First cue removes it (only while the track has cues). `remember`
    /// makes it the setting applied to the next track's first cue.
    setStartOnFirstBeat(on, { remember = false } = {}) {
      if (!withoutStartCue().length) {
        render();
        return;
      }
      if (remember) setStartOnFirstBeatPref(!!on);
      mutate(null, () => {
        if (on) addStartCue();
        else working.cues = withoutStartCue();
      });
      render();
    },

    addCueAtRatio(ratio, opts) {
      return api.addCue(Math.max(0, Math.min(1, ratio)) * working.durationMs, opts);
    },

    /// Rename-only: mutates data without re-rendering the cue list DOM, so the
    /// `<input>` the user is typing into is never destroyed/recreated (that was
    /// causing focus loss after every keystroke). Nothing else on screen depends
    /// on a cue's name while it's being edited.
    renameCue(tempId, name) {
      const cue = working.cues.find((c) => c.tempId === tempId);
      if (cue) mutate(`name:${tempId}`, () => { cue.name = name; });
    },

    updateCue(tempId, patch) {
      const cue = working.cues.find((c) => c.tempId === tempId);
      if (!cue) return;
      mutate(null, () => {
        Object.assign(cue, patch);
        enforceStartOrder();
      });
      render();
    },

    /// Drag a cue marker: move the cue to a view-relative ratio (0..1, clamped
    /// to the visible window). Only the markers + cue list re-render — the
    /// waveform canvas is untouched, so this is cheap enough to call on every
    /// pointermove. With Quantize on it snaps to the nearest beat; `free`
    /// (Shift) inverts that. One drag is one undo step.
    moveCueToViewRatio(tempId, ratio, { free = false } = {}) {
      const cue = working.cues.find((c) => c.tempId === tempId);
      if (!cue) return;
      const dur = working.durationMs;
      let ms = working.view.startMs + Math.max(0, Math.min(1, ratio)) * view.viewSpanMs();
      if (snaps(free)) ms = snapToBeat(ms);
      const target = Math.max(0, Math.min(dur, Math.round(ms)));
      // Onto another cue's spot it isn't allowed: stay at the last allowed one.
      if (!positionFree(cue, target)) return;
      mutate(`drag:${dragSeq}`, () => {
        cue.positionMs = target;
        // Dragging the start cue pins it (no more following the first beat);
        // it stops at the first hot cue, and a hot cue dragged before it pushes it.
        if (cue.playbackStart) cue.followsFirstBeat = false;
        enforceStartOrder();
      });
      view.renderMarkers();
      panel.renderCueList();
      panel.renderStartChoice();
    },

    setDraggingCue(tempId) {
      working.draggingTempId = tempId || null;
      if (tempId) {
        dragSeq += 1;
        api.selectCue(tempId);
      }
      view.renderMarkers();
    },

    deleteCue(tempId) {
      mutate(null, () => {
        working.cues = working.cues.filter((c) => c.tempId !== tempId);
        enforceStartOrder();
      });
      if (!working.cues.some((c) => c.tempId === working.selectedTempId)) {
        working.selectedTempId = null;
      }
      render();
    },

    close(result) {
      if (!open) return;
      open = false;
      saving = false;
      saveHandler = null;
      el.trackDetailSaveBtn.disabled = false;
      el.trackDetailSaveBtn.removeAttribute("aria-busy");
      metronome.on = false;
      syncMetronome();
      el.trackDetailView.hidden = true;
      setPageInert(false);
      el.trackDetailColorPopover.hidden = true;
      view.stop();
      onClosed(openedRowKey);
      openedRowKey = null;
      const resolver = resolveFn;
      resolveFn = null;
      if (resolver) resolver(result || null);
    },

    /// Save through the caller's writer and close only when it reports
    /// success. A failed write (a pulled stick, a page the device refuses)
    /// leaves the editor and its edits as they are, to retry or copy.
    /// `direction` rides along in the close result for a save that also moves
    /// on to the neighbouring track (PageUp/PageDown).
    async save({ direction = 0 } = {}) {
      if (!open || saving || !saveHandler) return;
      const seq = openSeq;
      saving = true;
      const button = el.trackDetailSaveBtn;
      button.disabled = true;
      button.setAttribute("aria-busy", "true");
      let saved = false;
      try {
        saved = await saveHandler(api.savePayload());
      } catch {
        // The writer reports its own failures on the status line; a throw
        // still must not close the editor or escape as a rejection.
        saved = false;
      } finally {
        saving = false;
        button.disabled = false;
        button.removeAttribute("aria-busy");
      }
      if (saved && open && seq === openSeq) api.close(direction ? { direction } : null);
    },

    open({
      track,
      firstBeatMs,
      cues,
      durationMs,
      bpm,
      key,
      keyOptions: keyGroups,
      maxHotCues,
      genre,
      rating,
      colorId,
      releaseDate,
      genreOptions,
      coverSrc,
      rowKey,
      onSave = null,
    }) {
      if (open) api.close(null);
      open = true;
      openSeq += 1;
      saveHandler = onSave;
      openedRowKey = rowKey;
      // The backend's `TrackDetail`, read as typed: `None` fields arrive as null.
      working.track = track;
      working.bytes = null;
      working.waveNorm = null;
      working.durationMs = durationMs ?? 0;
      working.bpm = bpm;
      working.key = key;
      working.keyGroups = keyGroups;
      working.maxHotCues = maxHotCues;
      working.genre = genre;
      working.rating = rating;
      working.colorId = colorId;
      working.releaseDate = releaseDate;
      working.genreOptions = genreOptions;
      working.firstBeatMs = firstBeatMs;
      working.draggingTempId = null;
      working.selectedTempId = null;
      history.reset();
      metronome.on = false;
      // The backend sends the cues already valid (capped, coloured, the
      // start cue first and never after a hot cue); only the editor's own
      // fields are added here. Blank colours still fill in, in case a
      // backend or fixture leaves one, so the list never shows two of a kind.
      working.cues = fillBlankColors(
        cues.map((c) => ({
          tempId: newTempId(),
          positionMs: c.positionMs,
          colorId: c.colorId,
          name: c.name || "",
          playbackStart: c.playbackStart,
          memory: c.memory,
        })),
      );
      const start = startCue();
      if (start) start.followsFirstBeat = start.positionMs === working.firstBeatMs;
      view.start();

      const shown = working.track;
      el.trackDetailTitle.textContent = shown.title;
      el.trackDetailSubtitle.textContent = [shown.artist, shown.album].filter(Boolean).join(" · ");
      el.trackDetailRevealBtn.hidden = !shown.filePath;
      el.trackDetailRevealBtn.dataset.tooltip = t("ui-track-detail-reveal-tooltip", { path: shown.filePath });
      el.trackDetailCover.replaceChildren(coverElement(el.trackDetailCover.ownerDocument, coverSrc));
      attachCoverFallbackHandlers(el.trackDetailCover);
      el.trackDetailView.hidden = false;
      setPageInert(true);
      render();
      view.shown();

      el.trackDetailSaveBtn.focus();
      const opened = api.toSavePayload();
      openedPayloadJson = JSON.stringify(opened);
      openedCuesJson = JSON.stringify(opened.cues);
      openedAnalysisJson = JSON.stringify(analysisPart(opened));
      openedKey = opened.key;
      openedGridJson = JSON.stringify([opened.bpm, opened.firstBeatMs]);
      openedGenre = opened.genre;
      openedRating = opened.rating;
      openedColorId = opened.colorId;
      openedReleaseDate = opened.releaseDate;
      for (const listener of openListeners) listener();

      return new Promise((resolve) => {
        resolveFn = resolve;
      });
    },

    /// True once BPM, key, first beat, the cues, genre, rating, colour or release date differ from
    /// what was opened (view state like zoom or the beat-grid slider doesn't
    /// count).
    hasUnsavedChanges() {
      return open && JSON.stringify(api.toSavePayload()) !== openedPayloadJson;
    },

    /// True once the cue list differs from what was opened. A USB save sends
    /// no cues otherwise, so a BPM/key/first-beat edit can't rewrite cues the
    /// editor can't represent (e.g. rekordbox memory cues).
    cuesEdited() {
      return JSON.stringify(api.toSavePayload().cues) !== openedCuesJson;
    },

    /// True once the key differs from what was opened. A save sends no key
    /// otherwise, so the stored key keeps its notation (a rekordbox stick's
    /// Camelot `9A` stays as it is).
    keyEdited() {
      return api.toSavePayload().key !== openedKey;
    },

    /// True once the BPM or the first beat differs from what was opened. A
    /// save sends neither otherwise, so a stick's beat grid and tempo are not
    /// rebuilt (a rekordbox grid stays byte for byte). A grid edit sends both:
    /// the device grid is rebuilt from the BPM and the anchor together.
    gridEdited() {
      const { bpm, firstBeatMs } = api.toSavePayload();
      return JSON.stringify([bpm, firstBeatMs]) !== openedGridJson;
    },

    /// True once BPM, key, first beat or the cues differ from what was
    /// opened. A save without such an edit writes only the genre / rating /
    /// colour / release date.
    analysisEdited() {
      return JSON.stringify(analysisPart(api.toSavePayload())) !== openedAnalysisJson;
    },

    /// The genre / rating / colour / release date fields that differ from what was
    /// opened, so a save writes only those. An empty genre or release date
    /// clears it.
    metadataEdits() {
      const { genre, rating, colorId, releaseDate } = api.toSavePayload();
      const edits = {};
      if (genre !== openedGenre) edits.genre = genre ?? "";
      if (rating !== openedRating) edits.rating = rating;
      if (colorId !== openedColorId) edits.colorId = colorId;
      if (releaseDate !== openedReleaseDate) edits.releaseDate = releaseDate ?? "";
      return edits;
    },

    toSavePayload() {
      return {
        genre: working.genre,
        rating: working.rating,
        colorId: working.colorId,
        releaseDate: working.releaseDate,
        firstBeatMs: working.firstBeatMs,
        bpm: working.bpm,
        key: working.key,
        // The backend trims names and validates the list on save.
        cues: orderedCues().map((c) => ({
          positionMs: c.positionMs,
          colorId: c.colorId,
          name: c.name || null,
          playbackStart: c.playbackStart,
          memory: c.memory,
        })),
      };
    },

    /// The save payload with which fields changed, so the writer sends only
    /// those (see `cuesEdited` and the rest).
    savePayload() {
      return {
        ...api.toSavePayload(),
        cuesEdited: api.cuesEdited(),
        keyEdited: api.keyEdited(),
        gridEdited: api.gridEdited(),
        analysisEdited: api.analysisEdited(),
        metadataEdits: api.metadataEdits(),
      };
    },
  };

  return api;
}
