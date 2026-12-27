// Minimal browser FFI for Server-Sent Events, local visual preferences,
// clipboard copy, smooth scroll, and focus management.
// All browser globals are guarded so `gleam test` under Node runs safely.

const THEME_KEY = "pfip.theme";
const DISCREET_KEY = "pfip.discreet";
const REDUCED_TRANSPARENCY_KEY = "pfip.reduced_transparency";
const systemDark = globalThis.matchMedia?.("(prefers-color-scheme: dark)");
const systemSolidGlass = globalThis.matchMedia?.(
  "(prefers-reduced-transparency: reduce), (prefers-contrast: more)",
);

/** Gleass draws its dark look under a `dark` class on `<html>`. */
function syncDarkClass() {
  if (typeof document === "undefined" || !document.documentElement) return;
  const root = document.documentElement;
  const theme = root.dataset.theme;
  root.classList.toggle(
    "dark",
    theme === "dark" || (theme === "system" && systemDark?.matches === true),
  );
  syncThemeColor();
}

/**
 * The browser bar takes the page background of the theme in use, also when
 * the person picked a theme other than the system's.
 */
function syncThemeColor() {
  const root = document.documentElement;
  const color = getComputedStyle(root)
    .getPropertyValue("--color-background")
    .trim();
  if (!color) return;
  for (const meta of document.querySelectorAll('meta[name="theme-color"]')) {
    meta.setAttribute("content", color);
  }
}

systemDark?.addEventListener("change", syncDarkClass);

/** Whether the system asks for less transparency or more contrast. */
export function systemPrefersSolidGlass() {
  return systemSolidGlass?.matches === true ||
    globalThis.CSS?.supports?.("backdrop-filter", "blur(1px)") === false;
}

/** Calls `onChange(solid)` whenever that system preference changes. */
export function watchSystemSolidGlass(onChange) {
  systemSolidGlass?.addEventListener("change", () =>
    onChange(systemPrefersSolidGlass()),
  );
}

/**
 * Opens an EventSource stream on `url` (e.g. "/api/v1/events").
 * Calls `onChanged(payloadJson)` on `changed` events and `onStatus(status)`
 * with `"connected"` or `"reconnecting"`.
 * Returns a zero-arg cleanup function that closes the EventSource.
 */
export function openEventStream(url, onChanged, onStatus) {
  if (typeof EventSource === "undefined") {
    return () => {};
  }

  let closed = false;
  const source = new EventSource(url, { withCredentials: true });

  const handleOpen = () => {
    if (!closed && typeof onStatus === "function") {
      onStatus("connected");
    }
  };

  const handleChanged = (event) => {
    if (!closed && typeof onChanged === "function") {
      onChanged(typeof event.data === "string" ? event.data : "");
    }
  };

  const handleError = () => {
    if (!closed && typeof onStatus === "function") {
      onStatus("reconnecting");
    }
  };

  source.addEventListener("open", handleOpen);
  source.addEventListener("changed", handleChanged);
  source.addEventListener("error", handleError);

  return () => {
    closed = true;
    source.removeEventListener("open", handleOpen);
    source.removeEventListener("changed", handleChanged);
    source.removeEventListener("error", handleError);
    source.close();
  };
}

/**
 * Reads persisted theme preference ("system" | "light" | "dark").
 */
export function loadTheme() {
  try {
    if (typeof localStorage === "undefined") return "system";
    const value = localStorage.getItem(THEME_KEY);
    if (value === "light" || value === "dark" || value === "system") {
      return value;
    }
    return "system";
  } catch {
    return "system";
  }
}

/**
 * Persists theme preference ("system" | "light" | "dark").
 */
export function saveTheme(theme) {
  try {
    if (typeof localStorage === "undefined") return;
    const normalized =
      theme === "light" || theme === "dark" || theme === "system"
        ? theme
        : "system";
    localStorage.setItem(THEME_KEY, normalized);
  } catch {
    // Ignore storage quota or privacy-mode errors.
  }
}

/**
 * Reads persisted discreet mode preference.
 */
export function loadDiscreet() {
  try {
    if (typeof localStorage === "undefined") return false;
    return localStorage.getItem(DISCREET_KEY) === "true";
  } catch {
    return false;
  }
}

