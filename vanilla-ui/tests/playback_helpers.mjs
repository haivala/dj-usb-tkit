// Shared playback test builders: a full playback state and a ctx whose DOM has
// no rows (the transport/playhead UI updates run against an empty document).
export function playbackState(overrides = {}) {
  return {
    playbackStartPromise: null,
    playbackStopPromise: null,
    playbackActive: false,
    playbackTrackId: null,
    playbackPath: null,
    playbackRowKey: null,
    activeWaveform: null,
    playbackGeneration: 0,
    playbackPendingKind: null,
    playbackPendingRowKey: null,
    playbackPendingTrackId: null,
    playbackBackendQueue: null,
    usbRoot: null,
    usbRootValid: false,
    ...overrides
  };
}

export function playbackCtx(state, overrides = {}) {
  return {
    state,
    document: { querySelectorAll: () => [] },
    command: async () => ({}),
    emitStatus: () => {},
    warn: () => {},
    requestAnimationFrameFn: () => 0,
    cancelAnimationFrameFn: () => {},
    ...overrides
  };
}
