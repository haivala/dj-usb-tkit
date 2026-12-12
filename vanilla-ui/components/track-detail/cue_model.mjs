// The track-detail editor's cue and beat-grid rules, on its `working` state.
// No DOM: what the cues are, where they may sit, and how they move with the grid.

// ←/→ with Shift, or without a beat grid: a fine nudge.
const FINE_NUDGE_MS = 10;

// Mirrors backend `HOTCUE_PALETTE` (service/cues.rs). id -> css colour.
export const HOTCUE_PALETTE = [
  { id: 1, css: "#DE44CF" },
  { id: 2, css: "#E12424" },
  { id: 3, css: "#E97A1E" },
  { id: 4, css: "#E3C71B" },
  { id: 5, css: "#4EB648" },
  { id: 6, css: "#1FADC4" },
  { id: 7, css: "#2A5BD8" },
  { id: 8, css: "#8A3FD1" },
];

export function colorCssForId(colorId) {
  return HOTCUE_PALETTE.find((c) => c.id === colorId)?.css || "#8892a0";
}

/// Mirrors the backend's `DEFAULT_HOTCUE_COLOR_ID`: the colour a hot cue without
/// one is written as, so the picker below must count it as taken.
export const DEFAULT_HOTCUE_COLOR_ID = 5;

/// The colour to give the next cue on a track: the first palette entry no other
/// cue already has, so two cues never share one until the palette is exhausted
/// (memory cues are uncapped and can outnumber it). Then it cycles by the
/// track's cue count. The playback-start cue carries no colour, so it doesn't
/// count as taken.
export function nextColorId(cues) {
  const used = new Set(
    cues.filter(hasOwnColor).map((cue) => cue.colorId ?? DEFAULT_HOTCUE_COLOR_ID),
  );
  const free = HOTCUE_PALETTE.find((entry) => !used.has(entry.id));
  return (free || HOTCUE_PALETTE[cues.length % HOTCUE_PALETTE.length]).id;
}

/// Give every blank cue colour one nothing else in `cues` has, so a loaded
/// track shows — and saves — no two cues of one colour; with all eight taken
/// they fall back to the default. The backend does this on read as well; doing
/// it here too keeps the editor's own view (and the e2e mock standing in for
/// the backend) the same as the real thing.
export function fillBlankColors(cues) {
  const claimed = new Set(
    cues.filter(hasOwnColor).map((cue) => cue.colorId ?? DEFAULT_HOTCUE_COLOR_ID),
  );
  for (const cue of cues) {
    if (cue.playbackStart || cue.colorId != null) continue;
    cue.colorId =
      HOTCUE_PALETTE.find((entry) => !claimed.has(entry.id))?.id ?? DEFAULT_HOTCUE_COLOR_ID;
    claimed.add(cue.colorId);
  }
  return cues;
}

/// Whether a cue is drawn in its own colour: a hot cue always (the default
/// when unset), the playback-start cue never, a memory cue only when it has
/// one (otherwise it stays grey).
export function hasOwnColor(cue) {
  return !cue.playbackStart && (!cue.memory || cue.colorId != null);
}

// m:ss.mmm, to the millisecond a cue is stored at. The same in every language, as
// dates are: a colon before the fraction would read as frames (a player's m:s:f).
export function formatMs(ms) {
  const total = Math.max(0, Math.round(ms));
  const m = Math.floor(total / 60000);
  const s = Math.floor((total % 60000) / 1000);
  return `${m}:${String(s).padStart(2, "0")}.${String(total % 1000).padStart(3, "0")}`;
}

/// Position order; the playback-start cue wins a tie with a hot cue.
export function byPosition(a, b) {
  return a.positionMs - b.positionMs || Number(b.playbackStart) - Number(a.playbackStart);
}

let tempIdSeq = 0;

/// The editor's own id for a cue (cues have none until saved).
export function newTempId() {
  tempIdSeq += 1;
  return `c${tempIdSeq}`;
}

