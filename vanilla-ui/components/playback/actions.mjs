import { transportIcon } from "../track-list/track_table.mjs";
import { isPlaybackTarget } from "../../playback_ui_state.mjs";
import { t } from "../../ui_texts.mjs";
import { errorText } from "../../ui_utils.mjs";

// `path`: a backend path field (a file, a cover), or none.
export function toPlayableUrl(ctx, path) {
  if (!path) return null;
  if (/^(https?:\/\/|blob:|data:|file:\/\/)/i.test(path)) return path;
  // Local files load through Tauri's asset protocol; outside the app (the
  // browser tests) the path is used as it is.
  return ctx.isTauriRuntime() ? ctx.tauriConvertFileSrc(path) : path;
}

// Playback UI helpers that coordinate DOM state with playback state.

export function updateTransportButtonsInDom(ctx, root = ctx.document) {
  const { state } = ctx;
  root.querySelectorAll(".transport-btn").forEach((btn) => {
    const isPlaying = isPlaybackTarget(state, {
      rowKey: btn.dataset.rowKey,
      trackIds: [btn.dataset.id, btn.dataset.localTrackId],
    });
    btn.classList.toggle("is-playing", isPlaying);
    const label = t(isPlaying ? "ui-track-row-stop" : "ui-common-play");
    btn.setAttribute("aria-label", label);
    btn.dataset.tooltip = label;
    btn.replaceChildren(transportIcon(btn.ownerDocument, isPlaying));
  });
}

export function setWaveformPlayhead(element, fraction, playing, paused = false) {
  if (!element) return;
  const clamped = Math.max(0, Math.min(1, Number(fraction) || 0));
  // Drive the playhead with a compositor-only `transform: translateX` (see
  // styles.css) instead of animating `left`. Animating `left` forces a
  // layout + repaint of the waveform region on every frame of the playback
  // rAF loop, which is brutal when WebKitGTK is software-compositing (the
  // AppImage path, where WEBKIT_DISABLE_DMABUF_RENDERER is forced on).
  // `--playhead-position` (a percentage) is still written so scrub math and
  // any width-less context keeps a usable value.
  const width = element.clientWidth || 0;
  element.style.setProperty("--playhead-x", `${clamped * width}px`);
  element.style.setProperty("--playhead-position", `${clamped * 100}%`);
  element.classList.toggle("is-playing", !!playing);
  element.classList.toggle("is-paused", !playing && !!paused);
}

export function clearAllWaveformPlayheads(ctx) {
  ctx.document.querySelectorAll(".waveform").forEach((wf) => {
    setWaveformPlayhead(wf, 0, false);
  });
}

/// How often a running playhead re-anchors on the backend's position.
const PLAYHEAD_RESYNC_MS = 500;

// Drives the waveform playhead smoothly by wall-clock interpolation from a
// backend position/duration snapshot, re-anchored every PLAYHEAD_RESYNC_MS on
// the backend's position (the audio actually played), so it can't drift from
// what is heard.
export function startPlayheadInterpolation(ctx, {
  waveformEl,
  initialPositionMs,
  durationMs,
  nowFn = () => Date.now()
}) {
  const { state, requestAnimationFrameFn } = ctx;
  stopPlayheadInterpolation(ctx);
  if (!waveformEl || !(durationMs > 0)) return;

  // This run's identity: a reply that lands after a newer start/stop is dropped.
  const run = {};
  state.playheadRun = run;
  let anchorPositionMs = initialPositionMs;
  let anchorWallClockMs = nowFn();
  let lastSyncMs = anchorWallClockMs;
  let syncInFlight = false;
  const isCurrent = () => state.playheadRun === run && state.activeWaveform === waveformEl;

  const resync = () => {
    syncInFlight = true;
    lastSyncMs = nowFn();
    ctx.command("get_playback_status_native").then((status) => {
      // Paused and stopped arrive as their own events; only a playing status re-anchors.
      if (!isCurrent() || !status.playing) return;
      anchorPositionMs = status.positionMs;
      anchorWallClockMs = nowFn();
    }, () => {}).finally(() => { syncInFlight = false; });
  };

  const tick = () => {
    if (!isCurrent()) return;
    const now = nowFn();
    if (!syncInFlight && now - lastSyncMs >= PLAYHEAD_RESYNC_MS) resync();
    const positionMs = Math.min(durationMs, anchorPositionMs + (now - anchorWallClockMs));
    setWaveformPlayhead(waveformEl, positionMs / durationMs, true);
    state.playheadAnimationHandle = requestAnimationFrameFn(tick);
  };
  tick();
}

