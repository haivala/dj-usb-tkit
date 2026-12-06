// Undo/redo for the track-detail editor: snapshots of its editable state.

const UNDO_LIMIT = 100;

/// `snapshot()` serialises the editable state, `restore(json)` puts it back;
/// `onChange()` runs whenever what can be undone or redone changes.
export function createUndoHistory({ snapshot, restore, onChange = () => {} }) {
  let undoStack = [];
  let redoStack = [];
  let lastMutateKey = null;
  let mutating = false;

  function step(from, to) {
    if (!from.length) return false;
    to.push(snapshot());
    restore(from.pop());
    lastMutateKey = null;
    return true;
  }

  return {
    /// Run an edit and record the state before it for undo. Edits sharing a
    /// `key` in a row (typing one cue's name, one drag) are one undo step; an
    /// edit that changes nothing records nothing. Callers render themselves.
    mutate(key, fn) {
      if (mutating) return fn();
      mutating = true;
      const before = snapshot();
      let result;
      try {
        result = fn();
      } finally {
        mutating = false;
      }
      if (snapshot() !== before) {
        if (!(key && key === lastMutateKey)) {
          undoStack.push(before);
          if (undoStack.length > UNDO_LIMIT) undoStack.shift();
        }
        redoStack = [];
        lastMutateKey = key || null;
        onChange();
      }
      return result;
    },
    undo: () => step(undoStack, redoStack),
    redo: () => step(redoStack, undoStack),
    canUndo: () => undoStack.length > 0,
    canRedo: () => redoStack.length > 0,
    reset() {
      undoStack = [];
      redoStack = [];
      lastMutateKey = null;
    },
  };
}