/// The rules over `working` (the editor's state). `getFollowGridPref`: whether
/// BPM / first-beat edits move the cues with the grid.
export function createCueModel(working, { getFollowGridPref }) {
  /// Cues with a hot-cue pad: neither the playback start nor a memory cue.
  function hotCues() {
    return working.cues.filter((c) => !c.playbackStart && !c.memory);
  }

  /// Every cue except the playback-start cue.
  function withoutStartCue() {
    return working.cues.filter((c) => !c.playbackStart);
  }

  function startCue() {
    return working.cues.find((c) => c.playbackStart) || null;
  }

  function orderedCues() {
    return working.cues.slice().sort(byPosition);
  }

  /// Where the CDJ starts playback: the earliest cue, or the track start with none.
  function preStartMs() {
    return orderedCues()[0]?.positionMs ?? 0;
  }

  /// Memory cues (memory points without a pad) in position order.
  function memoryCues() {
    return working.cues.filter((c) => c.memory).sort(byPosition);
  }

  /// Whether `cue` may sit at `ms`: a memory cue never shares a position with
  /// another cue, since each position has one memory point on the device (a
  /// hot cue's own, the start cue's, or the memory cue's).
  function positionFree(cue, ms) {
    return !working.cues.some(
      (c) => c !== cue && c.positionMs === ms && (c.memory || cue.memory)
    );
  }

  /// The playback-start cue never lies after a hot cue, and never exists
  /// without another cue (hot or memory).
  function enforceStartOrder() {
    const start = startCue();
    if (!start) return;
    const hot = hotCues();
    if (!hot.length) {
      if (!memoryCues().length) working.cues = withoutStartCue();
      return;
    }
    const earliest = Math.min(...hot.map((c) => c.positionMs));
    if (start.positionMs > earliest) start.positionMs = earliest;
  }

  /// Add the playback-start cue on the first beat. Not when a memory cue
  /// already sits there: the CDJ loads on that one, and the two can't share
  /// a spot.
  function addStartCue() {
    if (startCue()) return;
    const start = {
      tempId: newTempId(),
      positionMs: working.firstBeatMs == null ? 0 : working.firstBeatMs,
      colorId: null,
      name: "",
      playbackStart: true,
      memory: false,
      followsFirstBeat: true,
    };
    if (!positionFree(start, start.positionMs)) return;
    working.cues.push(start);
    enforceStartOrder();
  }

  /// Hot cues are lettered A–H by position, the same on the waveform markers
  /// and in the cue list; the playback-start cue is "▶"; memory cues have none.
  function cueLabels() {
    const labels = new Map();
    let hotIndex = 0;
    for (const cue of orderedCues()) {
      if (cue.memory) continue;
      labels.set(cue.tempId, cue.playbackStart ? "▶" : String.fromCharCode(65 + hotIndex++));
    }
    return labels;
  }

  // --- Beat grid ---------------------------------------------------------

  function beatIntervalMs() {
    const bpm = working.bpm ?? 0;
    return bpm > 0 ? 60000 / bpm : 0;
  }

  function hasGrid() {
    return beatIntervalMs() > 0 && working.firstBeatMs != null;
  }

  function snapToBeat(ms) {
    const interval = beatIntervalMs();
    const idx = Math.max(0, Math.round((ms - working.firstBeatMs) / interval));
    return working.firstBeatMs + idx * interval;
  }

  /// Where ←/→ moves `cue`: one beat (onto the next grid line with
  /// `quantize`), or FINE_NUDGE_MS with `fine` or without a grid.
  function nudgedPositionMs(cue, direction, { fine, quantize }) {
    const interval = beatIntervalMs();
    let ms;
    if (fine || !hasGrid()) {
      ms = cue.positionMs + direction * FINE_NUDGE_MS;
    } else if (quantize) {
      // Positions are whole ms, so a cue "on" a beat can sit a fraction of a
      // ms off it: within 1.5 ms counts as on the beat.
      const idx = (cue.positionMs - working.firstBeatMs) / interval;
      const nearest = Math.round(idx);
      const onBeat = Math.abs(idx - nearest) * interval < 1.5;
      const next = onBeat
        ? nearest + direction
        : direction > 0 ? Math.floor(idx) + 1 : Math.ceil(idx) - 1;
      ms = working.firstBeatMs + Math.max(0, next) * interval;
    } else {
      ms = cue.positionMs + direction * interval;
    }
    const dur = working.durationMs;
    return Math.max(0, Math.min(dur, Math.round(ms)));
  }

  // --- Cues follow grid ---------------------------------------------------

  /// The grid a BPM / first-beat edit starts from, for `moveCuesWithGrid`.
  function gridBefore() {
    return {
      firstBeatMs: working.firstBeatMs,
      intervalMs: beatIntervalMs(),
      key: `${working.firstBeatMs}|${working.bpm}`,
    };
  }

  /// With "cues follow grid" on, move every cue from the `before` grid to the
  /// current one so it keeps its beat (fractional beats too: an off-grid cue
  /// keeps its offset). Off, cues keep their time in the audio, as in
  /// rekordbox. Each cue remembers the exact beat it was put on (`gridPin`:
  /// the beat, the position it gave and the grid it gave it on), so many small
  /// edits in a row don't drift from rounding. A pin only counts while both
  /// still match: any other move or grid edit drops it.
  function moveCuesWithGrid(before) {
    if (!getFollowGridPref()) return;
    if (before.firstBeatMs == null || !(before.intervalMs > 0) || !hasGrid()) return;
    const interval = beatIntervalMs();
    const maxMs = working.durationMs ? working.durationMs - 1 : Infinity;
    const key = `${working.firstBeatMs}|${working.bpm}`;
    for (const cue of working.cues) {
      const pin = cue.gridPin;
      const beat = pin && pin.positionMs === cue.positionMs && pin.grid === before.key
        ? pin.beat
        : (cue.positionMs - before.firstBeatMs) / before.intervalMs;
      cue.positionMs = Math.max(0, Math.min(maxMs, Math.round(working.firstBeatMs + beat * interval)));
      cue.gridPin = { beat, positionMs: cue.positionMs, grid: key };
    }
    // Rounding or the track's ends can put two cues on the same ms; the
    // later one steps 1 ms on.
    let previous = -1;
    for (const cue of withoutStartCue().sort(byPosition)) {
      if (cue.positionMs <= previous) {
        cue.positionMs = previous + 1;
        cue.gridPin.positionMs = cue.positionMs;
      }
      previous = cue.positionMs;
    }
    enforceStartOrder();
  }

  return {
    hotCues,
    withoutStartCue,
    startCue,
    orderedCues,
    preStartMs,
    memoryCues,
    positionFree,
    enforceStartOrder,
    addStartCue,
    cueLabels,
    beatIntervalMs,
    hasGrid,
    snapToBeat,
    nudgedPositionMs,
    gridBefore,
    moveCuesWithGrid,
  };
}
