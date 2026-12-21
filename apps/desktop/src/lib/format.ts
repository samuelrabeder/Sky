/**
 * 1536 -> "1.5 KB", 3_200_000_000 -> "3.2 GB". Decimal units, as disks and model hubs show them.
 * With a `locale` the number uses that language's decimal separator ("1,5 KB" in German); the
 * units stay SI.
 */
export function formatBytes(bytes: number | null | undefined, locale?: string): string | null {
  if (bytes === null || bytes === undefined || !Number.isFinite(bytes) || bytes < 0) return null;
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1000;
    unit++;
  }
  const digits = unit === 0 || value >= 100 ? 0 : value >= 10 ? 1 : 2;
  let text = unit === 0 ? String(Math.round(value)) : trimZeros(value.toFixed(digits));
  if (locale !== undefined) text = Number(text).toLocaleString(locale, { maximumFractionDigits: 2, useGrouping: false });
  return `${text} ${units[unit]}`;
}

/** Shows an RFC 3339 timestamp as a local date, or the original text if it cannot be parsed. */
export function formatTimestamp(value: string | null | undefined, locale?: string): string | null {
  if (!value) return null;
  const date = new Date(value);
  if (Number.isNaN(date.getTime())) return value;
  return date.toLocaleString(locale, { dateStyle: "medium", timeStyle: "short" });
}

function trimZeros(text: string): string {
  return text.includes(".") ? text.replace(/\.?0+$/, "") : text;
}
