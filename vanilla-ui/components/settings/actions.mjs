// Settings persistence and hydration helpers.

import {
  FRONTEND_SETTING_BINDINGS,
  STORAGE_KEY_THEME, FRONTEND_DB_KEY_THEME,
  STORAGE_KEY_ACCENT_HUE, FRONTEND_DB_KEY_ACCENT_HUE,
  STORAGE_KEY_ACCENT_MONO, FRONTEND_DB_KEY_ACCENT_MONO,
  STORAGE_KEY_BACKGROUND_TINT, FRONTEND_DB_KEY_BACKGROUND_TINT,
  STORAGE_KEY_CORNERS, FRONTEND_DB_KEY_CORNERS
} from "../../settings_keys.mjs";
import { WAVEFORM_COLORS, deriveWaveformColors } from "../../waveform.mjs";

// `value` is the setting's text; every setting has one.
export function persistSetting(ctx, storageKey, dbKey, value) {
  try {
    ctx.localStorage.setItem(storageKey, value);
  } catch {}
  return ctx.command("set_frontend_setting", { key: dbKey, value }).catch((err) => {
    console.warn(`Failed to persist setting ${dbKey}:`, err);
    throw err;
  });
}

export async function hydrateLocalStorageFromFrontendSettingsDb(ctx) {
  const { command, state } = ctx;
  let values, nodeAvailable, essentiaInstalled, trackColumns;
  try {
    ({ values, nodeAvailable, essentiaInstalled, trackColumns } = await command("get_frontend_settings"));
  } catch (err) {
    console.warn("Failed to hydrate frontend settings from DB:", err);
    return;
  }

  if (state) {
    state.nodeAvailable = nodeAvailable;
    state.essentiaInstalled = essentiaInstalled;
  }

  // Before the first table paint, so the tables never show the full column set first.
  ctx.applyTrackColumns(trackColumns);

  for (const binding of FRONTEND_SETTING_BINDINGS) {
    if (!Object.hasOwn(values, binding.dbKey)) continue;
    try {
      ctx.localStorage.setItem(binding.storageKey, values[binding.dbKey]);
    } catch {}
  }
}

const ACCENT_DEFAULT_HUE = 270;
// The accent's saturation in styles.css (--accent-s); 0 for a monochrome accent.
const ACCENT_SATURATION = 82;
// A picked color with less chroma than this (0-1) counts as a grey: a monochrome accent.
const GREY_CHROMA = 0.1;

// "#rrggbb" → hue in degrees, or null for a grey (no hue).
export function hueOfHexColor(hex) {
  const match = /^#([0-9a-f]{6})$/i.exec(hex);
  if (!match) return null;
  const n = parseInt(match[1], 16);
  const [r, g, b] = [(n >> 16) & 255, (n >> 8) & 255, n & 255].map((v) => v / 255);
  const max = Math.max(r, g, b);
  const d = max - Math.min(r, g, b);
  if (d < GREY_CHROMA) return null;
  let h;
  if (max === r) h = ((g - b) / d) % 6;
  else if (max === g) h = (b - r) / d + 2;
  else h = (r - g) / d + 4;
  return Math.round((h * 60 + 360) % 360);
}

// A computed CSS color ("rgb(r, g, b)") as [r, g, b], or null.
function computedRgb(window, node, property) {
  const match = window.getComputedStyle(node)[property].match(/[\d.]+/g);
  return match && match.length >= 3 ? match.slice(0, 3).map((v) => Math.round(Number(v))) : null;
}

export function createThemeManager(ctx) {
  const { invoke, renderWaveformsIn, document, window, localStorage } = ctx;

  let accentManager = null;

  const mgr = {
    _mediaQuery: window.matchMedia("(prefers-color-scheme: dark)"),

    setAccentManager(am) { accentManager = am; },

    preference() {
      try { return localStorage.getItem(STORAGE_KEY_THEME) || "auto"; }
      catch { return "auto"; }
    },

    resolved() {
      const pref = mgr.preference();
      if (pref === "light" || pref === "dark") return pref;
      return mgr._mediaQuery.matches ? "dark" : "light";
    },

    apply() {
      const pref = mgr.preference();

      if (pref === "auto") {
        document.documentElement.removeAttribute("data-theme");
      } else {
        document.documentElement.setAttribute("data-theme", pref);
      }

      updateWaveformColorsInternal();
      // A monochrome accent turns black or white with the theme.
      accentManager?.syncPicker();

      const selector = document.getElementById("themeSelector");
      if (selector) {
        selector.querySelectorAll(".theme-option").forEach((opt) => {
          opt.classList.toggle("active", opt.dataset.themeChoice === pref);
        });
      }

      mgr.syncWindowBackground();
    },

    // The native window shows its own background while resizing; match the page's --bg.
    syncWindowBackground() {
      const rgb = computedRgb(window, document.body, "backgroundColor");
      if (!rgb) return;
      invoke("set_theme_background", { rgb }).catch(() => {});
    },

    init() {
      mgr.apply();
      mgr._mediaQuery.addEventListener("change", () => {
        if (mgr.preference() === "auto") mgr.apply();
      });
      const selector = document.getElementById("themeSelector");
      if (selector) {
        selector.addEventListener("click", (event) => {
          const opt = event.target.closest(".theme-option");
          if (!opt) return;
          const choice = opt.dataset.themeChoice;
          if (choice) {
            persistSetting(ctx, STORAGE_KEY_THEME, FRONTEND_DB_KEY_THEME, choice);
            mgr.apply();
          }
        });
      }
    }
  };

  function updateWaveformColorsInternal() {
    const hue = accentManager ? accentManager.hue() : ACCENT_DEFAULT_HUE;
    const saturation = accentManager?.mono() ? 0 : ACCENT_SATURATION;
    const isDark = mgr.resolved() === "dark";
    const wc = deriveWaveformColors(hue, isDark, saturation);
    WAVEFORM_COLORS.base = wc.base;
    WAVEFORM_COLORS.mid = wc.mid;
    WAVEFORM_COLORS.peak = wc.peak;
    WAVEFORM_COLORS.hue = wc.hue;
    WAVEFORM_COLORS.saturation = wc.saturation;
    WAVEFORM_COLORS.isDark = wc.isDark;
    renderWaveformsIn(document);
  }

  mgr.updateWaveformColors = updateWaveformColorsInternal;

  return mgr;
}

