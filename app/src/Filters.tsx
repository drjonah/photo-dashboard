import { useEffect, useRef, useState } from "react";
import { api, type Filter, type Sort } from "./api";
import { num } from "./format";
import { state, useAsk, useStore, type View } from "./store";
import { Icon, Menu, MenuItem } from "./ui";

const kinds = { photo: "Photos", video: "Videos", live: "Live photos", shot: "Screenshots" } as const;
const sorts: Record<Sort, string> = { new: "Newest first", old: "Oldest first", big: "Largest first" };
const sizes: [number, string][] = [[5e6, "Over 5 MB"], [20e6, "Over 20 MB"], [100e6, "Over 100 MB"], [1e9, "Over 1 GB"]];

/** How a page narrows down what it shows. `base` is the part that belongs to the page itself. */
export function FilterBar({ pile, base = {}, view, onView, sortable = true }: { sortable?: boolean; pile: string; base?: Filter; view: View; onView: (v: Partial<View>) => void }) {
  const f = view.filter;
  const all = { ...f, ...base };
  const drives = useStore(state)?.drives ?? [];
  // Each list shows what the other filters leave, so it never leads to an empty page.
  const facets = useAsk(() => api.facets(pile, all), [pile, all]);
  const people = useAsk(api.people, ["people"])?.filter((p) => p.name) ?? [];
  const set = (v: Partial<Filter>) => {
    const next: Filter = { ...f, ...v };
    for (const k of Object.keys(next) as (keyof Filter)[]) if (next[k] === undefined) delete next[k];
    onView({ filter: next });
  };
  const year = f.from && f.to && f.from.slice(0, 4) === f.to.slice(0, 4) ? f.from.slice(0, 4) : null;
  const on = Object.keys(f).filter((k) => k !== "q").length;
  const label = (text: string, active: boolean, clear: Partial<Filter>) => (
    <>
      {text}
      {active ? (
        <span role="button" aria-label={`Clear ${text}`} className="chip-x" onClick={(e) => (e.stopPropagation(), set(clear))}>
          <Icon name="close" size={12} />
        </span>
      ) : (
        <Icon name="down" size={12} />
      )}
    </>
  );
  const named = (list: [string | null, number][] | undefined) => (list ?? []).filter((x): x is [string, number] => !!x[0]);

  return (
    <div className="filters">
      {pile !== "live" && <Menu on={!!f.kind} label={label(f.kind ? kinds[f.kind] : "Type", !!f.kind, { kind: undefined })}>
        {(close) => (Object.keys(kinds) as (keyof typeof kinds)[]).map((k) => (
          <MenuItem key={k} on={f.kind === k} onClick={() => (set({ kind: f.kind === k ? undefined : k }), close())}>{kinds[k]}</MenuItem>
        ))}
      </Menu>}
      {(base.month === undefined || f.from || f.to) && <Menu on={!!(f.from || f.to)} label={label(year ?? (f.from || f.to ? "Dates" : "Date"), !!(f.from || f.to), { from: undefined, to: undefined })}>
        {(close) => (
          <>
            <div className="menu-dates">
              <label>From <input type="date" value={f.from ?? ""} onChange={(e) => set({ from: e.target.value || undefined })} /></label>
              <label>To <input type="date" value={f.to ?? ""} onChange={(e) => set({ to: e.target.value || undefined })} /></label>
            </div>
            <div className="menu-scroll">
              {named(facets?.years).map(([y, n]) => (
                <MenuItem key={y} on={year === y} note={num(n)} onClick={() => (set({ from: `${y}-01-01`, to: `${y}-12-31` }), close())}>{y}</MenuItem>
              ))}
            </div>
          </>
        )}
      </Menu>}
      <Menu on={!!(f.city || f.place)} label={label(f.city ?? (f.place === "yes" ? "With a place" : f.place === "no" ? "Without a place" : "Place"), !!(f.city || f.place), { city: undefined, place: undefined })}>
        {(close) => (
          <div className="menu-scroll">
            <MenuItem on={f.place === "yes"} onClick={() => (set({ place: "yes", city: undefined }), close())}>With a place</MenuItem>
            <MenuItem on={f.place === "no"} onClick={() => (set({ place: "no", city: undefined }), close())}>Without a place</MenuItem>
            {named(facets?.cities).map(([c, n]) => (
              <MenuItem key={c} on={f.city === c} note={num(n)} onClick={() => (set({ city: c, place: undefined }), close())}>{c}</MenuItem>
            ))}
          </div>
        )}
      </Menu>
      {!base.person && people.length > 0 && (
        <Menu on={!!f.person} label={label(people.find((p) => p.id === f.person)?.name ?? "Person", !!f.person, { person: undefined })}>
          {(close) => (
            <div className="menu-scroll">
              {people.map((p) => (
                <MenuItem key={p.id} on={f.person === p.id} note={num(p.count)} onClick={() => (set({ person: p.id }), close())}>{p.name}</MenuItem>
              ))}
            </div>
          )}
        </Menu>
      )}
      <Menu on={!!f.camera} label={label(f.camera === "-" ? "No camera" : (f.camera ?? "Camera"), !!f.camera, { camera: undefined })}>
        {(close) => (
          <div className="menu-scroll">
            {named(facets?.cameras).map(([c, n]) => (
              <MenuItem key={c} on={f.camera === c} note={num(n)} onClick={() => (set({ camera: c }), close())}>{c}</MenuItem>
            ))}
            <MenuItem on={f.camera === "-"} onClick={() => (set({ camera: "-" }), close())}>No camera</MenuItem>
          </div>
        )}
      </Menu>
      {drives.length > 1 && (
        <Menu on={!!f.sources} label={label(f.sources ? (drives.find((d) => d.id === f.sources![0])?.name ?? "Drive") : "Drive", !!f.sources, { sources: undefined })}>
          {(close) => drives.map((d) => (
            <MenuItem key={d.id} on={f.sources?.[0] === d.id} note={num(d.items)} onClick={() => (set({ sources: [d.id] }), close())}>{d.name}</MenuItem>
          ))}
        </Menu>
      )}
      <Menu on={!!f.min_size} label={label(sizes.find((s) => s[0] === f.min_size)?.[1] ?? "Size", !!f.min_size, { min_size: undefined })}>
        {(close) => sizes.map(([n, text]) => (
          <MenuItem key={n} on={f.min_size === n} onClick={() => (set({ min_size: n }), close())}>{text}</MenuItem>
        ))}
      </Menu>
      {f.box && <button className="chip on" onClick={() => set({ box: undefined })}>Area on the map <span className="chip-x"><Icon name="close" size={12} /></span></button>}
      {on > 1 && <button className="link" onClick={() => onView({ filter: f.q ? { q: f.q } : {} })}>Clear all</button>}
      <span className="grow" />
      {sortable && <Menu align="right" className="chip quiet sort" title={sorts[view.sort]} label={<><Icon name="sort" size={15} /><span>{sorts[view.sort]}</span><Icon name="down" size={12} /></>}>
        {(close) => (Object.keys(sorts) as Sort[]).map((s) => <MenuItem key={s} on={view.sort === s} onClick={() => (onView({ sort: s }), close())}>{sorts[s]}</MenuItem>)}
      </Menu>}
    </div>
  );
}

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
      {draft && <button aria-label="Clear search" onClick={() => setDraft("")}><Icon name="close" size={13} /></button>}
    </label>
  );
}