export function stopPlayheadInterpolation(ctx) {
  const { state, cancelAnimationFrameFn } = ctx;
  if (state.playheadAnimationHandle != null) {
    cancelAnimationFrameFn(state.playheadAnimationHandle);
  }
  state.playheadAnimationHandle = null;
  state.playheadRun = null;
}

function beginPlaybackIntent(state, kind, target = {}) {
  state.playbackGeneration = (state.playbackGeneration || 0) + 1;
  state.playbackPendingKind = kind;
  state.playbackPendingRowKey = kind === "play" ? (target.rowKey || null) : null;
  state.playbackPendingTrackId = kind === "play" ? (target.trackId || null) : null;
  return state.playbackGeneration;
}

function isGenerationCurrent(state, generation) {
  return generation === undefined || state.playbackGeneration === generation;
}

function clearPlaybackIntentIfCurrent(state, generation) {
  if (!isGenerationCurrent(state, generation)) return;
  state.playbackPendingKind = null;
  state.playbackPendingRowKey = null;
  state.playbackPendingTrackId = null;
}

function withBackendQueue(state, jobFn) {
  const prior = state.playbackBackendQueue || Promise.resolve();
  const run = prior.catch(() => {}).then(jobFn);
  state.playbackBackendQueue = run.catch(() => {});
  return run;
}

// Drop every trace of the current playback from state + the DOM.
function resetPlaybackState(ctx) {
  const { state } = ctx;
  state.playbackActive = false;
  state.playbackPaused = false;
  state.playbackTrackId = null;
  state.playbackPath = null;
  state.playbackRowKey = null;
  state.activeWaveform = null;
  state.playbackStatusText = null;
  stopPlayheadInterpolation(ctx);
  clearAllWaveformPlayheads(ctx);
}

/// Apply a backend pause/resume status (a `pause_playback_native` /
/// `resume_playback_native` response or a `playback.paused` / `playback.resumed`
/// event). The backend owns the paused flag and the position; this only
/// projects them: paused freezes the playhead at `positionMs`, resumed restarts
/// the interpolation from there.
function applyPauseStatus(ctx, status) {
  const { state, emitStatus } = ctx;
  if (!(status.playing || status.paused)) return;
  state.playbackPaused = status.paused;
  const duration = status.durationMs || 0;
  const position = status.positionMs;
  const waveformEl = state.activeWaveform;
  if (status.paused) {
    stopPlayheadInterpolation(ctx);
    if (waveformEl) {
      setWaveformPlayhead(waveformEl, duration > 0 ? position / duration : 0, false, true);
    }
    emitStatus(t("ui-playback-paused"));
  } else {
    if (waveformEl && duration > 0) {
      startPlayheadInterpolation(ctx, {
        waveformEl,
        initialPositionMs: position,
        durationMs: duration,
      });
    }
    if (state.playbackStatusText) emitStatus(state.playbackStatusText);
  }
  updateTransportButtonsInDom(ctx);
}

async function runPauseChange(ctx, commandName, shouldRun) {
  const { state } = ctx;
  if (!state.playbackActive || !shouldRun()) return;
  // A play/stop issued while this was queued wins; don't apply a stale status.
  const generation = state.playbackGeneration;
  return withBackendQueue(state, async () => {
    const status = await ctx.command(commandName);
    if (!isGenerationCurrent(state, generation)) return;
    applyPauseStatus(ctx, status);
  });
}

