// Displays an ISO-8601 instant in a named IANA time zone through the
// platform's `Intl.DateTimeFormat`. The zone offset is never hard-coded: the
// browser's time zone database decides it, including any future change to the
// zone's rules (`docs/arquitetura/frontend.md`).
//
// Runs identically in the browser and under Node (`gleam test`).

// `YYYY-MM-DD` + `T` or space + `HH:MM[:SS[.fraction]]` + optional `Z` or
// `±HH:MM`. A value without a zone designator is read as UTC, which is the
// API's contract for instants.
const INSTANT =
  /^(\d{4})-(\d{2})-(\d{2})[Tt ](\d{2}):(\d{2})(?::(\d{2})(?:\.\d+)?)?(?:([Zz])|([+-])(\d{2}):(\d{2}))?$/;

const formatters = new Map();

function formatterFor(timeZone) {
  let formatter = formatters.get(timeZone);
  if (!formatter) {
    formatter = new Intl.DateTimeFormat("pt-BR", {
      timeZone,
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      hourCycle: "h23",
    });
    formatters.set(timeZone, formatter);
  }
  return formatter;
}

// Reads the instant as epoch milliseconds, or `null` when any field is out of
// range (e.g. `2026-02-30`, `24:00`).
function parseInstant(text) {
  const match = INSTANT.exec(text);
  if (!match) return null;
  const [, y, mo, d, h, mi, s = "00", , sign, offH, offM] = match;
  const year = Number(y);
  const month = Number(mo);
  const day = Number(d);
  const hour = Number(h);
  const minute = Number(mi);
  const second = Number(s);
  if (hour > 23 || minute > 59 || second > 59) return null;

  const local = new Date(Date.UTC(year, month - 1, day, hour, minute, second));
  // `Date.UTC` maps years 0-99 to 1900-1999; set the full year explicitly.
  local.setUTCFullYear(year, month - 1, day);
  if (
    local.getUTCFullYear() !== year ||
    local.getUTCMonth() !== month - 1 ||
    local.getUTCDate() !== day
  ) {
    return null;
  }

  if (sign === undefined) return local.getTime();
  const offsetHours = Number(offH);
  const offsetMinutes = Number(offM);
  if (offsetHours > 23 || offsetMinutes > 59) return null;
  const offsetMs = (offsetHours * 60 + offsetMinutes) * 60_000;
  return sign === "+" ? local.getTime() - offsetMs : local.getTime() + offsetMs;
}

/**
 * Formats `isoInstant` as `DD/MM/YYYY HH:MM` in the IANA zone `timeZone`.
 * Returns "" when the text is not a valid instant or the zone is unknown.
 */
export function formatInstantInZone(isoInstant, timeZone) {
  try {
    const epochMs = parseInstant(String(isoInstant).trim());
    if (epochMs === null) return "";
    const parts = {};
    for (const part of formatterFor(timeZone).formatToParts(epochMs)) {
      parts[part.type] = part.value;
    }
    const { day, month, year, hour, minute } = parts;
    if (!day || !month || !year || !hour || !minute) return "";
    return `${day}/${month}/${year} ${hour}:${minute}`;
  } catch {
    return "";
  }
}
