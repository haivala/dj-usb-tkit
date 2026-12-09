import { bindDragSession, placeDraggedItem } from "../../dnd_autoscroll.mjs";

// Drag-to-reorder for a vertical list whose items carry a drag handle. Used
// by the track column picker (track-list/track_columns.mjs), and with `horizontal: true` by a row
// of chips (the USB audio formats, components/usb/audio_formats.mjs). The
// dragged item moves live under the pointer; on drop `onMove(fromIndex,
// toIndex)` gets its old and new index among the items, and isn't called when
// it lands where it started.
export function bindListDragReorder(list, { handleSelector, itemSelector, onMove, horizontal = false }) {
  const items = () => Array.from(list.querySelectorAll(itemSelector));
  let fromIndex = -1;
  bindDragSession(list, {
    handleSelector,
    itemSelector,
    dragData: () => String(fromIndex),
    onStart: (item) => {
      fromIndex = items().indexOf(item);
    },
    onOver: (event, item) => placeDraggedItem(event, item, itemSelector, { horizontal }),
    onEnd: (item) => {
      const toIndex = items().indexOf(item);
      if (toIndex < 0 || toIndex === fromIndex) return;
      onMove(fromIndex, toIndex);
    },
  });
}

// A copy of `list` with the item at `fromIndex` moved to `toIndex`.
export function moveArrayItem(list, fromIndex, toIndex) {
  const copy = list.slice();
  const [item] = copy.splice(fromIndex, 1);
  copy.splice(toIndex, 0, item);
  return copy;
}