export function pausePlaybackFromUi(ctx) {
  return runPauseChange(ctx, "pause_playback_native", () => !ctx.state.playbackPaused);
}

export function resumePlaybackFromUi(ctx) {
  return runPauseChange(ctx, "resume_playback_native", () => !!ctx.state.playbackPaused);
}

/// Hand the running playback's playhead over to another waveform (the cue
/// editor adopting a track already playing from a list row, and back on
/// close). Position and paused flag come from the backend's status; this only
/// re-targets the projection. Resolves to the waveform it replaced, or
/// `undefined` when nothing was moved (no playback, or a play/stop won).
export function moveActiveWaveform(ctx, waveformEl) {
  const { state } = ctx;
  if (!state.playbackActive) return Promise.resolve(undefined);
  const generation = state.playbackGeneration;
  return withBackendQueue(state, async () => {
    const status = await ctx.command("get_playback_status_native");
    if (!isGenerationCurrent(state, generation) || !state.playbackActive) return undefined;
    if (!(status.playing || status.paused)) return undefined;
    const previous = state.activeWaveform;
    stopPlayheadInterpolation(ctx);
    if (previous && previous !== waveformEl) setWaveformPlayhead(previous, 0, false);
    state.activeWaveform = waveformEl || null;
    const duration = status.durationMs || 0;
    const position = status.positionMs;
    if (waveformEl && status.paused) {
      setWaveformPlayhead(waveformEl, duration > 0 ? position / duration : 0, false, true);
    } else if (waveformEl && duration > 0) {
      startPlayheadInterpolation(ctx, {
        waveformEl,
        initialPositionMs: position,
        durationMs: duration,
      });
    }
    return previous || null;
  });
}

// `fromUi`: a Stop the user pressed -- reports "Idle" even when nothing was
// playing and lets a failed stop surface. Otherwise (a context change such as
// switching views) it's a no-op when idle and a failed stop is only logged.
async function stopPlayback(ctx, { fromUi }) {
  const { state, emitStatus } = ctx;
  if (state.playbackStopPromise) return state.playbackStopPromise;
  if (!state.playbackActive && state.playbackPendingKind !== "play") {
    if (fromUi) emitStatus(t("ui-common-idle"));
    return;
  }
  const generation = beginPlaybackIntent(state, "stop");
  updateTransportButtonsInDom(ctx);
  state.playbackStopPromise = withBackendQueue(state, async () => {
    try {
      await ctx.command("stop_playback_native");
    } catch (err) {
      if (fromUi) throw err;
      ctx.warn("Failed to stop playback on context change:", err);
    }
    if (isGenerationCurrent(state, generation)) {
      resetPlaybackState(ctx);
      clearPlaybackIntentIfCurrent(state, generation);
    }
    updateTransportButtonsInDom(ctx);
    emitStatus(t("ui-common-idle"));
  });
  try {
    await state.playbackStopPromise;
  } finally {
    state.playbackStopPromise = null;
  }
}

export function stopPlaybackFromUi(ctx) {
  return stopPlayback(ctx, { fromUi: true });
}

export function stopPlaybackIfActive(ctx) {
  return stopPlayback(ctx, { fromUi: false });
}

function toNumberOrNull(value) {
  const numeric = Number(value);
  return Number.isFinite(numeric) ? numeric : null;
}

// The row's typed fields and the open USB, as `resolve_track_identity` and
// `play_resolved_track` both take them to find the track's file.
function trackRequestFields(state, track) {
  return {
    trackId: track.id,
    title: track.title,
    artist: track.artist,
    album: track.album,
    bpm: track.bpm,
    filePath: track.filePath,
    fileSizeBytes: track.fileSizeBytes,
    usbRoot: state.usbRoot || null,
    usbRootValid: !!state.usbRootValid
  };
}

