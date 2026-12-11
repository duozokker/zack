/** Parse a human-readable duration to seconds, or return null for invalid input. */
export function durationSeconds(input: string | number) {
  const maxSeconds = 366 * 86400;
  const seconds = rawSeconds(input);
  return Number.isFinite(seconds) && seconds >= 0 && seconds <= maxSeconds
    ? Math.round(seconds)
    : null;
}

function rawSeconds(input: string | number) {
  const value = typeof input === "string" ? input.trim() : input;
  let seconds = NaN;
  if (typeof value === "number") seconds = value * 60;
  else if (/^\d+:[0-5]\d(?::[0-5]\d)?$/.test(value)) {
    const [hours, minutes, remainder = 0] = value.split(":").map(Number);
    seconds = hours * 3600 + minutes * 60 + remainder;
  } else {
    const compound = /^(\d+)\s*h\s*(\d+)\s*m$/i.exec(value);
    if (compound) return Number(compound[1]) * 3600 + Number(compound[2]) * 60;
    const match = /^(\d+(?:[.,]\d+)?)\s*([hm]?)$/i.exec(value);
    if (match)
      seconds =
        Number(match[1].replace(",", ".")) *
        (match[2].toLowerCase() === "h" ? 3600 : 60);
  }
  return seconds;
}
