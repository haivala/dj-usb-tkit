// The track-detail editor's shortcuts and waveform gestures: one table drives
// both the key handler and the shortcuts dialog, so a binding and the dialog's
// description of it cannot drift apart. `events.mjs` supplies the actions.

import { t } from "../../ui_texts.mjs";

const plain = (event) => !event.ctrlKey && !event.metaKey && !event.altKey;
const withMod = (event, key) =>
  (event.ctrlKey || event.metaKey) && !event.altKey && event.key.toLowerCase() === key;

const BARS_BY_ARROW = { ArrowLeft: -8, ArrowRight: 8, ArrowUp: 16, ArrowDown: -16 };

export const SHORTCUT_GROUPS = [
  {
    titleKey: "ui-track-detail-shortcuts-group-waveform",
    rows: [
      { labelKey: "ui-track-detail-shortcuts-waveform-click" },
      { labelKey: "ui-track-detail-shortcuts-waveform-drag" },
      { labelKey: "ui-track-detail-shortcuts-waveform-double-click" },
      { labelKey: "ui-track-detail-shortcuts-waveform-scroll" },
      { labelKey: "ui-track-detail-shortcuts-overview-drag" },
    ],
  },
  {
    titleKey: "ui-track-detail-cues",
    rows: [
      { labelKey: "ui-track-detail-shortcuts-cue-marker-drag" },
      { labelKey: "ui-track-detail-shortcuts-cue-marker-click" },
      {
        keys: ["C"],
        labelKey: "ui-track-detail-shortcuts-add-cue",
        match: (event) => plain(event) && event.key.toLowerCase() === "c",
        run: (actions, event) => {
          if (!event.repeat) actions.addCue(event.shiftKey);
        },
      },
      {
        keys: ["M"],
        labelKey: "ui-track-detail-shortcuts-add-memory-cue",
        match: (event) => plain(event) && event.key.toLowerCase() === "m",
        run: (actions, event) => {
          if (!event.repeat) actions.addMemoryCue(event.shiftKey);
        },
      },
      {
        keys: ["1–8"],
        labelKey: "ui-track-detail-shortcuts-play-hot-cue-number",
        match: (event) => plain(event) && /^[1-8]$/.test(event.key),
        run: (actions, event) => {
          if (!event.repeat) actions.jumpToCue(Number(event.key) - 1);
        },
      },
      {
        keys: ["F1–F8"],
        labelKey: "ui-track-detail-shortcuts-play-hot-cue-pad",
        match: (event) => plain(event) && /^F[1-8]$/.test(event.key),
        run: (actions, event) => {
          if (!event.repeat) actions.pressPad(Number(event.key.slice(1)) - 1, event.shiftKey);
        },
      },
      {
        keys: ["←", "→"],
        labelKey: "ui-track-detail-shortcuts-nudge-cue",
        match: (event) =>
          plain(event) &&
          !event.shiftKey &&
          (event.key === "ArrowLeft" || event.key === "ArrowRight"),
        run: (actions, event) =>
          actions.nudgeCue(event.key === "ArrowRight" ? 1 : -1, {
            fine: false,
            repeat: event.repeat,
          }),
      },
      {
        keys: ["Shift+←", "Shift+→"],
        labelKey: "ui-track-detail-shortcuts-nudge-cue-fine",
        match: (event) =>
          plain(event) &&
          event.shiftKey &&
          (event.key === "ArrowLeft" || event.key === "ArrowRight"),
        run: (actions, event) =>
          actions.nudgeCue(event.key === "ArrowRight" ? 1 : -1, {
            fine: true,
            repeat: event.repeat,
          }),
      },
      {
        keys: ["Delete"],
        labelKey: "ui-track-detail-shortcuts-delete-cue",
        match: (event) => plain(event) && event.key === "Delete",
        run: (actions, event) => {
          if (!event.repeat) actions.deleteSelected();
        },
      },
    ],
  },
  {
    titleKey: "ui-track-detail-shortcuts-group-playback",
    rows: [
      {
        keys: ["Space"],
        labelKey: "ui-track-detail-shortcuts-play-pause",
        match: (event) => plain(event) && event.key === " ",
        run: (actions, event) => {
          if (!event.repeat) actions.playPause();
        },
      },
      {
        keys: ["Alt+←", "Alt+→"],
        labelKey: "ui-track-detail-shortcuts-seek-bars",
        match: (event) =>
          event.altKey &&
          !event.ctrlKey &&
          !event.metaKey &&
          (event.key === "ArrowLeft" || event.key === "ArrowRight"),
        run: (actions, event) => {
          if (!event.repeat) actions.seekBars(BARS_BY_ARROW[event.key]);
        },
      },
      {
        keys: ["Alt+↓", "Alt+↑"],
        labelKey: "ui-track-detail-shortcuts-seek-bars-large",
        match: (event) =>
          event.altKey &&
          !event.ctrlKey &&
          !event.metaKey &&
          (event.key === "ArrowUp" || event.key === "ArrowDown"),
        run: (actions, event) => {
          if (!event.repeat) actions.seekBars(BARS_BY_ARROW[event.key]);
        },
      },
      {
        keys: ["Home", "End"],
        labelKey: "ui-track-detail-shortcuts-seek-edge",
        match: (event) =>
          plain(event) && (event.key === "Home" || event.key === "End"),
        run: (actions, event) => {
          if (!event.repeat) actions.seekEdge(event.key === "Home" ? "start" : "end");
        },
      },
      {
        keys: ["Q"],
        labelKey: "ui-track-detail-shortcuts-quantize",
        match: (event) => plain(event) && event.key.toLowerCase() === "q",
        run: (actions, event) => {
          if (!event.repeat) actions.toggleQuantize();
        },
      },
      {
        keys: ["T"],
        labelKey: "ui-track-detail-shortcuts-metronome",
        match: (event) => plain(event) && event.key.toLowerCase() === "t",
        run: (actions, event) => {
          if (!event.repeat) actions.toggleMetronome();
        },
      },
      {
        keys: ["B"],
        labelKey: "ui-track-detail-shortcuts-first-beat",
        match: (event) => plain(event) && event.key.toLowerCase() === "b",
        run: (actions, event) => {
          if (!event.repeat) actions.setFirstBeatAtPlayhead();
        },
      },
    ],
  },
  {
    titleKey: "ui-track-detail-shortcuts-group-editing",
    rows: [
      {
        keys: ["Ctrl+Z"],
        labelKey: "ui-track-detail-undo",
        match: (event) => withMod(event, "z") && !event.shiftKey,
        run: (actions) => actions.undo(),
      },
      {
        keys: ["Ctrl+Shift+Z", "Ctrl+Y"],
        labelKey: "ui-track-detail-redo",
        match: (event) =>
          (withMod(event, "z") && event.shiftKey) ||
          (withMod(event, "y") && !event.shiftKey),
        run: (actions) => actions.redo(),
      },
      {
        keys: ["Ctrl+S"],
        labelKey: "ui-common-save",
        match: (event) => withMod(event, "s"),
        run: (actions, event) => {
          if (!event.repeat) actions.save();
        },
      },
      {
        keys: ["PageUp", "PageDown"],
        labelKey: "ui-track-detail-shortcuts-save-next-track",
        match: (event) =>
          plain(event) && (event.key === "PageUp" || event.key === "PageDown"),
        run: (actions, event) => {
          if (!event.repeat) actions.saveAndStep(event.key === "PageUp" ? -1 : 1);
        },
      },
    ],
  },
];