// Track-identity resolution is backend-owned: `resolve_track_identity` sees the
// whole library DB (the frontend only ever holds the loaded pages) and can
// materialize a local row for an on-disk file. No client-side matching here --
// not even as a fast path.
export async function resolveLocalTrackIdAsync(ctx, track) {
  const { state } = ctx;
  if (!track) return null;
  if (track.localTrackId) return track.localTrackId;

  try {
    const data = await ctx.command("resolve_track_identity", {
      ...trackRequestFields(state, track),
      usbAnalysisPath: track.usbAnalysisPath || null
    });
    if (data.trackId) {
      // A listed file just given its library row: shown in place of its row.
      if (data.track) ctx.showTrackRow(data.track, { replaces: track.id });
      track.localTrackId = data.trackId;
      return data.trackId;
    }
  } catch (_) {
    return null;
  }
  return null;
}

// Synchronous, per-row hot path (rendered for every track in every list). Pure
// id compare against the backend-resolved id the playback events / USB rows
// carry -- no path or metadata scan over `state.tracks` (which is only the
// loaded pages).
export function isTrackCurrentlyPlaying(ctx, track, rowKey = "") {
  return isPlaybackTarget(ctx.state, { rowKey, trackIds: [track.id, track.localTrackId] });
}

async function playResolvedTrack(ctx, track, origin, options, generation) {
  const { state, emitStatus } = ctx;
  const originLower = String(origin || "").toLowerCase();
  const startRatio = Math.max(0, Math.min(1, Number(options.startRatio) || 0));
  const rawStartOffsetMs = toNumberOrNull(options.startOffsetMs);
  const startOffsetMs = rawStartOffsetMs === null ? null : Math.max(0, Math.round(rawStartOffsetMs));
  const waveformEl = options.waveformEl || null;

  return withBackendQueue(state, async () => {
    if (!isGenerationCurrent(state, generation)) return;
    try {
      const playback = await ctx.command("play_resolved_track", {
        ...trackRequestFields(state, track),
        origin: originLower,
        startOffsetMs,
        startRatio,
        startPaused: !!options.startPaused
      });
      if (!isGenerationCurrent(state, generation)) return;
      if (waveformEl) {
        clearAllWaveformPlayheads(ctx);
        state.activeWaveform = waveformEl;
        const duration = playback.durationMs || 0;
        const position = playback.positionMs;
        if (playback.paused) {
          // A `startPaused` load/seek: parked at the position, no audio.
          stopPlayheadInterpolation(ctx);
          setWaveformPlayhead(waveformEl, duration > 0 ? position / duration : startRatio, false, true);
        } else if (duration > 0) {
          startPlayheadInterpolation(ctx, {
            waveformEl,
            initialPositionMs: position,
            durationMs: duration,
          });
        } else {
          setWaveformPlayhead(waveformEl, startRatio, true);
        }
      }
      // Backend-owned: `play_resolved_track` answers with the status line
      // (`playingText`, naming where it resolved the track to play from).
      // Stashed so later playback events re-use it verbatim rather than
      // re-deriving a label the frontend can't always reproduce.
      state.playbackActive = true;
      state.playbackPaused = playback.paused;
      state.playbackTrackId = playback.trackId || track?.id || null;
      state.playbackPath = playback.path;
      state.playbackRowKey = options.rowKey || null;
      state.playbackStatusText = playback.playingText;
      updateTransportButtonsInDom(ctx);
      emitStatus(playback.paused ? t("ui-playback-paused") : playback.playingText);
    } catch (err) {
      if (!isGenerationCurrent(state, generation)) return;
      const message = errorText(err);
      // `play_resolved_track` only raises NOT_FOUND when it can't resolve the
      // track to a playable path in the Library or the selected USB -- an
      // expected, soft outcome, not a failure.
      if (err?.code === "NOT_FOUND") {
        emitStatus(t("ui-playback-not-found"), { level: "warn", source: "playback" });
        return;
      }
      emitStatus(t("ui-common-playback-failed", { error: message }), { level: "error", source: "playback" });
    }
  });
}

