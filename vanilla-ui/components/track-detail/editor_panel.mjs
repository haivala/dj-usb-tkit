// The track-detail editor's controls beside the waveform: the cue list (A–H
// slots, the playback-start row, the memory-cue slot), "Playback starts at",
// the key / genre / release date / rating / colour fields and the tool toggles.

import { colorCssForId, formatMs, hasOwnColor, byPosition } from "./cue_model.mjs";
import { renderColorDots, renderRatingStars } from "../shared/track_metadata_edits.mjs";
import { cloneTemplate } from "../../ui_utils.mjs";
import { t } from "../../ui_texts.mjs";
import { formatBpm, formatBpmRange } from "../../track_utils.mjs";

/// `metronome`: the editor's `{ on }` state, read when the tools render.
export function createEditorPanel({ el, working, model, metronome, prefs }) {
  const { getQuantizePref, getFollowGridPref, getMetronomeMixPref } = prefs;
  const { hotCues, withoutStartCue, startCue, memoryCues, cueLabels } = model;
  // What the key <select> was last built from.
  let keySelectBuiltFor = "";
  // What the genre suggestions were last built from.
  let genreOptionsBuiltFor = "";

  function renderTools() {
    el.trackDetailQuantize.setAttribute("aria-pressed", String(getQuantizePref()));
    el.trackDetailFollowGrid.setAttribute("aria-pressed", String(getFollowGridPref()));
    el.trackDetailMetronome.setAttribute("aria-pressed", String(metronome.on));
    const mix = el.trackDetailMetronomeMix;
    if (mix) {
      mix.value = String(getMetronomeMixPref());
      // The Mix slider only matters while the metronome is on.
      const wrap = mix.closest("label");
      if (wrap) wrap.hidden = !metronome.on;
    }
  }

  /// The usage hints show until the track has a cue; then they fold into "?".
  function renderHint() {
    const hasCues = hotCues().length > 0;
    el.trackDetailHint.hidden = hasCues;
    el.trackDetailHintBtn.hidden = !hasCues;
  }

  /// The memory-cue slot in the cues header: the selected memory cue (step,
  /// play, time, colour, name, delete, n/N, add), or with none selected the
  /// count with step and add.
  function renderMemorySlot() {
    const host = el.trackDetailMemoryCue;
    const doc = host.ownerDocument;
    const memory = memoryCues();
    const index = memory.findIndex((c) => c.tempId === working.selectedTempId);
    host.textContent = "";
    if (index < 0) {
      const slot = cloneTemplate(doc, "tplMemorySlotEmpty");
      slot.querySelector(".memory-slot-count").textContent = String(memory.length);
      host.appendChild(slot);
      return;
    }
    const cue = memory[index];
    const slot = cloneTemplate(doc, "tplMemorySlot");
    slot.dataset.tempId = cue.tempId;
    slot.querySelector(".cue-row-pos").textContent = formatMs(cue.positionMs);
    const swatch = slot.querySelector(".cue-row-color");
    swatch.classList.toggle("is-uncoloured", !hasOwnColor(cue));
    if (hasOwnColor(cue)) swatch.style.background = colorCssForId(cue.colorId);
    slot.querySelector(".cue-row-name").value = cue.name;
    slot.querySelector(".memory-slot-count").textContent = `${index + 1}/${memory.length}`;
    host.appendChild(slot);
  }

  function cueRow(cue, letter) {
    const doc = el.trackDetailCueList.ownerDocument;
    const row = cloneTemplate(doc, cue.playbackStart ? "tplCueRowStart" : "tplCueRow");
    row.classList.toggle("is-selected", cue.tempId === working.selectedTempId);
    row.dataset.tempId = cue.tempId;
    row.querySelector(".cue-row-pos").textContent = formatMs(cue.positionMs);

    if (cue.playbackStart) {
      // Not nameable, and removed only by the "Start the playback…" toggle.
      row.querySelector(".cue-row-memory").textContent = letter;
      return row;
    }

    const swatch = row.querySelector(".cue-row-color");
    swatch.style.background = colorCssForId(cue.colorId);
    swatch.textContent = letter;
    swatch.setAttribute("aria-label", t("ui-track-detail-cue-colour-aria-label", { cue: letter }));
    row.querySelector(".cue-row-name").value = cue.name;
    return row;
  }

  /// A free A–H slot. Letters follow position, so it only marks room for one
  /// more cue; it isn't a pad that can be filled directly.
  function emptySlot(letter) {
    const slot = cloneTemplate(el.trackDetailCueList.ownerDocument, "tplCueSlotEmpty");
    slot.querySelector(".cue-row-color").textContent = letter;
    return slot;
  }

  /// Always every hot-cue slot (A–H), so the editor keeps its height as cues come
  /// and go. The playback-start cue sits in the "Playback starts at" row.
  function renderCueList() {
    const host = el.trackDetailCueList;
    host.textContent = "";
    const hot = hotCues().sort(byPosition);
    const labels = cueLabels();
    for (const cue of hot) host.appendChild(cueRow(cue, labels.get(cue.tempId)));
    for (let i = hot.length; i < working.maxHotCues; i++) {
      host.appendChild(emptySlot(String.fromCharCode(65 + i)));
    }
    const startHost = el.trackDetailStartCue;
    if (startHost) {
      startHost.textContent = "";
      const start = startCue();
      if (start) startHost.appendChild(cueRow(start, labels.get(start.tempId)));
      startHost.hidden = !start;
    }
    el.trackDetailAddCue.disabled = hot.length >= working.maxHotCues;
    renderMemorySlot();
  }

  /// "Playback starts at [First cue | First beat]". The second choice reads
  /// "Start marker" once the start cue sits off the first beat (dragged, or
  /// pulled back by a hot cue). With no cues neither applies: the CDJ starts
  /// at the first audio, which the note says.
  function renderStartChoice() {
    const cueBtn = el.trackDetailStartFirstCue;
    const beatBtn = el.trackDetailStartFirstBeat;
    const hasCues = withoutStartCue().length > 0;
    const start = startCue();
    const firstBeat = working.firstBeatMs == null ? 0 : working.firstBeatMs;
    const moved = !!start && start.positionMs !== firstBeat;
    cueBtn.disabled = beatBtn.disabled = !hasCues;
    cueBtn.setAttribute("aria-checked", String(hasCues && !start));
    beatBtn.setAttribute("aria-checked", String(hasCues && !!start));
    beatBtn.textContent = t(moved ? "ui-track-detail-start-marker" : "ui-track-detail-first-beat");
    beatBtn.dataset.tooltip = t(moved ? "ui-track-detail-start-marker-tooltip" : "ui-track-detail-start-first-beat-tooltip");
    el.trackDetailStartNote.hidden = hasCues;
  }

  /// The backend's key option values in stepper order (majors, then minors).
  function keyOptions() {
    return working.keyGroups.flatMap((g) => g.keys.map((k) => k.value));
  }

  /// Build the key <select> from the backend's groups (once per change).
  function buildKeySelect(select) {
    const built = JSON.stringify(working.keyGroups);
    if (built === keySelectBuiltFor) return;
    keySelectBuiltFor = built;
    select.textContent = "";
    const { Option } = select.ownerDocument.defaultView;
    for (const group of working.keyGroups) {
      const optgroup = cloneTemplate(select.ownerDocument, "tplOptgroup");
      optgroup.label = group.label;
      // `value` is the classic key a save sends; `label` is it in the
      // user's key notation (both from the backend).
      for (const key of group.keys) optgroup.append(new Option(key.label, key.value));
      select.appendChild(optgroup);
    }
  }

  // A stored key can predate this stepper (e.g. essentia's flat spellings)
  // and won't match any of the backend's key options -- rather than silently
  // dropping it, keep it visible via a synthetic option so the select always
  // reflects the real current value.
  function syncKeySelect() {
    const select = el.trackDetailKey;
    buildKeySelect(select);
    const synthetic = select.querySelector("option[data-synthetic]");
    if (working.key != null && !keyOptions().includes(working.key)) {
      const option = synthetic || new select.ownerDocument.defaultView.Option();
      option.value = working.key;
      // The backend's label for the stored key when it's still the row's key.
      option.textContent = working.key === working.track?.key && working.track?.keyDisplay
        ? working.track.keyDisplay
        : working.key;
      option.dataset.synthetic = "1";
      if (!synthetic) select.prepend(option);
    } else if (synthetic) {
      synthetic.remove();
    }
    if (working.key != null) select.value = working.key;
  }

  function renderGenre() {
    const input = el.trackDetailGenre;
    const list = el.trackDetailGenreOptions;
    const built = JSON.stringify(working.genreOptions);
    if (list && built !== genreOptionsBuiltFor) {
      genreOptionsBuiltFor = built;
      const { Option } = list.ownerDocument.defaultView;
      list.replaceChildren(...working.genreOptions.map((name) => new Option(name)));
    }
    // Not under the caret: the field commits on change.
    if (input.ownerDocument.activeElement !== input) input.value = working.genre || "";
  }

  // A grid whose tempo changes within the track: the field above holds the
  // average, this says what the grid really runs at.
  function renderBpmRange() {
    const note = el.trackDetailBpmRange;
    if (!note) return;
    const range = formatBpmRange(working.track);
    note.hidden = !range;
    note.textContent = range
      ? t("ui-track-detail-bpm-range", {
          min: formatBpm(working.track.bpmMin),
          max: formatBpm(working.track.bpmMax),
        })
      : "";
  }

  function renderReleaseDate() {
    const input = el.trackDetailReleaseDate;
    // Not under the caret: the field commits on change.
    if (input && input.ownerDocument.activeElement !== input) {
      input.value = working.releaseDate || "";
    }
  }

  /// The beat grid, key, genre, release date, rating and colour fields.
  function renderFields() {
    el.trackDetailFirstBeatMs.value =
      working.firstBeatMs == null ? "" : String(working.firstBeatMs);
    // Two decimals, as in the track list (the ▲/▼ step is 0.01). A number input's value
    // takes `.` only; the field shows it as the system's locale does.
    el.trackDetailBpm.value = working.bpm == null ? "" : working.bpm.toFixed(2);
    renderBpmRange();
    syncKeySelect();
    renderGenre();
    renderReleaseDate();
    if (el.trackDetailRating) renderRatingStars(el.trackDetailRating, working.rating);
    if (el.trackDetailColor) renderColorDots(el.trackDetailColor, working.colorId);
  }

  return {
    renderTools,
    renderHint,
    renderMemorySlot,
    renderCueList,
    renderStartChoice,
    renderFields,
    keyOptions,
  };
}
