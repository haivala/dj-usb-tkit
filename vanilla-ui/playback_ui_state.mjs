// Whether a row (its row key, its track ids) is what plays -- including the
// pending play/stop a click starts before the backend confirms it. The one
// rule behind the transport buttons' look, the Play-means-Stop click and the
// track editor's "this track is playing".
//
// A pending stop reads as stopped; a pending play as its target playing.
// The row key matches first (a USB row whose playback the backend redirected
// to the local track), then any of `trackIds` (a row's own id and the local
// id the backend resolved it to).
export function isPlaybackTarget(state, { rowKey = "", trackIds = [] } = {}) {
  if (!state || state.playbackPendingKind === "stop") return false;
  const pending = state.playbackPendingKind === "play";
  if (!pending && !state.playbackActive) return false;
  const targetRowKey = String((pending ? state.playbackPendingRowKey : state.playbackRowKey) || "");
  const targetTrackId = String((pending ? state.playbackPendingTrackId : state.playbackTrackId) || "");
  if (targetRowKey && String(rowKey || "") === targetRowKey) return true;
  return !!targetTrackId && trackIds.some((id) => String(id ?? "") === targetTrackId);
}