export async function playTrackFromOrigin(ctx, track, origin, options = {}) {
  const { state } = ctx;
  const rowKey = options.rowKey || null;
  const trackId = track?.id || null;

  if (
    state.playbackStartPromise
    && state.playbackPendingKind === "play"
    && (state.playbackPendingRowKey || null) === rowKey
    && (state.playbackPendingTrackId || null) === trackId
  ) {
    return state.playbackStartPromise;
  }

  const generation = beginPlaybackIntent(state, "play", { rowKey, trackId });
  updateTransportButtonsInDom(ctx);

  const run = (async () => {
    try {
      return await playResolvedTrack(ctx, track, origin, options, generation);
    } finally {
      clearPlaybackIntentIfCurrent(state, generation);
      updateTransportButtonsInDom(ctx);
    }
  })();
  state.playbackStartPromise = run;
  try {
    return await run;
  } finally {
    if (state.playbackStartPromise === run) {
      state.playbackStartPromise = null;
    }
  }
}

export function handlePlaybackEvent(ctx, payload) {
  const { state, emitStatus } = ctx;
  // `PlaybackEventPayload`, typed by the backend and read as sent.
  const { event: eventName, playing, positionMs: position } = payload;
  const path = payload.path || null;
  const duration = payload.durationMs || 0;

  if (eventName === "playback.started" || eventName === "playback.seeked") {
    // These are one-shot confirmations tied directly to our own playback start call
    // (unlike a continuous progress stream). If we have no active path and nothing
    // pending, this can't be a legitimate confirmation of anything we're waiting on —
    // treat a stray playing:true here as noise rather than reviving cleared state.
    const noActiveOrPendingContext = !state.playbackActive && !state.playbackPath && state.playbackPendingKind !== "play";
    if (playing && noActiveOrPendingContext) return;

    const pathChanged = path !== null && path !== state.playbackPath;
    state.playbackActive = playing;
    state.playbackPaused = false;
    state.playbackPath = path;
    // Backend-owned: `playback.started` / `playback.seeked` carry the resolved
    // local track id (omitted when the backend couldn't resolve one -- then we
    // keep whatever `play_resolved_track` already stashed).
    if (payload.trackId !== undefined) {
      state.playbackTrackId = payload.trackId || null;
    }
    if (pathChanged) {
      state.playbackRowKey = null;
    }
    if (state.activeWaveform) {
      if (playing && duration > 0) {
        startPlayheadInterpolation(ctx, {
          waveformEl: state.activeWaveform,
          initialPositionMs: position,
          durationMs: duration,
        });
      } else {
        setWaveformPlayhead(state.activeWaveform, duration > 0 ? position / duration : 0, playing);
      }
    }
    updateTransportButtonsInDom(ctx);
    // Keep the status line a live projection of playback state rather than a
    // one-shot string frozen at play-dispatch time -- reuse the backend-owned
    // label playTrackFromOrigin stashed, verbatim, so later events (e.g. a
    // seek) keep it accurate without re-deriving it here.
    if (playing && state.playbackStatusText) emitStatus(state.playbackStatusText);
    return;
  }

  if (eventName === "playback.paused" || eventName === "playback.resumed") {
    // Stale if we've already moved on to another track (same guard as stopped).
    if (!state.playbackActive || (path !== null && path !== state.playbackPath)) return;
    applyPauseStatus(ctx, payload);
    return;
  }

  if (eventName === "playback.stopped") {
    // A natural end-of-track notification and a fresh explicit play for a different
    // track travel to us via independent threads with no ordering guarantee — if this
    // "stopped" is for a path we've already moved on from, it's stale; don't let it
    // blank out whatever is now actually playing.
    if (path !== null && path !== state.playbackPath) return;
    resetPlaybackState(ctx);
    updateTransportButtonsInDom(ctx);
    emitStatus(t("ui-common-idle"));
    return;
  }

  if (eventName === "playback.error") {
    const message = payload.message || t("ui-playback-failed-no-message");
    emitStatus(message);
  }
}