/**
 * Persists discreet mode preference.
 */
export function saveDiscreet(enabled) {
  try {
    if (typeof localStorage === "undefined") return;
    localStorage.setItem(DISCREET_KEY, enabled ? "true" : "false");
  } catch {
    // Ignore storage errors.
  }
}

/**
 * Reads persisted reduced transparency preference.
 */
export function loadReducedTransparency() {
  try {
    if (typeof localStorage === "undefined") return false;
    return localStorage.getItem(REDUCED_TRANSPARENCY_KEY) === "true";
  } catch {
    return false;
  }
}

/**
 * Persists reduced transparency preference.
 */
export function saveReducedTransparency(enabled) {
  try {
    if (typeof localStorage === "undefined") return;
    localStorage.setItem(
      REDUCED_TRANSPARENCY_KEY,
      enabled ? "true" : "false",
    );
  } catch {
    // Ignore storage errors.
  }
}

/**
 * Applies `data-theme`, `data-glass-solid` and `data-discreet` on `<html>`,
 * and the `dark` class Gleass reads. The model decides every value.
 */
export function applyDocumentPrefs(theme, solidGlass, discreet) {
  if (typeof document === "undefined" || !document.documentElement) return;
  const root = document.documentElement;
  const normalizedTheme =
    theme === "light" || theme === "dark" || theme === "system"
      ? theme
      : "system";
  root.setAttribute("data-theme", normalizedTheme);
  root.setAttribute("data-glass-solid", solidGlass ? "true" : "false");
  root.setAttribute("data-discreet", discreet ? "true" : "false");
  syncDarkClass();
}

export function afterActionSuccess(callback) {
  setTimeout(callback, 2000);
}

// Report the actual write result, including browsers without Clipboard API.
export async function copyWithResult(text, onDone) {
  try {
    if (typeof navigator !== "undefined" && navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(text);
    } else {
      return onDone(fallbackCopy(text));
    }
  } catch {
    return onDone(fallbackCopy(text));
  }
  onDone(true);
}

function fallbackCopy(text) {
  if (typeof document === "undefined" || !document.body) return false;
  const active = document.activeElement;
  const textarea = document.createElement("textarea");
  textarea.value = text;
  textarea.setAttribute("readonly", "");
  textarea.style.position = "fixed";
  textarea.style.opacity = "0";
  textarea.style.pointerEvents = "none";
  document.body.appendChild(textarea);
  textarea.select();
  try {
    return document.execCommand("copy") === true;
  } catch {
    return false;
  } finally {
    document.body.removeChild(textarea);
    active?.focus?.({ preventScroll: true });
  }
}

/**
 * Scrolls smoothly to the element with `id`, respecting prefers-reduced-motion.
 */
export function scrollToElement(id) {
  if (typeof document === "undefined") return;
  const target = document.getElementById(id);
  if (!target || typeof target.scrollIntoView !== "function") return;
  const reduced =
    typeof window !== "undefined" &&
    typeof window.matchMedia === "function" &&
    window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  target.scrollIntoView({
    behavior: reduced ? "auto" : "smooth",
    block: "center",
  });
}

/**
 * Moves keyboard focus to the element with `id`.
 */
export function focusElement(id) {
  if (typeof document === "undefined") return;
  const target = document.getElementById(id);
  if (!target || typeof target.focus !== "function") return;
  target.focus();
}

/** Opens the rendered navigation dialog with native focus containment. */
export function openNavigationDrawer(dismiss) {
  if (typeof window === "undefined") return;
  window.requestAnimationFrame(() => {
    const drawer = document.getElementById("pfip-mobile-drawer");
    if (!drawer || drawer.open) return;
    // Escape asks to close like the close button does, so the exit plays.
    drawer.addEventListener("cancel", (event) => {
      event.preventDefault();
      dismiss();
    });
    drawer.addEventListener("click", (event) => {
      if (event.target === drawer) dismiss();
    });
    drawer.showModal();
  });
}

/**
 * Plays the navigation drawer's exit (a CSS transition started by
 * `data-closing`) and calls `done` when it has finished, so the model removes
 * the dialog only after it has left the screen.
 */
