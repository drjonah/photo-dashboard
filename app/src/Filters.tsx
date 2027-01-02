import { useEffect, useRef, useState, type ReactNode } from "react";
import { api, type Filter, type Sort } from "./api";
import { num, short } from "./format";
import { state, useAsk, useStore, type View } from "./store";
import { Icon, Menu, MenuItem, Switch } from "./ui";

const kinds = { photo: "Photos", video: "Videos", live: "Live photos", shot: "Screenshots" } as const;
const sorts: Record<Sort, string> = { new: "Newest first", old: "Oldest first", big: "Largest first" };
const sizes: [number, string][] = [[5e6, "Over 5 MB"], [20e6, "Over 20 MB"], [100e6, "Over 100 MB"], [1e9, "Over 1 GB"]];

type Part = "kind" | "date" | "place" | "person" | "camera" | "drive" | "size" | "fav" | "box";
type InUse = { part: Part; text: string; clear: Partial<Filter> };

/** The filters in use, in words, and how to take each one off. */
function useFilters(f: Filter): InUse[] {
  const drives = useStore(state)?.drives;
  const person = useAsk(api.people, ["people"], !f.person)?.find((p) => p.id === f.person);
  const date = (d: string) => short(`${d}T00:00:00`);
  const list: (InUse | false | undefined)[] = [
    !!f.kind && { part: "kind", text: kinds[f.kind], clear: { kind: undefined } },
    !!(f.from || f.to) && {
      part: "date",
      text: wholeYear(f) ?? (f.from === f.to ? date(f.from!) : f.from && f.to ? `${date(f.from)} to ${date(f.to)}` : f.from ? `From ${date(f.from)}` : `Until ${date(f.to!)}`),
      clear: { from: undefined, to: undefined },
    },
    !!(f.city || f.place) && { part: "place", text: f.city ?? (f.place === "yes" ? "With a place" : "Without a place"), clear: { city: undefined, place: undefined } },
    !!f.person && { part: "person", text: person?.name ?? "Person", clear: { person: undefined } },
    !!f.camera && { part: "camera", text: f.camera === "-" ? "No camera" : f.camera, clear: { camera: undefined } },
    !!f.sources && { part: "drive", text: drives?.find((d) => d.id === f.sources![0])?.name ?? "Drive", clear: { sources: undefined } },
    !!f.min_size && { part: "size", text: sizes.find((s) => s[0] === f.min_size)?.[1] ?? "Size", clear: { min_size: undefined } },
    !!f.fav && { part: "fav", text: "Favorites", clear: { fav: undefined } },
    !!f.box && { part: "box", text: "Area on the map", clear: { box: undefined } },
  ];
  return list.filter((x) => !!x);
}

const wholeYear = (f: Filter) => (f.from && f.to && f.from.slice(0, 4) === f.to.slice(0, 4) && f.from.endsWith("-01-01") && f.to.endsWith("-12-31") ? f.from.slice(0, 4) : null);

/** A filter with some parts changed. Parts that became undefined are left out. */
function changed(f: Filter, v: Partial<Filter>): Filter {
  const next: Filter = { ...f, ...v };
  for (const k of Object.keys(next) as (keyof Filter)[]) if (next[k] === undefined) delete next[k];
  return next;
}

type Props = { pile: string; base?: Filter; view: View; onView: (v: Partial<View>) => void };

/** Everything a page can be narrowed down by, behind one button. `base` is the part that belongs
 *  to the page itself. */
export function FilterMenu(props: Props) {
  const on = Object.keys(props.view.filter).some((k) => k !== "q");
  return (
    <Menu className="btn quiet" align="right" on={on} label={<><Icon name="filter" size={16} />Filter</>}>
      {() => <Panel {...props} />}
    </Menu>
  );
}

