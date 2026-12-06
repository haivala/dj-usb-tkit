// The track-detail editor's waveform area: the detail waveform, beat grid,
// cue markers, overview strip, zoom and playhead. While a track is loaded the
// playhead stays in the middle and the waveform scrolls under it, as in
// rekordbox; stopped, the view holds still.

import { drawDetailWaveform, base64ToBytes, computeWaveNorm } from "./waveform_detail.mjs";
import { colorCssForId, formatMs, hasOwnColor } from "./cue_model.mjs";
import { cloneTemplate } from "../../ui_utils.mjs";
import { formatDurationMs } from "../../track_utils.mjs";
import { t } from "../../ui_texts.mjs";

const MIN_SPAN_MS = 1000;
export const DEFAULT_SPAN_MS = 60_000;
const DEFAULT_VIEW_BARS = 60;
// How close to the end the last playhead frame counts as having reached it.
const END_OF_TRACK_TOLERANCE_MS = 1000;
// Bar numbers (and bar lines) are shown every N bars, N the smallest of these
// that keeps them at least BAR_LABEL_MIN_PX (GRID_LINE_MIN_PX) apart.
const BAR_STEPS = [1, 2, 4, 8, 16, 32, 64];
const BAR_LABEL_MIN_PX = 36;
// Grid lines closer than this would hatch over the waveform. Ordinary beat
// lines are left out until zooming in spreads the beats this far apart; bar
// lines thin to every 2nd, 4th… bar (the bar-number steps) the same way.
const GRID_LINE_MIN_PX = 8;
// Bar lines are also kept at least this many of their own widths (outline
// included) apart, so a thick grid never covers more than about an eighth of
// the waveform. Bar lines that can't all be drawn at full width are drawn at
// beat-line width instead.
const BAR_LINE_GAP_WIDTHS = 8;

/// The view the editor opens on: the first 60 bars (4 beats each) at the
/// track's BPM, so beat lines are spaced the same on every track whatever
/// its tempo. The editor only opens for analysed tracks, which have a BPM.
export function defaultViewSpanMs(bpm) {
  return (DEFAULT_VIEW_BARS * 4 * 60_000) / Number(bpm);
}

const raf = (cb) => requestAnimationFrame(cb);
const caf = (h) => cancelAnimationFrame(h);