export async function unregisterBackendJobEvents(ctx) {
  const { state } = ctx;
  const unlistenFns = [state.unlistenJobEvent, state.unlistenJobsBlocked, state.unlistenPlaybackEvent,
    state.unlistenBackendLogEvent, state.unlistenListingChanged, state.unlistenUsbTrackChanged, state.unlistenUsbDrivesChanged].filter((fn) => typeof fn === "function");
  state.unlistenJobEvent = null;
  state.unlistenJobsBlocked = null;
  state.unlistenPlaybackEvent = null;
  state.unlistenBackendLogEvent = null;
  state.unlistenListingChanged = null;
  state.unlistenUsbTrackChanged = null;
  state.unlistenUsbDrivesChanged = null;
  for (const fn of unlistenFns) {
    try {
      await Promise.resolve(fn());
    } catch (err) {
      ctx.warn("Failed to unlisten backend event:", err);
    }
  }
}

export async function registerBackendJobEvents(ctx) {
  const { state } = ctx;
  if (!ctx.isTauriRuntime()) return;
  await unregisterBackendJobEvents(ctx);
  const listen = await ctx.getTauriEventListen();
  if (!listen) return;

  const unlisten = await listen("job:event", (event) => {
    ctx.handleJobEvent(event?.payload);
  });
  if (typeof unlisten === "function") {
    state.unlistenJobEvent = unlisten;
  }

  const unlistenJobsBlocked = await listen("jobs:blocked", (event) => {
    ctx.applyBlockedActions(event?.payload?.blockedActions);
  });
  if (typeof unlistenJobsBlocked === "function") {
    state.unlistenJobsBlocked = unlistenJobsBlocked;
  }
  await ctx.loadBlockedActions();

  const unlistenPlayback = await listen("playback:event", (event) => {
    handlePlaybackEvent(ctx, event?.payload);
  });
  if (typeof unlistenPlayback === "function") {
    state.unlistenPlaybackEvent = unlistenPlayback;
  }

  const unlistenBackendLog = await listen("backend:log", (event) => {
    ctx.handleBackendLogEvent(event?.payload);
  });
  if (typeof unlistenBackendLog === "function") {
    state.unlistenBackendLogEvent = unlistenBackendLog;
  }

  // A source folder's listing changed: the background walk after the start
  // found files or found some gone, or the check when the window regains
  // focus found files added or deleted. The library list and the folder chips are read
  // again; a change during the start waits for its end.
  const unlistenListingChanged = await listen("library:listing-changed", () => {
    if (state.startupPhase) {
      state.listingChangedDuringStartup = true;
      return;
    }
    reloadChangedListing(ctx);
  });
  if (typeof unlistenListingChanged === "function") {
    state.unlistenListingChanged = unlistenListingChanged;
  }

  // Cues set on a player, found on the USB after its list was shown: the
  // track's rows there and in the library, whole.
  const unlistenUsbTrackChanged = await listen("usb:track-changed", (event) => {
    // Another USB may be shown by now, with the same tracks.
    ctx.showTrackRow(event?.payload?.track, { sameFile: true });
    ctx.showTrackRow(event?.payload?.localTrack);
  });
  if (typeof unlistenUsbTrackChanged === "function") {
    state.unlistenUsbTrackChanged = unlistenUsbTrackChanged;
  }
}

// The library list and the folder chips, read again after a listing change.
export function reloadChangedListing(ctx) {
  ctx.libraryTracksCtl.load().catch((err) => console.error(err));
  ctx.refreshLibrarySources();
}

export function bindBeforeUnloadCleanup(ctx) {
  ctx.window.addEventListener("beforeunload", () => {
    unregisterBackendJobEvents(ctx).catch(() => {});
  });
}
