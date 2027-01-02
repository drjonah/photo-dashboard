export const num = (n: number) => n.toLocaleString("en-US");
export const count = (n: number, one: string, many = `${one}s`) => `${num(n)} ${n === 1 ? one : many}`;

export function bytes(n: number): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  while (n >= 1000 && i < units.length - 1) {
    n /= 1000;
    i++;
  }
  return `${n >= 100 || i === 0 ? Math.round(n) : n.toFixed(1).replace(/\.0$/, "")} ${units[i]}`;
}

export function seconds(s: number): string {
  s = Math.round(s);
  const two = (n: number) => String(n).padStart(2, "0");
  return s >= 3600 ? `${Math.floor(s / 3600)}:${two(Math.floor(s / 60) % 60)}:${two(s % 60)}` : `${Math.floor(s / 60)}:${two(s % 60)}`;
}

/** Photo times have no time zone. They are shown as the clock read where the photo was taken. */
export function date(s: string | null | undefined): Date | null {
  const m = s?.match(/^(\d{4})(?:-(\d\d))?(?:-(\d\d))?(?:T(\d\d):(\d\d)(?::(\d\d))?)?/);
  return m ? new Date(+m[1], +(m[2] ?? 1) - 1, +(m[3] ?? 1), +(m[4] ?? 0), +(m[5] ?? 0), +(m[6] ?? 0)) : null;
}

const fmt = (o: Intl.DateTimeFormatOptions) => {
  const f = new Intl.DateTimeFormat("en-US", o);
  return (d: Date | null) => (d && !isNaN(+d) ? f.format(d) : "No date");
};
const thisYear = new Date().getFullYear();
const dayNow = fmt({ weekday: "long", month: "long", day: "numeric" });
const dayThen = fmt({ weekday: "short", month: "short", day: "numeric", year: "numeric" });
/** A day, or only "2019" or "2019-07" when no more than that is known. */
export const day = (s: string | null) => {
  if (s && s.length < 8) return `Sometime in ${month(s)}`;
  const d = date(s);
  return d?.getFullYear() === thisYear ? dayNow(d) : dayThen(d);
};
const monthFmt = fmt({ month: "long", year: "numeric" });
export const month = (s: string | null) => (s?.length === 4 ? s : monthFmt(date(s)));
const monthNameFmt = fmt({ month: "long" });
export const monthName = (s: string | null) => monthNameFmt(date(s));
const time = fmt({ hour: "numeric", minute: "2-digit" });
export const clock = (s: string | null) => time(date(s));
const shortFmt = fmt({ month: "short", day: "numeric", year: "numeric" });
export const short = (s: string | null) => shortFmt(date(s));

type Dated = { taken: string | null; dated: string | null };
/** As much of the date as is known: a day, a month or a year. */
const known = (i: Dated) => i.taken!.slice(0, i.dated === "folder-year" ? 4 : i.dated === "folder-month" ? 7 : 10);
/** When a photo was taken. A guess says so, and doesn't pretend to know the time. */
export function when(i: Dated, time = false): string {
  if (!i.taken) return "No date";
  if (!i.dated) return time ? `${short(i.taken)}, ${clock(i.taken)}` : short(i.taken);
  const part = known(i);
  return part.length < 10 ? day(part) : `About ${short(part)}`;
}
/** The first and last day it can be from. */
export function within(i: Dated): { from: string; to: string } {
  const part = known(i);
  const d = date(part)!;
  if (part.length === 4) return { from: `${part}-01-01`, to: `${part}-12-31` };
  return { from: iso(d), to: part.length === 7 ? iso(new Date(d.getFullYear(), d.getMonth() + 1, 0)) : part };
}
/** What a guess is based on. The name or folder can be that of an exact copy. */
export const basis = (dated: string) =>
  dated.startsWith("name") ? "a file name" : dated.startsWith("folder") ? "a folder name" : "when the file was last changed";

const monthDayFmt = fmt({ month: "long", day: "numeric" });
export const monthDay = (d: Date) => monthDayFmt(d);
export const iso = (d: Date) => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;

export function range(a: string, b: string): string {
  const [x, y] = [date(a), date(b)];
  if (!x || !y) return "";
  if (iso(x) === iso(y)) return short(a);
  const m = (d: Date) => d.toLocaleDateString("en-US", { month: "short" });
  if (x.getFullYear() !== y.getFullYear()) return `${short(a)} to ${short(b)}`;
  return `${m(x)} ${x.getDate()} to ${x.getMonth() === y.getMonth() ? "" : `${m(y)} `}${y.getDate()}, ${y.getFullYear()}`;
}

export function ago(s: string | null): string {
  const d = date(s);
  if (!d) return "never";
  const mins = (Date.now() - +d) / 60000;
  if (mins < 2) return "just now";
  if (mins < 60) return `${Math.round(mins)} minutes ago`;
  if (mins < 60 * 24) return count(Math.round(mins / 60), "hour") + " ago";
  if (mins < 60 * 24 * 30) return count(Math.round(mins / 1440), "day") + " ago";
  return `on ${short(s)}`;
}

export const place = (i: { city: string | null; region: string | null; country: string | null }) =>
  [i.city, i.country === "United States" ? i.region : i.country].filter(Boolean).join(", ");
export const folderName = (dir: string) => dir.split("/").pop()!;
