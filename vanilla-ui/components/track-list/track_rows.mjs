// What a track row needs from a track before it's drawn: the backend's row with
// the frontend's own fields (the cover's asset URL), and the cover's fallback.

import { cloneTemplate } from "../../ui_utils.mjs";

function trackArtworkChecked(track) {
  return track?.artworkChecked === true;
}

// The backend sends every track fully typed (models.rs `Track` / `UsbTrack`):
// analysis readiness, format compatibility, key display, the 0-100 waveform
// preview, "Unknown Title" for a file with none. This adds only what the
// frontend owns: the cover's asset URL (Tauri's convertFileSrc) and the
// UI-side flags.
export function normalizeTrack(ctx, track) {
  const rawArtwork = track.artworkDataUrl || track.artworkPath || "";
  return {
    ...track,
    // Revision-tagged so an updated cover isn't served from cache.
    artworkUrl: appendUrlRevision(ctx.toPlayableUrl(rawArtwork) || "", track.updatedAt || ""),
    artworkChecked: trackArtworkChecked(track),
    // USB rows: "an inspect_usb_track could still fill display data in"; cleared
    // by hydrateUsbTrackMetadata once it has inspected the row.
    needsHydration: !!track.needsHydration
  };
}

// `revision`: the track's `updatedAt`, or a time (ms) for a cover just written.
export function appendUrlRevision(url, revision) {
  if (!url) return "";
  if (url.startsWith("data:") || !revision) return url;
  const joiner = url.includes("?") ? "&" : "?";
  return `${url}${joiner}rev=${encodeURIComponent(revision)}`;
}

// A row's cover: the backend sends the image itself (`artworkDataUrl`, USB
// rows) or its file (`artworkPath`, an absolute path), and `normalizeTrack`
// makes that the row's one `artworkUrl`. Empty when the row has none.
export function coverUrl(track) {
  return track.artworkUrl;
}

// A cover that fails to load shows the empty placeholder.
export function attachCoverFallbackHandlers(root) {
  root.querySelectorAll("img.cover-thumb").forEach((img) => {
    if (img.dataset.fallbackBound === "1") return;
    img.dataset.fallbackBound = "1";
    img.addEventListener("error", () => {
      img.replaceWith(coverElement(img.ownerDocument, ""));
    });
  });
}

// A cover <img> of `src` (see attachCoverFallbackHandlers), or the empty
// placeholder when there is none.
export function coverElement(doc, src) {
  if (!src) return cloneTemplate(doc, "tplCoverPlaceholder");
  const img = cloneTemplate(doc, "tplCoverImg");
  img.src = src;
  return img;
}