export function createAccentManager(ctx, themeManager) {
  const { el, document, window, localStorage } = ctx;

  const mgr = {
    hue() {
      try {
        const stored = localStorage.getItem(STORAGE_KEY_ACCENT_HUE);
        if (stored !== null) {
          const parsed = Number(stored);
          if (Number.isFinite(parsed)) return Math.round(parsed) % 360;
        }
      } catch {}
      return ACCENT_DEFAULT_HUE;
    },

    // A grey picked on the swatch: no hue, black or white by theme (styles.css data-accent="mono").
    mono() {
      try { return localStorage.getItem(STORAGE_KEY_ACCENT_MONO) === "1"; }
      catch { return false; }
    },

    // `hue` alone means a colored accent; `mono` keeps the stored hue (the background tint uses it).
    apply(hue, mono = mgr.mono()) {
      const h = Number.isFinite(hue) ? Math.round(hue) % 360 : mgr.hue();
      document.documentElement.style.setProperty("--accent-h", String(h));
      if (mono) document.documentElement.setAttribute("data-accent", "mono");
      else document.documentElement.removeAttribute("data-accent");
      persistSetting(ctx, STORAGE_KEY_ACCENT_HUE, FRONTEND_DB_KEY_ACCENT_HUE, String(h));
      persistSetting(ctx, STORAGE_KEY_ACCENT_MONO, FRONTEND_DB_KEY_ACCENT_MONO, mono ? "1" : "0");
      el.accentHueSlider.value = String(h);
      mgr.syncPicker();
      themeManager.updateWaveformColors();
      themeManager.syncWindowBackground();
    },

    // The picker opens on the accent as drawn (the swatch is var(--accent)).
    syncPicker() {
      const rgb = computedRgb(window, el.accentSwatch, "backgroundColor");
      if (rgb) el.accentColorInput.value = `#${rgb.map((v) => v.toString(16).padStart(2, "0")).join("")}`;
    },

    reset() {
      mgr.apply(ACCENT_DEFAULT_HUE, false);
    },

    init() {
      mgr.apply();
      el.accentHueSlider.addEventListener("input", () => {
        mgr.apply(Number(el.accentHueSlider.value), false);
      });
      el.accentResetBtn.addEventListener("click", () => mgr.reset());
      // A color sets its hue (at the accent's own saturation and lightness); a grey makes it monochrome.
      const pick = () => {
        const hue = hueOfHexColor(el.accentColorInput.value);
        if (hue === null) mgr.apply(mgr.hue(), true);
        else mgr.apply(hue, false);
      };
      el.accentColorInput.addEventListener("input", pick);
      el.accentColorInput.addEventListener("change", pick);
    }
  };

  return mgr;
}

// Corner choice → `--corner` on :root (styles.css); the tint slider's percent sets `--tint`.
const DEFAULT_TINT_PERCENT = 100;
const CORNERS = { rounded: "1", subtle: "0.5", square: "0" };

function storedChoice(localStorage, key, choices, fallback) {
  try {
    const stored = localStorage.getItem(key);
    if (stored !== null && Object.hasOwn(choices, stored)) return stored;
  } catch {}
  return fallback;
}

export function createAppearanceManager(ctx, themeManager) {
  const { el, document, localStorage } = ctx;
  const root = document.documentElement;

  function tintPercent() {
    try {
      const parsed = Number(localStorage.getItem(STORAGE_KEY_BACKGROUND_TINT) ?? DEFAULT_TINT_PERCENT);
      if (Number.isFinite(parsed)) return Math.min(100, Math.max(0, Math.round(parsed)));
    } catch {}
    return DEFAULT_TINT_PERCENT;
  }

  function apply() {
    const tint = tintPercent();
    const corners = storedChoice(localStorage, STORAGE_KEY_CORNERS, CORNERS, "rounded");
    root.style.setProperty("--tint", String(tint / 100));
    root.style.setProperty("--corner", CORNERS[corners]);
    el.backgroundTintSlider.value = String(tint);
    el.cornersSelect.value = corners;
    themeManager.syncWindowBackground();
  }

  return {
    init() {
      apply();
      // The Color section's Reset (wired to the accent hue in createAccentManager) resets these too.
      el.accentResetBtn.addEventListener("click", () => {
        persistSetting(ctx, STORAGE_KEY_BACKGROUND_TINT, FRONTEND_DB_KEY_BACKGROUND_TINT, String(DEFAULT_TINT_PERCENT));
        persistSetting(ctx, STORAGE_KEY_CORNERS, FRONTEND_DB_KEY_CORNERS, "rounded");
        apply();
      });
      el.backgroundTintSlider.addEventListener("input", () => {
        persistSetting(ctx, STORAGE_KEY_BACKGROUND_TINT, FRONTEND_DB_KEY_BACKGROUND_TINT, el.backgroundTintSlider.value);
        apply();
      });
      el.cornersSelect.addEventListener("change", () => {
        persistSetting(ctx, STORAGE_KEY_CORNERS, FRONTEND_DB_KEY_CORNERS, el.cornersSelect.value);
        apply();
      });
    }
  };
}