function Panel({ pile, base = {}, view, onView }: Props) {
  const f = view.filter;
  const all = { ...f, ...base };
  const drives = useStore(state)?.drives ?? [];
  const used = useFilters(f);
  // Each list shows what the other filters leave, so it never leads to an empty page.
  const facets = useAsk(() => api.facets(pile, all), [pile, all]);
  const people = useAsk(api.people, ["people"])?.filter((p) => p.name) ?? [];
  const [open, setOpen] = useState<Part | null>(null);
  const set = (v: Partial<Filter>) => onView({ filter: changed(f, v) });
  const named = (list: [string | null, number][] | undefined) => (list ?? []).filter((x): x is [string, number] => !!x[0]);

  /** One choice. Choosing it again takes it back. */
  const option = (text: string, on: boolean, v: Partial<Filter>, n?: number) => (
    <MenuItem key={text} on={on} note={n === undefined ? undefined : num(n)} onClick={() => set(on ? Object.fromEntries(Object.keys(v).map((k) => [k, undefined])) : v)}>{text}</MenuItem>
  );
  const part = (key: Part, name: string, options: () => ReactNode) => {
    const now = used.find((u) => u.part === key);
    return (
      <section key={key} className={open === key ? "open" : ""}>
        <button className="filter-row" aria-expanded={open === key} onClick={() => setOpen(open === key ? null : key)}>
          <span>{name}</span><small className={now ? "on" : ""}>{now?.text ?? "Any"}</small><Icon name="down" size={12} />
        </button>
        {open === key && <div className="filter-options">{options()}</div>}
      </section>
    );
  };
  return (
    <div className="filter-panel">
      {pile !== "live" && part("kind", "Type", () => (Object.keys(kinds) as (keyof typeof kinds)[]).map((k) => option(kinds[k], f.kind === k, { kind: k })))}
      {(base.month === undefined || f.from || f.to) && part("date", "Date", () => (
        <>
          <div className="menu-dates">
            <label>From <input type="date" value={f.from ?? ""} onChange={(e) => set({ from: e.target.value || undefined })} /></label>
            <label>To <input type="date" value={f.to ?? ""} onChange={(e) => set({ to: e.target.value || undefined })} /></label>
          </div>
          {named(facets?.years).map(([y, n]) => option(y, wholeYear(f) === y, { from: `${y}-01-01`, to: `${y}-12-31` }, n))}
        </>
      ))}
      {!base.place && part("place", "Place", () => (
        <>
          {option("With a place", f.place === "yes", { place: "yes", city: undefined })}
          {option("Without a place", f.place === "no", { place: "no", city: undefined })}
          {named(facets?.cities).map(([c, n]) => option(c, f.city === c, { city: c, place: undefined }, n))}
        </>
      ))}
      {!base.person && people.length > 0 && part("person", "Person", () => people.map((p) => option(p.name!, f.person === p.id, { person: p.id }, p.count)))}
      {part("camera", "Camera", () => (
        <>
          {named(facets?.cameras).map(([c, n]) => option(c, f.camera === c, { camera: c }, n))}
          {option("No camera", f.camera === "-", { camera: "-" })}
        </>
      ))}
      {drives.length > 1 && part("drive", "Drive", () => drives.map((d) => option(d.name, f.sources?.[0] === d.id, { sources: [d.id] }, d.items)))}
      {part("size", "File size", () => sizes.map(([n, text]) => option(text, f.min_size === n, { min_size: n })))}
      {!base.fav && <div className="filter-row"><span>Only favorites</span><Switch label="Only favorites" on={!!f.fav} onChange={(on) => set({ fav: on || undefined })} /></div>}
    </div>
  );
}

/** The filters in use. Nothing at all while there are none. */
export function FilterChips({ view, onView }: Pick<Props, "view" | "onView">) {
  const f = view.filter;
  const used = useFilters(f);
  if (!used.length) return null;
  return (
    <div className="chips">
      {used.map((u) => (
        <button key={u.part} className="chip on" aria-label={`Take off ${u.text}`} title="Take off" onClick={() => onView({ filter: changed(f, u.clear) })}>
          <span>{u.text}</span><Icon name="close" size={11} />
        </button>
      ))}
      {used.length > 1 && <button className="link" onClick={() => onView({ filter: f.q ? { q: f.q } : {} })}>Clear all</button>}
    </div>
  );
}

export function SortMenu({ sort, onSort }: { sort: Sort; onSort: (s: Sort) => void }) {
  return (
    <Menu align="right" className="btn quiet" title={sorts[sort]} label={<><Icon name="sort" size={16} /><span className="wide-only">{sorts[sort]}</span></>}>
      {(close) => (Object.keys(sorts) as Sort[]).map((s) => <MenuItem key={s} on={sort === s} onClick={() => (onSort(s), close())}>{sorts[s]}</MenuItem>)}
    </Menu>
  );
}

export const SizeSlider = ({ size, onSize }: { size: number; onSize: (n: number) => void }) => (
  <input className="size" type="range" min={100} max={360} value={size} aria-label="Photo size" title="Photo size" onChange={(e) => onSize(+e.target.value)} />
);

export function SearchBox({ value, onChange, placeholder }: { value: string; onChange: (q: string) => void; placeholder: string }) {
  const [draft, setDraft] = useState(value);
  const ref = useRef<HTMLInputElement>(null);
  const sent = useRef(value);
  useEffect(() => {
    if (value !== sent.current) setDraft(value);
    sent.current = value;
  }, [value]);
  useEffect(() => {
    if (draft === sent.current) return;
    const t = setTimeout(() => {
      sent.current = draft;
      onChange(draft);
    }, 180);
    return () => clearTimeout(t);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [draft]);
  useEffect(() => {
    const f = (e: KeyboardEvent) => {
      const slash = e.key === "/" && !/^(INPUT|TEXTAREA)$/.test((e.target as HTMLElement).tagName);
      if (slash || (e.metaKey && e.key === "f")) {
        e.preventDefault();
        ref.current?.select();
        ref.current?.focus();
      }
    };
    addEventListener("keydown", f);
    return () => removeEventListener("keydown", f);
  }, []);
  return (
    <label className="search">
      <Icon name="search" size={15} />
      <input
        ref={ref}
        value={draft}
        placeholder={placeholder}
        spellCheck={false}
        aria-label="Search"
        onChange={(e) => setDraft(e.target.value)}
        onKeyDown={(e) => {
          if (e.key !== "Escape") return;
          if (draft) setDraft("");
          else ref.current?.blur();
        }}
      />
      {!draft && <kbd>/</kbd>}
      {draft && <button aria-label="Clear search" onClick={() => setDraft("")}><Icon name="close" size={13} /></button>}
    </label>
  );
}
