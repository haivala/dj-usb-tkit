// DOM event wiring for the track-detail (cues + beat grid) editor.

import { HOTCUE_PALETTE } from "./cue_model.mjs";
import { handleShortcutKey, renderShortcuts } from "./shortcuts.mjs";
import { cloneTemplate, listenPointerDrag, openPopover } from "../../ui_utils.mjs";
import { t } from "../../ui_texts.mjs";
import { scrubRatioFromPointer } from "../../waveform.mjs";

export function bindTrackDetailEvents(ctx) {
  const { el, trackDetailDialog } = ctx;
  const view = el.trackDetailView;
  if (!trackDetailDialog) return;

  let playbackStartedHere = false;
  // Playback of this track was already running when the editor opened: the
  // editor shows it (and may seek/pause it) but hands it back on close.
  let adopted = null; // { from: the waveform it was shown on }

  const stopIfOwned = () => {
    if (adopted) {
      const { from } = adopted;
      adopted = null;
      ctx.moveActiveWaveform(from?.isConnected ? from : null).catch(() => {});
      return;
    }
    if (playbackStartedHere) {
      playbackStartedHere = false;
      ctx.stopPlaybackFromUi().catch(() => {});
    }
  };

  // On open: keep playing (and show it) if it's this track; stop any other
  // track so Play, "+ Hot cue" and the playhead all mean this one.
  trackDetailDialog.onOpened(() => {
    playbackStartedHere = false;
    adopted = null;
    if (!ctx.state.playbackActive) return;
    if (ctx.isTrackCurrentlyPlaying(trackDetailDialog.getWorking().track)) {
      ctx
        .moveActiveWaveform(el.trackDetailWaveform)
        .then((from) => {
          if (from === undefined) return;
          adopted = { from };
          if (!trackDetailDialog.isOpen()) {
            stopIfOwned(); // closed before the status came back: hand it straight back
            return;
          }
          trackDetailDialog.notePlaybackStarted();
        })
        .catch(() => {});
    } else {
      ctx.stopPlaybackFromUi().catch(() => {});
    }
  });
  const close = () => {
    if (deckBusy) return;
    stopIfOwned();
    el.trackDetailShortcutsOverlay.hidden = true;
    trackDetailDialog.close(null);
  };

  el.trackDetailCloseBtn.addEventListener("click", close);
  el.trackDetailCancelBtn.addEventListener("click", close);
  // An outside click or Escape closes the dialog only when there is nothing
  // to lose; with unsaved edits it just points at Save (Cancel still discards).
  const closeIfClean = () => {
    if (!trackDetailDialog.hasUnsavedChanges()) {
      close();
      return;
    }
    const save = el.trackDetailSaveBtn;
    save.classList.remove("is-attention");
    void save.offsetWidth; // restart the animation on repeated attempts
    save.classList.add("is-attention");
  };
  el.trackDetailSaveBtn.addEventListener("animationend", (event) =>
    event.currentTarget.classList.remove("is-attention")
  );
  // --- Shortcuts dialog ("?") ---
  const closeShortcuts = () => {
    if (el.trackDetailShortcutsOverlay.hidden) return;
    el.trackDetailShortcutsOverlay.hidden = true;
    el.trackDetailHintBtn.focus();
  };
  const openShortcuts = () => {
    renderShortcuts(el.trackDetailShortcutsBody);
    el.trackDetailShortcutsOverlay.hidden = false;
    el.trackDetailShortcutsClose.focus();
  };
  el.trackDetailHintBtn.addEventListener("click", openShortcuts);
  el.trackDetailShortcutsClose.addEventListener("click", closeShortcuts);
  el.trackDetailShortcutsOverlay.addEventListener("click", (event) => {
    if (event.target === el.trackDetailShortcutsOverlay) closeShortcuts();
  });

  // On the document, like the shell's dialogs: deleting a cue removes the
  // focused button, leaving focus on <body>, outside the editor.
  view.ownerDocument.addEventListener("keydown", (event) => {
    if (event.key !== "Escape" || !trackDetailDialog.isOpen()) return;
    if (!el.trackDetailShortcutsOverlay.hidden) {
      event.preventDefault();
      closeShortcuts();
      return;
    }
    if (!el.confirmOverlay.hidden) return; // its own Escape
    event.preventDefault();
    closeIfClean();
  });

  el.trackDetailSaveBtn.addEventListener("click", () => {
    // The editor closes itself once the write reports success, so a failed
    // save (a pulled stick, a refused page) leaves the edits on screen.
    void deckSave();
  });

  // A drag (pan, cue marker, overview) must never select text, whichever
  // engine renders the app (WebKitGTK in the Tauri build): drop any selection
  // on press, mark the page unselectable, and cancel `selectstart` until the
  // button is released anywhere.
  const doc = view.ownerDocument;
  let stopDragNoSelect = null; // set while a drag is on
  const endDragNoSelect = () => {
    stopDragNoSelect?.();
    stopDragNoSelect = null;
    doc.documentElement.classList.remove("is-ui-dragging");
  };
  const beginDragNoSelect = () => {
    doc.defaultView.getSelection().removeAllRanges();
    if (stopDragNoSelect) return;
    doc.documentElement.classList.add("is-ui-dragging");
    stopDragNoSelect = listenPointerDrag(window, { onEnd: endDragNoSelect, capture: true });
  };
  doc.addEventListener("selectstart", (event) => {
    if (stopDragNoSelect) event.preventDefault();
  });

  // --- Waveform: click to move the playhead there (playing on if it was
  // playing, parked paused otherwise), double-click to add a cue, wheel to
  // zoom, drag a cue marker to move it (Shift inverts Quantize: free with Q on,
  // snapped with Q off). With a track loaded the playhead stays centred and
  // dragging the waveform scrubs it under the playhead, as in rekordbox;
  // stopped, dragging pans ---
  const wf = el.trackDetailWaveform;
  const PAN_THRESHOLD_PX = 4;
  let pan = null; // { startX, startViewMs, moved }
  let cueDrag = null; // { tempId, startX, moved, stop }
  let scrub = null; // the playhead drag in progress (see onScrubMove)
  let suppressMarkerClick = false;
  let pendingPlace = null;

  // `paused`: load/seek there and hold, without starting the audio.
  const playFromRatio = (startRatio, { paused = false } = {}) => {
    const track = trackDetailDialog.getWorking().track;
    if (!track) return Promise.resolve();
    if (!adopted) playbackStartedHere = true;
    return ctx
      .playTrackFromOrigin(track, "local", { startRatio, startPaused: paused, waveformEl: wf })
      .then(() => trackDetailDialog.notePlaybackStarted())
      .catch(() => {});
  };
  // Adding a hot cue failed: all 8 pads are taken.
  const emitCueBlocked = () => ctx.emitStatus(t("ui-track-detail-max-cues"));
  // A save in flight: keys that save, move the playhead or close wait for it.
  let deckBusy = false;
  /// Save, and with `direction` (PageUp/PageDown) have the caller open the
  /// neighbouring track once it lands. The editor only closes on success.
  const deckSave = async (direction = 0) => {
    if (deckBusy || !trackDetailDialog.isOpen()) return;
    deckBusy = true;
    stopIfOwned();
    try {
      await trackDetailDialog.save({ direction });
    } finally {
      deckBusy = false;
    }
  };
  /// Move the playhead `bars` bars (negative: back), or to a track edge,
  /// playing on or parked as it was. Unlike the arrows it leaves the selected
  /// cue alone, and a pending double-click placement is dropped so it can't
  /// land behind the new position.
  let deckSeeking = false;
  const deckSeek = async (bars, edge = null) => {
    if (deckSeeking || deckBusy) return;
    const { durationMs } = trackDetailDialog.getWorking();
    const beat = trackDetailDialog.beatIntervalMs();
    if (!(durationMs > 0) || (edge === null && !(beat > 0))) return;
    clearTimeout(pendingPlace);
    pendingPlace = null;
    const current = trackDetailDialog.stoppedAtTrackEnd()
      ? durationMs
      : trackDetailDialog.currentPositionMs();
    const target =
      edge === "start" ? 0 : edge === "end" ? durationMs - 1 : current + bars * 4 * beat;
    deckSeeking = true;
    try {
      await playFromRatio(Math.max(0, Math.min(1, target / durationMs)), {
        paused: !trackDetailDialog.isPlaying(),
      });
    } finally {
      deckSeeking = false;
    }
  };
  const jumpBars = () => Number(el.trackDetailJumpAmount.value) || 8;
  const stepJumpAmount = (step) => {
    const select = el.trackDetailJumpAmount;
    const options = [...select.options];
    const index = options.findIndex((option) => option.value === select.value);
    const next = options[Math.max(0, Math.min(options.length - 1, (index < 0 ? 0 : index) + step))];
    if (next) select.value = next.value;
  };
  const playFromCue = (cue) => {
    const dur = trackDetailDialog.getWorking().durationMs;
    if (cue && dur) playFromRatio(cue.positionMs / dur);
  };
  const trackRatioAt = (clientX) =>
    trackDetailDialog.viewRatioToTrackRatio(scrubRatioFromPointer({ clientX }, wf));
  const placePlayhead = (clientX) =>
    playFromRatio(trackRatioAt(clientX), { paused: !trackDetailDialog.isPlaying() });

  wf?.addEventListener("wheel", (event) => {
    event.preventDefault();
    const ratio = scrubRatioFromPointer(event, wf);
    const factor = Math.exp((event.deltaY || 0) * 0.0015);
    trackDetailDialog.zoomAt(ratio, factor);
  }, { passive: false });

  // Marker drag tracks the pointer on the window rather than via pointer
  // capture: capture would retarget the `click` that a plain (un-moved) press
  // on a marker must still deliver to it for click-to-play.
  const onCueDragMove = (event) => {
    if (!cueDrag.moved && Math.abs(event.clientX - cueDrag.startX) < PAN_THRESHOLD_PX) return;
    if (!cueDrag.moved) {
      cueDrag.moved = true;
      wf.classList.add("is-dragging-cue");
      trackDetailDialog.setDraggingCue(cueDrag.tempId);
    }
    trackDetailDialog.moveCueToViewRatio(
      cueDrag.tempId,
      scrubRatioFromPointer(event, wf),
      { free: event.shiftKey }
    );
  };
  const endCueDrag = () => {
    if (!cueDrag) return;
    const { moved } = cueDrag;
    suppressMarkerClick = moved;
    cueDrag.stop();
    cueDrag = null;
    // A plain press must leave the marker DOM alone: re-rendering here would
    // detach the marker before its `click` fires.
    if (!moved) return;
    wf.classList.remove("is-dragging-cue");
    trackDetailDialog.setDraggingCue(null);
  };

  // Scrub: the audio follows the drag (one seek in flight at a time, always
  // to the latest spot) and is held paused while the pointer rests, so the
  // sound never runs ahead of the playhead. On release the track goes back to
  // how it was -- playing on from the drop point, or parked there paused.
  const SCRUB_REST_MS = 100;
  const flushScrub = (s) => {
    if (s.inFlight) return;
    const { target } = s;
    if (s.sent?.ratio === target.ratio && s.sent?.paused === target.paused) {
      if (s.done && !scrub) trackDetailDialog.setPlayheadDrag(null);
      return;
    }
    s.inFlight = playFromRatio(target.ratio, { paused: target.paused }).finally(() => {
      s.inFlight = null;
      s.sent = target;
      flushScrub(s);
    });
  };
  const onScrubMove = (event) => {
    if (!scrub.moved && Math.abs(event.clientX - scrub.startX) < scrub.threshold) return;
    if (!scrub.moved) {
      scrub.moved = true;
      wf.classList.add("is-scrubbing");
    }
    const ratio = Math.max(0, Math.min(1, scrub.ratioAt(event.clientX)));
    trackDetailDialog.setPlayheadDrag(ratio);
    scrub.target = { ratio, paused: false };
    flushScrub(scrub);
    const s = scrub;
    clearTimeout(s.restTimer);
    s.restTimer = setTimeout(() => {
      if (scrub !== s) return;
      s.target = { ratio, paused: true };
      flushScrub(s);
    }, SCRUB_REST_MS);
  };
  const endScrub = (event) => {
    if (!scrub) return;
    const s = scrub;
    scrub = null;
    clearTimeout(s.restTimer);
    s.stop();
    if (!s.moved) {
      if (event?.type === "pointerup") s.onClick?.(event);
      return;
    }
    wf.classList.remove("is-scrubbing");
    s.done = true;
    s.target = { ratio: s.target.ratio, paused: !s.resumeAfter };
    flushScrub(s);
  };

  // `ratioAt(clientX)`: the whole-track ratio the pointer has scrubbed to.
  // `onClick`: what a press released without dragging does.
  const startScrub = (event, ratioAt, { threshold = PAN_THRESHOLD_PX, onClick = null } = {}) => {
    clearTimeout(pendingPlace);
    pendingPlace = null;
    scrub = {
      startX: event.clientX,
      threshold,
      ratioAt,
      onClick,
      moved: false,
      resumeAfter: trackDetailDialog.isPlaying(),
      target: null,
      sent: null,
      inFlight: null,
      restTimer: 0,
      done: false,
      stop: listenPointerDrag(window, { onMove: onScrubMove, onEnd: endScrub }),
    };
  };

  // Defer the move so a following double-click can cancel it and add a cue
  // instead, leaving the playhead where it was.
  const deferPlace = (clientX) => {
    clearTimeout(pendingPlace);
    pendingPlace = setTimeout(() => {
      pendingPlace = null;
      placePlayhead(clientX);
    }, 230);
  };

  wf?.addEventListener("pointerdown", (event) => {
    if (event.button !== 0) return;
    beginDragNoSelect();
    suppressMarkerClick = false;
    const marker = event.target.closest(".cue-marker");
    if (marker) {
      cueDrag = {
        tempId: marker.dataset.tempId,
        startX: event.clientX,
        moved: false,
        stop: listenPointerDrag(window, { onMove: onCueDragMove, onEnd: endCueDrag }),
      };
      return;
    }
    if (trackDetailDialog.isPlayheadLocked()) {
      // The waveform moves with the pointer under the centred playhead:
      // dragging right goes back in time.
      const { durationMs } = trackDetailDialog.getWorking();
      const startMs = trackDetailDialog.currentPositionMs();
      const view = trackDetailDialog.getView();
      const msPerPx = (view.endMs - view.startMs) / (wf.clientWidth || 1);
      const startX = event.clientX;
      startScrub(
        event,
        (clientX) => (durationMs ? (startMs - (clientX - startX) * msPerPx) / durationMs : 0),
        { onClick: (up) => deferPlace(up.clientX) }
      );
      return;
    }
    pan = {
      startX: event.clientX,
      startViewMs: trackDetailDialog.getView().startMs,
      moved: false,
    };
    wf.classList.add("is-panning");
  });
  wf?.addEventListener("pointermove", (event) => {
    if (!pan) return;
    const dx = event.clientX - pan.startX;
    if (!pan.moved && Math.abs(dx) < PAN_THRESHOLD_PX) return;
    pan.moved = true;
    const width = wf.clientWidth || 1;
    const view = trackDetailDialog.getView();
    const span = Math.max(1, view.endMs - view.startMs);
    trackDetailDialog.setView(pan.startViewMs - (dx / width) * span, span);
  });
  const endPan = (event) => {
    if (!pan) return;
    const wasMove = pan.moved;
    pan = null;
    wf.classList.remove("is-panning");
    if (wasMove || event.target.closest(".cue-marker")) return;
    deferPlace(event.clientX);
  };
  wf?.addEventListener("pointerup", endPan);
  wf?.addEventListener("pointercancel", () => {
    pan = null;
    wf.classList.remove("is-panning");
  });
  wf?.addEventListener("dblclick", (event) => {
    if (event.target.closest(".cue-marker")) return;
    clearTimeout(pendingPlace);
    pendingPlace = null;
    const trackRatio = trackDetailDialog.viewRatioToTrackRatio(
      scrubRatioFromPointer(event, wf)
    );
    if (!trackDetailDialog.addCueAtRatio(trackRatio, { free: event.shiftKey })) {
      emitCueBlocked();
    }
  });

  el.trackDetailPlayPause.addEventListener("click", () => {
    clearTimeout(pendingPlace);
    pendingPlace = null;
    if (trackDetailDialog.isPlaying()) {
      ctx.pausePlaybackFromUi().catch(() => {});
    } else if (trackDetailDialog.isPaused()) {
      ctx
        .resumePlaybackFromUi()
        .then(() => trackDetailDialog.notePlaybackStarted())
        .catch(() => {});
    } else if (trackDetailDialog.stoppedAtTrackEnd()) {
      // Played to the end: start over.
      playFromRatio(0);
    } else {
      // Nothing loaded here yet: start at the left edge of the visible window.
      playFromRatio(trackDetailDialog.viewRatioToTrackRatio(0));
    }
  });

  // Overview strip: press or drag to centre the view there (zoom kept); with
  // a track loaded, to scrub the centred playhead there.
  const overview = el.trackDetailOverview;
  let overviewDragging = false;
  const overviewTo = (event) =>
    trackDetailDialog.centerViewAtRatio(scrubRatioFromPointer(event, overview));
  overview?.addEventListener("pointerdown", (event) => {
    if (event.button !== 0) return;
    beginDragNoSelect();
    if (trackDetailDialog.isPlayheadLocked()) {
      startScrub(event, (clientX) => scrubRatioFromPointer({ clientX }, overview), { threshold: 0 });
      onScrubMove(event);
      return;
    }
    overviewDragging = true;
    overview.setPointerCapture?.(event.pointerId);
    overview.classList.add("is-dragging");
    overviewTo(event);
  });
  overview?.addEventListener("pointermove", (event) => {
    if (overviewDragging) overviewTo(event);
  });
  const endOverviewDrag = () => {
    overviewDragging = false;
    overview?.classList.remove("is-dragging");
  };
  overview?.addEventListener("pointerup", endOverviewDrag);
  overview?.addEventListener("pointercancel", endOverviewDrag);

  el.trackDetailZoomIn.addEventListener("click", () => trackDetailDialog.zoomAt(0.5, 0.5));
  el.trackDetailZoomOut.addEventListener("click", () => trackDetailDialog.zoomAt(0.5, 2));
  el.trackDetailZoomFit.addEventListener("click", () => trackDetailDialog.fitView());
  el.trackDetailJumpStart.addEventListener("click", () => void deckSeek(0, "start"));
  el.trackDetailJumpBack.addEventListener("click", () => void deckSeek(-jumpBars()));
  el.trackDetailJumpForward.addEventListener("click", () => void deckSeek(jumpBars()));
  el.trackDetailJumpEnd.addEventListener("click", () => void deckSeek(0, "end"));

  // Click a marker → scroll its row into view and play from that cue
  // (not when the click ends a marker drag).
  el.trackDetailCueMarkers.addEventListener("click", (event) => {
    const marker = event.target.closest(".cue-marker");
    if (!marker || suppressMarkerClick) return;
    const row = el.trackDetailCueList.querySelector(
      `.cue-row[data-temp-id="${marker.dataset.tempId}"]`
    );
    row?.scrollIntoView({ block: "nearest" });
    const cue = trackDetailDialog
      .getWorking()
      .cues.find((c) => c.tempId === marker.dataset.tempId);
    trackDetailDialog.selectCue(marker.dataset.tempId);
    playFromCue(cue);
  });

  const addCueAtPlayhead = (free) => {
    if (!trackDetailDialog.addCue(undefined, { free })) emitCueBlocked();
  };
  /// A pad (F1–F8): a pad that already holds a hot cue plays it, an empty one
  /// takes the cue at the playhead — the deck's pad row, where F1 is pad A.
  const pressPad = (index, free) => {
    if (trackDetailDialog.hotCueAt(index)) jumpToCue(index);
    else addCueAtPlayhead(free);
  };
  el.trackDetailAddCue.addEventListener("click", (event) => addCueAtPlayhead(event.shiftKey));
  const addMemoryCueAtPlayhead = (free) => {
    if (!trackDetailDialog.addMemoryCue(undefined, { free })) {
      ctx.emitStatus(t("ui-track-detail-cue-already-there"));
    }
  };

  // The memory-cue slot: ◀ ▶ step through the memory cues (and play from
  // the one reached), + adds one at the playhead. Play, colour, name and ×
  // work as in the cue rows (bindCueRows below). These re-render the slot,
  // so the cue-row handler mustn't then select the old slot's cue again.
  el.trackDetailMemoryCue.addEventListener("click", (event) => {
    const action = event.target.closest("[data-action]")?.dataset.action;
    if (action?.startsWith("memory-")) event.stopImmediatePropagation();
    if (action === "memory-prev" || action === "memory-next") {
      playFromCue(trackDetailDialog.stepMemoryCue(action === "memory-next" ? 1 : -1));
    } else if (action === "memory-add") {
      addMemoryCueAtPlayhead(event.shiftKey);
    }
  });

  el.trackDetailQuantize.addEventListener("click", () => trackDetailDialog.toggleQuantize());
  el.trackDetailFollowGrid.addEventListener("click", () => trackDetailDialog.toggleFollowGrid());
  el.trackDetailMetronome.addEventListener("click", () => trackDetailDialog.toggleMetronome());
  el.trackDetailUndo.addEventListener("click", () => trackDetailDialog.undo());
  el.trackDetailRedo.addEventListener("click", () => trackDetailDialog.redo());
  el.trackDetailBpmHalf.addEventListener("click", () => trackDetailDialog.scaleBpm(0.5));
  el.trackDetailBpmDouble.addEventListener("click", () => trackDetailDialog.scaleBpm(2));

  // --- Keyboard shortcuts (while the editor is open) ---
  // Text fields, the key select and the sliders keep their own keys, including
  // Ctrl+Z in a text field (its native text undo).
  const isTypingTarget = (target) =>
    !!target?.closest?.("input, select, textarea, [contenteditable='true']");
  const jumpToCue = (index) => {
    const cue = trackDetailDialog.hotCueAt(index);
    if (!cue) return;
    trackDetailDialog.selectCue(cue.tempId);
    playFromCue(cue);
  };
  const setFirstBeatAtPlayhead = () =>
    trackDetailDialog.setFirstBeatMs(Math.round(trackDetailDialog.currentPositionMs()));
  const shortcutActions = {
    undo: () => trackDetailDialog.undo(),
    redo: () => trackDetailDialog.redo(),
    save: () => void deckSave(),
    saveAndStep: (direction) => void deckSave(direction),
    jumpBy: (direction) => void deckSeek(direction * jumpBars()),
    adjustJump: (step) => stepJumpAmount(step),
    seekEdge: (edge) => void deckSeek(0, edge),
    pressPad,
    addCue: addCueAtPlayhead,
    addMemoryCue: addMemoryCueAtPlayhead,
    jumpToCue,
    nudgeCue: (direction, options) => trackDetailDialog.nudgeSelectedCue(direction, options),
    deleteSelected: () => {
      const selected = trackDetailDialog.getWorking().selectedTempId;
      if (selected) trackDetailDialog.deleteCue(selected);
    },
    playPause: () => el.trackDetailPlayPause.click(),
    toggleQuantize: () => trackDetailDialog.toggleQuantize(),
    toggleMetronome: () => trackDetailDialog.toggleMetronome(),
    setFirstBeatAtPlayhead,
  };
  doc.addEventListener("keydown", (event) => {
    if (!trackDetailDialog.isOpen()) return;
    if (!el.confirmOverlay.hidden || !el.trackDetailShortcutsOverlay.hidden) return;
    if (isTypingTarget(event.target)) return;
    if (handleShortcutKey(event, shortcutActions)) event.preventDefault();
  });

  bindNumberSteppers(el.trackDetailBpm.closest(".track-detail-fields"));

  el.trackDetailFirstBeatMinus.addEventListener("click", () =>
    trackDetailDialog.nudgeFirstBeat(-1)
  );
  el.trackDetailFirstBeatPlus.addEventListener("click", () =>
    trackDetailDialog.nudgeFirstBeat(1)
  );
  el.trackDetailFirstBeatAtPlayhead.addEventListener("click", setFirstBeatAtPlayhead);
  el.trackDetailFirstBeatMs.addEventListener("change", (event) => {
    trackDetailDialog.setFirstBeatMs(Number(event.target.value) || 0);
  });

  el.trackDetailGridLevel.addEventListener("input", (event) =>
    trackDetailDialog.setBeatgridLevel(event.target.value)
  );
  el.trackDetailGridLevel.addEventListener("change", (event) =>
    trackDetailDialog.setBeatgridLevel(event.target.value, { remember: true })
  );

  el.trackDetailMetronomeMix.addEventListener("input", (event) =>
    trackDetailDialog.setMetronomeMix(event.target.value)
  );
  el.trackDetailMetronomeMix.addEventListener("change", (event) =>
    trackDetailDialog.setMetronomeMix(event.target.value, { remember: true })
  );

  el.trackDetailStartFirstCue.addEventListener("click", () =>
    trackDetailDialog.setStartOnFirstBeat(false, { remember: true })
  );
  el.trackDetailStartFirstBeat.addEventListener("click", () =>
    trackDetailDialog.setStartOnFirstBeat(true, { remember: true })
  );

  el.trackDetailBpmMinus.addEventListener("click", () =>
    trackDetailDialog.nudgeBpm(-1)
  );
  el.trackDetailBpmPlus.addEventListener("click", () =>
    trackDetailDialog.nudgeBpm(1)
  );
  el.trackDetailBpm.addEventListener("change", (event) => {
    trackDetailDialog.setBpm(Number.parseFloat(event.target.value));
  });

  el.trackDetailKeyMinus.addEventListener("click", () =>
    trackDetailDialog.nudgeKey(-1)
  );
  el.trackDetailKeyPlus.addEventListener("click", () =>
    trackDetailDialog.nudgeKey(1)
  );
  el.trackDetailKey.addEventListener("change", (event) => {
    trackDetailDialog.setKey(event.target.value);
  });

  el.trackDetailGenre.addEventListener("change", (event) => {
    trackDetailDialog.setGenre(event.target.value);
  });
  el.trackDetailReleaseDate.addEventListener("change", (event) => {
    trackDetailDialog.setReleaseDate(event.target.value);
  });
  el.trackDetailRevealBtn.addEventListener("click", () => {
    const path = trackDetailDialog.getWorking().track?.filePath;
    if (!path) return;
    ctx.invoke("reveal_track_file", { path }).catch((err) => {
      ctx.emitStatus(t("ui-track-detail-reveal-failed", { error: err?.message || err }), { level: "error" });
    });
  });
  el.trackDetailRating.addEventListener("click", (event) => {
    const star = event.target.closest?.("[data-rating]");
    if (star) trackDetailDialog.setRating(Number(star.dataset.rating));
  });
  el.trackDetailColor.addEventListener("click", (event) => {
    const dot = event.target.closest?.("[data-color]");
    if (dot) trackDetailDialog.setColor(Number(dot.dataset.color));
  });

  // Cue rows: play / name / colour / delete (event-delegated). The hot cues
  // live in the list, the playback-start cue in the "Playback starts at" row,
  // the selected memory cue in the memory-cue slot.
  for (const host of [el.trackDetailCueList, el.trackDetailStartCue, el.trackDetailMemoryCue]) {
    bindCueRows(host, ctx, playFromCue);
  }
}