/// Run the shortcut matching `event`, if any. True when it was handled (the
/// caller then prevents the browser's default).
export function handleShortcutKey(event, actions) {
  for (const group of SHORTCUT_GROUPS) {
    for (const row of group.rows) {
      if (!row.match || !row.match(event)) continue;
      return row.run(actions, event) !== false;
    }
  }
  return false;
}

/// Fill `container` with the shortcuts dialog's rows from the same table.
export function renderShortcuts(container) {
  const doc = container.ownerDocument;
  container.textContent = "";
  for (const group of SHORTCUT_GROUPS) {
    const section = doc.createElement("section");
    section.className = "track-shortcuts-group";
    const title = doc.createElement("h4");
    title.textContent = t(group.titleKey);
    section.append(title);
    const list = doc.createElement("ul");
    list.className = "track-shortcuts-list";
    for (const row of group.rows) {
      const item = doc.createElement("li");
      item.className = "track-shortcuts-row";
      const label = doc.createElement("span");
      label.className = "track-shortcuts-label";
      label.textContent = t(row.labelKey);
      item.append(label);
      if (row.keys?.length) {
        const keys = doc.createElement("span");
        keys.className = "track-shortcuts-keys";
        row.keys.forEach((key, index) => {
          if (index) keys.append(" / ");
          const kbd = doc.createElement("kbd");
          kbd.setAttribute("translate", "no");
          kbd.textContent = key;
          keys.append(kbd);
        });
        item.append(keys);
      }
      list.append(item);
    }
    section.append(list);
    container.append(section);
  }
}