export function closeNavigationDrawer(done) {
  if (typeof document === "undefined") {
    done();
    return;
  }
  const drawer = document.getElementById("pfip-mobile-drawer");
  if (!drawer || !drawer.open) {
    done();
    return;
  }
  if (drawer.dataset.closing === "true") return;
  drawer.dataset.closing = "true";
  const panel = drawer.querySelector(".pfip-drawer");
  window.setTimeout(done, panel ? longestTransitionMs(panel) : 0);
}

function longestTransitionMs(element) {
  const style = getComputedStyle(element);
  const durations = style.transitionDuration.split(",").map(parseCssTime);
  const delays = style.transitionDelay.split(",").map(parseCssTime);
  return Math.max(
    0,
    ...durations.map((duration, i) => duration + (delays[i % delays.length] || 0)),
  );
}

function parseCssTime(value) {
  const text = value.trim();
  const amount = parseFloat(text);
  if (Number.isNaN(amount)) return 0;
  return text.endsWith("ms") ? amount : amount * 1000;
}

/** Focuses an element after the application has rendered its new state. */
export function focusAfterRender(id, scroll) {
  if (typeof window === "undefined") return;
  window.requestAnimationFrame(() => {
    const target = document.getElementById(id);
    if (!target || !target.getClientRects().length) return;
    if (scroll) scrollToElement(id);
    target.focus({ preventScroll: true });
  });
}

let stashedDropFile = null;

/**
 * Captures a dropped File from a DOM DragEvent so Lustre can trigger multipart upload.
 * Returns the dropped filename or "" when no file was present.
 */
export function captureDropEventFile(event) {
  try {
    if (event && typeof event.preventDefault === "function") {
      event.preventDefault();
    }
    const files = event?.dataTransfer?.files;
    if (files && files.length > 0) {
      stashedDropFile = files[0];
      return String(files[0].name || "");
    }
    return "";
  } catch {
    return "";
  }
}

/**
 * Clears any stashed dropped file and resets `<input type="file" id={inputId}>`.
 */
export function clearSelectedFile(inputId) {
  stashedDropFile = null;
  if (typeof document === "undefined") return;
  const input = document.getElementById(inputId);
  if (input && "value" in input) {
    input.value = "";
  }
}

/**
 * Uploads the selected file from `<input id={inputId}>` (or the last dropped file)
 * to `POST /api/v1/documents` via `multipart/form-data` with the required CSRF header.
 * Invokes `onDone(statusCode, responseText)` (`statusCode === 0` on network/missing file).
 */
export function uploadDocumentFile(
  inputId,
  accountIdStr,
  kindStr,
  onDone,
) {
  if (typeof fetch === "undefined" || typeof FormData === "undefined") {
    onDone(0, "Envio de arquivo indisponível neste ambiente.");
    return;
  }

  let file = stashedDropFile;
  if (!file && typeof document !== "undefined") {
    const input = document.getElementById(inputId);
    if (input && input.files && input.files.length > 0) {
      file = input.files[0];
    }
  }

  if (!file) {
    onDone(
      400,
      JSON.stringify({
        error: {
          code: "validation",
          message: "Selecione ou solte um arquivo antes de enviar.",
        },
      }),
    );
    return;
  }

  const form = new FormData();
  form.append("file", file, file.name || "documento");
  if (accountIdStr && accountIdStr.trim() !== "") {
    form.append("account_id", accountIdStr.trim());
  }
  if (kindStr && kindStr.trim() !== "") {
    form.append("kind", kindStr.trim());
  }

  fetch("/api/v1/documents", {
    method: "POST",
    credentials: "same-origin",
    headers: {
      "X-PFIP-Requested-With": "pfip-web",
      Accept: "application/json",
    },
    body: form,
  })
    .then(async (resp) => {
      const text = await resp.text();
      stashedDropFile = null;
      if (typeof document !== "undefined") {
        const input = document.getElementById(inputId);
        if (input && "value" in input && resp.ok) {
          input.value = "";
        }
      }
      onDone(resp.status, text);
    })
    .catch(() => {
      onDone(0, "");
    });
}