// The themed ▲/▼ inside a `.number-stepper` box stand in for the native
// spin buttons (hidden: neither webview lets them be themed). Same behaviour:
// one `step` of the input per press, repeating while held, and a `change`
// event per step.
const STEPPER_REPEAT_DELAY_MS = 400;
const STEPPER_REPEAT_MS = 60;
function bindNumberSteppers(root) {
  if (!root) return;
  let timer = 0;
  const stop = () => {
    clearTimeout(timer);
    clearInterval(timer);
    timer = 0;
  };
  const step = (input, dir) => {
    if (input.disabled) return;
    if (dir > 0) input.stepUp();
    else input.stepDown();
    input.dispatchEvent(new Event("input", { bubbles: true }));
    input.dispatchEvent(new Event("change", { bubbles: true }));
  };
  root.addEventListener("pointerdown", (event) => {
    const btn = event.target.closest?.(".number-stepper-btns button");
    if (!btn || event.button !== 0) return;
    const input = btn.closest(".number-stepper")?.querySelector("input");
    if (!input) return;
    event.preventDefault(); // keep focus where it is
    const dir = Number(btn.dataset.step);
    stop();
    step(input, dir);
    timer = setTimeout(() => {
      timer = setInterval(() => step(input, dir), STEPPER_REPEAT_MS);
    }, STEPPER_REPEAT_DELAY_MS);
  });
  for (const type of ["pointerup", "pointerleave", "pointercancel"]) {
    root.addEventListener(type, stop);
  }
}

