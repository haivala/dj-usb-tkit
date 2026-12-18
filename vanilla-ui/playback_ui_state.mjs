// Whether a row (its row key, its track ids) is what plays -- including the
// pending play/stop a click starts before the backend confirms it. The one
// rule behind the transport buttons' look, the Play-means-Stop click and the
// track editor's "this track is playing".
//
// A pending stop reads as stopped; a pending play as its target playing.
// The row key matches first (a USB row whose playback the backend redirected
// to the local track). When both the target and the row have a key, that key
// is authoritative so repeated occurrences of one track don't all light up;
// track ids are only a fallback when a row has no key.
export function isPlaybackTarget(state, { rowKey = "", trackIds = [] } = {}) {
  if (state.playbackPendingKind === "stop") return false;
  const pending = state.playbackPendingKind === "play";
  if (!pending && !state.playbackActive) return false;
  // Ids and row keys are strings, or null when there is none.
  const targetRowKey = pending ? state.playbackPendingRowKey : state.playbackRowKey;
  const targetTrackId = pending ? state.playbackPendingTrackId : state.playbackTrackId;
  if (targetRowKey && rowKey) return rowKey === targetRowKey;
  return !!targetTrackId && trackIds.includes(targetTrackId);
}