export function createEditorView({ el, working, model, isOpen, getBeatgridLevelPref }) {
  const { beatIntervalMs, orderedCues, preStartMs, cueLabels } = model;
  let resizeObserver = null;
  let playheadRafHandle = 0;
  // While the playhead is dragged it sits under the pointer (whole-track ms),
  // ahead of the backend's seeks catching up; null otherwise.
  let playheadDragMs = null;
  let renderViewRafHandle = 0;
  let waveformRetryHandle = 0;
  let waveformRetries = 0;
  // What the overview canvas was last drawn for; it only changes with the
  // track or the width, not on every pan/zoom.
  let overviewDrawnKey = "";
  // The pre-start point the waveform canvas was last drawn with (see `renderPreStart`).
  let drawnPreStartMs = 0;
  let playPauseShowsPlaying = null;

  function viewSpanMs() {
    return Math.max(1, working.view.endMs - working.view.startMs);
  }

  // Unclamped: callers cull out-of-view items themselves.
  function msToPct(ms) {
    return ((ms - working.view.startMs) / viewSpanMs()) * 100;
  }

  function clampSpan(span) {
    return Math.max(MIN_SPAN_MS, Math.min(span, working.durationMs || 1));
  }

  function applyView(startMs, span) {
    const dur = working.durationMs || 1;
    const clampedSpan = clampSpan(span);
    const clampedStart = Math.max(0, Math.min(startMs, dur - clampedSpan));
    working.view = { startMs: clampedStart, endMs: clampedStart + clampedSpan };
  }

  /// While a track is loaded the view is centred on the playhead, reaching
  /// past the track's ends at its start and end (blank there, as in rekordbox).
  function centerOnPlayhead(span = viewSpanMs()) {
    const clampedSpan = clampSpan(span);
    const startMs = currentPositionMs() - clampedSpan / 2;
    working.view = { startMs, endMs: startMs + clampedSpan };
  }

  function scheduleRenderView() {
    if (renderViewRafHandle) return;
    renderViewRafHandle = raf(() => {
      renderViewRafHandle = 0;
      renderView();
    });
  }

  /// The live playhead fraction (0..1, whole-track) the shared playback module
  /// writes on the editor waveform, or 0 when nothing has played.
  function playheadFullRatio() {
    const wf = el.trackDetailWaveform;
    const win = wf?.ownerDocument?.defaultView;
    if (!win?.getComputedStyle) return 0;
    const styles = win.getComputedStyle(wf);
    const pct = parseFloat(styles.getPropertyValue("--playhead-position"));
    if (Number.isFinite(pct) && pct > 0) return Math.min(1, pct / 100);
    const x = parseFloat(styles.getPropertyValue("--playhead-x"));
    const w = wf.clientWidth || 0;
    if (Number.isFinite(x) && w > 0) return Math.min(1, Math.max(0, x / w));
    return 0;
  }

  function renderWaveform() {
    const wf = el.trackDetailWaveform;
    if (!isOpen()) return;
    if (!working.bytes) {
      working.bytes = base64ToBytes(working.track?.detailWaveform);
      working.waveNorm = computeWaveNorm(working.bytes);
    }
    drawnPreStartMs = preStartMs();
    const ok = drawDetailWaveform(wf, working.bytes, {
      startMs: working.view.startMs,
      endMs: working.view.endMs,
      durationMs: working.durationMs,
      norm: working.waveNorm,
      greyBeforeMs: drawnPreStartMs,
    });
    renderOverviewCanvas();
    if (ok) {
      waveformRetries = 0;
    } else if (!waveformRetryHandle && waveformRetries < 20) {
      waveformRetries += 1;
      waveformRetryHandle = raf(() => {
        waveformRetryHandle = 0;
        renderWaveform();
      });
    }
  }

  function renderBeatgrid() {
    const host = el.trackDetailBeatgrid;
    const level = getBeatgridLevelPref();
    el.trackDetailWaveform.style.setProperty("--grid-level", String(level / 100));
    el.trackDetailGridLevel.value = String(level);
    host.textContent = "";
    const interval = beatIntervalMs();
    if (!interval || !working.durationMs || working.firstBeatMs == null) return;
    const from = Math.max(working.firstBeatMs, working.view.startMs - interval);
    const to = Math.min(working.durationMs, working.view.endMs + interval);
    const width = el.trackDetailWaveform.clientWidth || 0;
    const labelStep = barStep(interval, BAR_LABEL_MIN_PX);
    const showBeats = !width || (interval / viewSpanMs()) * width >= GRID_LINE_MIN_PX;
    // Lines sit on whole device pixels: at a fractional position the browser
    // smears some across two pixels and not others, so an even grid looks
    // uneven. The pixels are counted from the track's start, not the view's,
    // and the view's offset is rounded once, as for the waveform's bars
    // (drawDetailWaveform): scrolling moves every line a whole pixel together,
    // with the bars, instead of each line hopping at its own moment, which
    // rippled the gaps along the grid. The % fallback is for an unlaid-out host.
    const dpr = window.devicePixelRatio || 1;
    // Widths in whole device pixels too (at least one per CSS px on HiDPI),
    // thicker as the "Beat grid" slider goes up; centred on the line's pixel.
    const dpx = Math.max(1, Math.round(dpr)) / dpr;
    const setWidth = (name, devicePx) => {
      host.style.setProperty(`--${name}-w`, `${devicePx * dpx}px`);
      host.style.setProperty(`--${name}-ml`, `${-Math.floor(devicePx / 2) * dpx}px`);
    };
    const beatPx = 1 + Math.round((level / 100) * 2);
    let barPx = 2 + Math.round((level / 100) * 2);
    // A line's footprint is its width plus a one-pixel outline on each side.
    const barLineStep = (devicePx) =>
      barStep(interval, Math.max(GRID_LINE_MIN_PX, BAR_LINE_GAP_WIDTHS * (devicePx + 2) * dpx));
    let lineStep = 1;
    if (width) {
      lineStep = barLineStep(barPx);
      if (lineStep > 1) {
        barPx = beatPx;
        lineStep = barLineStep(barPx);
      }
    }
    setWidth("beat", beatPx);
    setWidth("bar", barPx);
    host.style.setProperty("--dpx", `${dpx}px`);
    const pxPerMs = (width * dpr) / viewSpanMs();
    const basePx = Math.round(working.view.startMs * pxPerMs);
    const lineLeft = (t) => width
      ? `${(Math.round(t * pxPerMs) - basePx) / dpr}px`
      : `${msToPct(t)}%`;
    // Snap `from` to the nearest grid line at or before it.
    const firstBeatIdx = Math.max(0, Math.floor((from - working.firstBeatMs) / interval));
    let safety = 0;
    for (let idx = firstBeatIdx; ; idx += 1) {
      const t = working.firstBeatMs + idx * interval;
      if (t > to || safety > 8000) break;
      safety += 1;
      const downbeat = idx % 4 === 0;
      const bar = idx / 4; // 0-based
      if (downbeat ? bar % lineStep !== 0 : !showBeats) continue;
      const line = cloneTemplate(host.ownerDocument, "tplBeatgridLine");
      if (downbeat) line.classList.add("is-downbeat");
      const left = lineLeft(t);
      line.style.left = left;
      host.appendChild(line);
      // Steps are powers of two and labels need more room, so every
      // labelled bar also has its line.
      if (downbeat && bar % labelStep === 0) {
        const label = cloneTemplate(host.ownerDocument, "tplBeatgridBar");
        label.style.left = left;
        label.textContent = String(bar + 1);
        host.appendChild(label);
      }
    }
  }

  /// Every Nth bar, N the smallest step keeping those bars at least `minPx`
  /// apart -- for bar numbers (1, 5, 9… when zoomed out) and bar lines.
  function barStep(interval, minPx) {
    const width = el.trackDetailWaveform.clientWidth || 0;
    const pxPerBar = width ? ((4 * interval) / viewSpanMs()) * width : 0;
    if (!pxPerBar) return 4;
    return BAR_STEPS.find((n) => n * pxPerBar >= minPx) ?? BAR_STEPS[BAR_STEPS.length - 1];
  }

  /// The whole-track strip under the waveform: drawn once per track/width.
  function renderOverviewCanvas() {
    const host = el.trackDetailOverview;
    if (!working.bytes || !working.durationMs) return;
    const key = `${working.track?.id ?? ""}:${host.clientWidth}:${working.bytes.length}`;
    if (key === overviewDrawnKey) return;
    const ok = drawDetailWaveform(host, working.bytes, {
      startMs: 0,
      endMs: working.durationMs,
      durationMs: working.durationMs,
      norm: working.waveNorm,
    });
    if (ok) overviewDrawnKey = key;
  }

  /// The overview's box around the part of the track the waveform shows.
  function positionOverviewWindow() {
    const dur = working.durationMs || 0;
    const box = el.trackDetailOverviewWindow;
    if (!dur) return;
    const from = Math.max(0, working.view.startMs);
    const to = Math.min(dur, working.view.endMs);
    box.style.left = `${(from / dur) * 100}%`;
    box.style.width = `${(Math.max(0, to - from) / dur) * 100}%`;
  }

  /// The visible-window box and cue ticks on the overview strip.
  function renderOverview() {
    const dur = working.durationMs || 0;
    positionOverviewWindow();
    const cuesHost = el.trackDetailOverviewCues;
    cuesHost.textContent = "";
    if (!dur) return;
    for (const cue of orderedCues()) {
      const tick = cloneTemplate(cuesHost.ownerDocument, "tplOverviewCue");
      if (cue.playbackStart) tick.classList.add("is-playback-start");
      if (cue.memory) tick.classList.add("is-memory");
      tick.style.left = `${(cue.positionMs / dur) * 100}%`;
      if (hasOwnColor(cue)) tick.style.setProperty("--cue-color", colorCssForId(cue.colorId));
      cuesHost.appendChild(tick);
    }
  }

  function renderMarkers() {
    const host = el.trackDetailCueMarkers;
    host.textContent = "";
    const labels = cueLabels();
    for (const cue of orderedCues()) {
      const pct = msToPct(cue.positionMs);
      const marker = cloneTemplate(host.ownerDocument, "tplCueMarker");
      marker.classList.toggle("is-playback-start", !!cue.playbackStart);
      marker.classList.toggle("is-memory", !!cue.memory);
      marker.classList.toggle("off-view", pct < -2 || pct > 102);
      marker.classList.toggle("is-dragging", cue.tempId === working.draggingTempId);
      marker.classList.toggle("is-selected", cue.tempId === working.selectedTempId);
      marker.style.left = `${pct}%`;
      if (hasOwnColor(cue)) marker.style.setProperty("--cue-color", colorCssForId(cue.colorId));
      marker.dataset.tempId = cue.tempId;
      marker.textContent = labels.get(cue.tempId) || "";
      const time = formatMs(cue.positionMs);
      if (cue.playbackStart) {
        marker.dataset.tooltip = t("ui-track-detail-marker-playback-start-tooltip", { time });
      } else if (cue.memory) {
        marker.dataset.tooltip = cue.name
          ? t("ui-track-detail-marker-memory-cue-named-tooltip", { name: cue.name, time })
          : t("ui-track-detail-marker-memory-cue-tooltip", { time });
      } else {
        marker.dataset.tooltip = t("ui-track-detail-marker-hot-cue-tooltip", { cue: marker.textContent, time });
      }
      host.appendChild(marker);
    }
    renderPreStart();
    renderOverview();
  }

  /// Move the markers already there to the current view. Scrolling rebuilds
  /// none: a marker detached mid-click would never get its click.
  function positionMarkers() {
    const host = el.trackDetailCueMarkers;
    const byId = new Map(working.cues.map((c) => [c.tempId, c]));
    for (const marker of host.children) {
      const cue = byId.get(marker.dataset.tempId);
      if (!cue) continue;
      const pct = msToPct(cue.positionMs);
      marker.classList.toggle("off-view", pct < -2 || pct > 102);
      marker.style.left = `${pct}%`;
    }
    renderPreStart();
    positionOverviewWindow();
  }

  /// Grey out the waveform before where the CDJ starts playback: its earliest
  /// memory point, whether the playback-start cue's, a memory cue's or a hot
  /// cue's own. With no cues the CDJ starts at the first audio, so nothing is
  /// greyed.
  /// The canvas greys the bars and this shade dims them.
  function renderPreStart() {
    // A cue edit that moved the point redraws the canvas's grey part too.
    if (preStartMs() !== drawnPreStartMs) renderWaveform();
    const shade = el.trackDetailPreStart;
    const first = orderedCues()[0];
    const left = Math.max(0, Math.min(100, msToPct(0)));
    const pct = first ? Math.max(0, Math.min(100, msToPct(first.positionMs))) : 0;
    shade.hidden = pct <= left;
    shade.style.left = `${left}%`;
    shade.style.width = `${pct - left}%`;
  }

  // Both flags are the shared playback module's projection of backend state
  // onto this waveform (`setWaveformPlayhead`); the editor keeps no copy.
  function isPlaying() {
    return !!el.trackDetailWaveform.classList.contains("is-playing");
  }

  function isPaused() {
    return !!el.trackDetailWaveform.classList.contains("is-paused");
  }

  /// A track is loaded here (playing, paused or being scrubbed): the playhead
  /// is shown, centred, and the waveform moves under it.
  function playheadLocked() {
    return playheadDragMs != null || isPlaying() || isPaused();
  }

  /// Where "now" is: the live playhead, or the backend's paused position.
  function currentPositionMs() {
    if (playheadDragMs != null) return playheadDragMs;
    return isPlaying() || isPaused() ? playheadFullRatio() * working.durationMs : 0;
  }

  function renderPlayPause() {
    const btn = el.trackDetailPlayPause;
    const playing = isPlaying();
    if (playing === playPauseShowsPlaying) return;
    playPauseShowsPlaying = playing;
    const label = t(playing ? "ui-track-detail-pause" : "ui-common-play");
    btn.classList.toggle("is-playing", playing);
    btn.setAttribute("aria-label", label);
    btn.dataset.tooltip = label;
    btn.replaceChildren(cloneTemplate(btn.ownerDocument, playing ? "tplIconPause" : "tplIconPlay"));
  }

  function positionModalPlayhead() {
    const ph = el.trackDetailPlayhead;
    if (!playheadLocked()) {
      ph.hidden = true;
      return;
    }
    const pct = msToPct(currentPositionMs());
    ph.hidden = pct < 0 || pct > 100;
    ph.style.left = `${pct}%`;
  }

  function playheadTick() {
    const wf = el.trackDetailWaveform;
    renderPlayPause();
    if (!isOpen() || !wf || !wf.classList.contains("is-playing")) {
      playheadRafHandle = 0;
      // Paused: centred on the backend's position; stopped: the playhead hides.
      if (isOpen()) renderView();
      return;
    }
    renderView({ scrolling: true });
    playheadRafHandle = raf(playheadTick);
  }

  // The editor opens zoomed to the first 60 bars, so make it unmistakable that
  // the waveform is a window, not the whole track: show the visible span vs the
  // track length ("0:00–2:00 of 5:34"), accented while zoomed, and point at Fit.
  function renderZoomHint() {
    const out = el.trackDetailZoomRange;
    const dur = working.durationMs || 0;
    const zoomed = dur > 0 && viewSpanMs() < dur - 1;
    out.classList.toggle("is-zoomed", zoomed);
    const total = el.trackDetailTotalTime;
    if (total) {
      total.hidden = !dur;
      total.textContent = dur ? formatDurationMs(dur) : "";
    }
    if (!dur) {
      out.hidden = true;
      return;
    }
    out.hidden = false;
    out.textContent = zoomed
      ? `${formatDurationMs(Math.max(0, working.view.startMs))}–${formatDurationMs(Math.min(dur, working.view.endMs))}`
      : t("ui-track-detail-whole-track");
  }

  /// Draw the view. `scrolling`: one playback frame -- the waveform scrolls
  /// under the centred playhead and the markers only move (see `positionMarkers`).
  function renderView({ scrolling = false } = {}) {
    if (!isOpen()) return;
    if (scrolling || playheadLocked()) centerOnPlayhead();
    renderWaveform();
    renderBeatgrid();
    if (scrolling) positionMarkers();
    else renderMarkers();
    positionModalPlayhead();
    renderZoomHint();
    renderPlayPause();
  }

  const view = {
    viewSpanMs,
    applyView,
    scheduleRenderView,
    renderView,
    renderBeatgrid,
    renderMarkers,
    isPlaying,
    isPaused,
    playheadLocked,
    currentPositionMs,

    setView(startMs, span) {
      applyView(startMs, span);
      scheduleRenderView();
    },

    /// Zoom around the pointer's spot; with a track loaded, around the
    /// centred playhead.
    zoomAt(ratio, factor) {
      const span = viewSpanMs();
      if (playheadLocked()) {
        centerOnPlayhead(span * factor);
        scheduleRenderView();
        return;
      }
      const anchor = working.view.startMs + Math.max(0, Math.min(1, ratio)) * span;
      const newSpan = span * factor;
      view.setView(anchor - Math.max(0, Math.min(1, ratio)) * newSpan, newSpan);
    },

    /// Move the view (same zoom) so it is centred on a whole-track ratio.
    centerViewAtRatio(ratio) {
      const span = viewSpanMs();
      const at = Math.max(0, Math.min(1, ratio)) * (working.durationMs || 0);
      view.setView(at - span / 2, span);
    },

    /// The whole-track ratio at a view-relative ratio (0..1).
    viewRatioToTrackRatio(ratio) {
      const trackMs = working.view.startMs + Math.max(0, Math.min(1, ratio)) * viewSpanMs();
      return working.durationMs > 0 ? trackMs / working.durationMs : 0;
    },

    /// Playback ran to the track's end and stopped: the view is still centred
    /// where the playhead last was (a stop leaves it), at the end.
    stoppedAtTrackEnd() {
      if (playheadLocked() || !(working.durationMs > 0)) return false;
      const centreMs = (working.view.startMs + working.view.endMs) / 2;
      return centreMs >= working.durationMs - END_OF_TRACK_TOLERANCE_MS;
    },

    notePlaybackStarted() {
      if (!playheadRafHandle) playheadRafHandle = raf(playheadTick);
    },

    /// Pin the playhead at a whole-track ratio while it is dragged; null hands
    /// it back to playback.
    setPlayheadDrag(trackRatio) {
      playheadDragMs = trackRatio == null ? null : trackRatio * working.durationMs;
      scheduleRenderView();
    },

    /// A track was opened: start from its default view and draw afresh.
    start() {
      waveformRetries = 0;
      overviewDrawnKey = "";
      playPauseShowsPlaying = null;
      const openSpan = defaultViewSpanMs(working.bpm);
      applyView(0, Math.min(openSpan, working.durationMs || openSpan));
    },

    /// Once the editor is shown: re-measure after layout has settled (the
    /// canvas is otherwise sized from a pre-layout rect on the first
    /// synchronous paint), and redraw on every resize.
    shown() {
      raf(() => renderWaveform());
      const wf = el.trackDetailWaveform;
      if (wf) {
        // The beat grid is laid out in whole pixels, so it redraws with the
        // canvas. On the next frame, not in the callback: a redraw that shifts
        // the layout (the dialog's scrollbar) would resize the waveform again
        // mid-callback ("ResizeObserver loop completed with undelivered
        // notifications").
        resizeObserver = new ResizeObserver(() => scheduleRenderView());
        resizeObserver.observe(wf);
      }
    },

    /// The editor closed: stop every frame and observer.
    stop() {
      playheadDragMs = null;
      el.trackDetailPlayhead.hidden = true;
      if (resizeObserver) {
        resizeObserver.disconnect();
        resizeObserver = null;
      }
      for (const h of [playheadRafHandle, renderViewRafHandle, waveformRetryHandle]) {
        if (h) caf(h);
      }
      playheadRafHandle = renderViewRafHandle = waveformRetryHandle = 0;
    },
  };
  return view;
}
