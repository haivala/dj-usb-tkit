// Settings persistence and hydration helpers.

import {
  FRONTEND_SETTING_BINDINGS,
  STORAGE_KEY_THEME, FRONTEND_DB_KEY_THEME,
  STORAGE_KEY_ACCENT_HUE, FRONTEND_DB_KEY_ACCENT_HUE,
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
// The accent is a hue only; saturation and lightness are fixed (styles.css --accent-s/-l).
const ACCENT_SATURATION = 0.82;
const ACCENT_LIGHTNESS = 0.55;

// "#rrggbb" → hue in degrees, or null for a grey (no hue).
export function hueOfHexColor(hex) {
  const match = /^#([0-9a-f]{6})$/i.exec(hex);
  if (!match) return null;
  const n = parseInt(match[1], 16);
  const [r, g, b] = [(n >> 16) & 255, (n >> 8) & 255, n & 255].map((v) => v / 255);
  const max = Math.max(r, g, b);
  const d = max - Math.min(r, g, b);
  if (d < 1 / 255) return null;
  let h;
  if (max === r) h = ((g - b) / d) % 6;
  else if (max === g) h = (b - r) / d + 2;
  else h = (r - g) / d + 4;
  return Math.round((h * 60 + 360) % 360);
}

// The accent color of `hue` as "#rrggbb" (what <input type="color"> takes).
export function accentHexColor(hue) {
  const a = ACCENT_SATURATION * Math.min(ACCENT_LIGHTNESS, 1 - ACCENT_LIGHTNESS);
  const channel = (n) => {
    const k = (n + hue / 30) % 12;
    const v = ACCENT_LIGHTNESS - a * Math.max(-1, Math.min(k - 3, 9 - k, 1));
    return Math.round(v * 255).toString(16).padStart(2, "0");
  };
  return `#${channel(0)}${channel(8)}${channel(4)}`;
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
      const match = window.getComputedStyle(document.body).backgroundColor.match(/\d+/g);
      if (!match || match.length < 3) return;
      const rgb = match.slice(0, 3).map(Number);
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
    const isDark = mgr.resolved() === "dark";
    const wc = deriveWaveformColors(hue, isDark);
    WAVEFORM_COLORS.base = wc.base;
    WAVEFORM_COLORS.mid = wc.mid;
    WAVEFORM_COLORS.peak = wc.peak;
    WAVEFORM_COLORS.hue = wc.hue;
    WAVEFORM_COLORS.isDark = wc.isDark;
    renderWaveformsIn(document);
  }

  mgr.updateWaveformColors = updateWaveformColorsInternal;

  return mgr;
}

export function createAccentManager(ctx, themeManager) {
  const { el, document, localStorage } = ctx;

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

    apply(hue) {
      const h = Number.isFinite(hue) ? Math.round(hue) % 360 : mgr.hue();
      document.documentElement.style.setProperty("--accent-h", String(h));
      persistSetting(ctx, STORAGE_KEY_ACCENT_HUE, FRONTEND_DB_KEY_ACCENT_HUE, String(h));
      el.accentSwatch.style.background = accentHexColor(h);
      el.accentColorInput.value = accentHexColor(h);
      el.accentHueSlider.value = String(h);
      themeManager.updateWaveformColors();
      themeManager.syncWindowBackground();
    },

    reset() {
      mgr.apply(ACCENT_DEFAULT_HUE);
    },

    init() {
      mgr.apply();
      el.accentHueSlider.addEventListener("input", () => {
        mgr.apply(Number(el.accentHueSlider.value));
      });
      el.accentResetBtn.addEventListener("click", () => mgr.reset());
      // Picking a grey keeps the current hue; the input snaps back to the accent color.
      const pick = () => {
        const hue = hueOfHexColor(el.accentColorInput.value);
        mgr.apply(hue ?? mgr.hue());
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