function bindCueRows(host, ctx, playFromCue) {
  const { trackDetailDialog } = ctx;
  host?.addEventListener("input", (event) => {
    const target = event.target.closest("[data-action='cue-name']");
    if (!target) return;
    const tempId = target.closest(".cue-row")?.dataset.tempId;
    if (tempId) trackDetailDialog.renameCue(tempId, target.value);
  });
  host?.addEventListener("focusin", (event) => {
    const tempId = event.target.closest(".cue-row")?.dataset.tempId;
    if (tempId && event.target.closest("[data-action='cue-name']")) {
      trackDetailDialog.selectCue(tempId);
    }
  });
  host?.addEventListener("click", (event) => {
    const rowId = event.target.closest(".cue-row")?.dataset.tempId;
    const target = event.target.closest("[data-action]");
    if (rowId && target?.dataset.action !== "cue-delete" && target?.dataset.action !== "cue-name") {
      trackDetailDialog.selectCue(rowId);
    }
    if (!target) return;
    const tempId = target.closest(".cue-row")?.dataset.tempId;
    if (!tempId) return;
    if (target.dataset.action === "cue-delete") {
      trackDetailDialog.deleteCue(tempId);
    } else if (target.dataset.action === "cue-color") {
      openColorPopover(ctx, target, tempId);
    } else if (target.dataset.action === "cue-play") {
      playFromCue(trackDetailDialog.getWorking().cues.find((c) => c.tempId === tempId));
    }
  });
}

function openColorPopover(ctx, anchor, tempId) {
  const { el, trackDetailDialog } = ctx;
  const pop = el.trackDetailColorPopover;
  pop.textContent = "";
  for (const entry of HOTCUE_PALETTE) {
    const swatch = cloneTemplate(pop.ownerDocument, "tplCueColorSwatch");
    swatch.style.background = entry.css;
    swatch.addEventListener("click", () => {
      trackDetailDialog.updateCue(tempId, { colorId: entry.id });
      pop.hidden = true;
    });
    pop.appendChild(swatch);
  }
  // A memory cue can also go back to none (grey); a hot cue always has one.
  const cue = trackDetailDialog.getWorking().cues.find((c) => c.tempId === tempId);
  if (cue?.memory) {
    const none = cloneTemplate(pop.ownerDocument, "tplCueColorSwatchNone");
    none.addEventListener("click", () => {
      trackDetailDialog.updateCue(tempId, { colorId: null });
      pop.hidden = true;
    });
    pop.appendChild(none);
  }
  openPopover(pop, anchor);
}
