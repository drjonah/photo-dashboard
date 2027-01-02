import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import { api, bytes, fileUrl, thumbUrl, type Drive, type Item, type State } from "./api";

type Route =
  | "library" | "search" | "events" | "favorites" | "albums" | "day"
  | "clean" | "dup" | "sim" | "shot" | "rest" | "trash" | "drives" | "history" | "settings" | "map" | "album";

function parseHash(): { route: Route; q: string; album?: number; event?: number } {
  const raw = location.hash.replace(/^#\/?/, "") || "library";
  const [path, query] = raw.split("?");
  const params = new URLSearchParams(query || "");
  const parts = path.split("/").filter(Boolean);
  if (parts[0] === "search") return { route: "search", q: params.get("q") || "" };
  if (parts[0] === "clean") return { route: (parts[1] as Route) || "clean", q: "" };
  if (parts[0] === "albums" && parts[1]) return { route: "album", q: "", album: Number(parts[1]) };
  if (parts[0] === "events" && parts[1]) return { route: "events", q: "", event: Number(parts[1]) };
  const known: Route[] = ["library", "search", "events", "favorites", "albums", "day", "clean", "dup", "sim", "shot", "rest", "trash", "drives", "history", "settings", "map"];
  return { route: (known.includes(parts[0] as Route) ? parts[0] : "library") as Route, q: params.get("q") || "" };
}

function go(path: string) {
  location.hash = path;
}

function Thumb({ item, selected, onOpen, onSelect, clean }: { item: Item; selected?: boolean; onOpen?: () => void; onSelect?: () => void; clean?: boolean }) {
  const [src, setSrc] = useState<string | null>(null);
  useEffect(() => {
    let live = true;
    thumbUrl(item.id).then((u) => { if (live) setSrc(u); });
    return () => { live = false; };
  }, [item.id]);
  return (
    <div className={`tile ${selected ? "sel" : ""}`} onClick={() => (clean ? onSelect?.() : onOpen?.())} onDoubleClick={onOpen}>
      {src ? <img src={src} alt={item.name} /> : <div style={{ width: "100%", height: "100%", background: item.placeholder || "#222" }} />}
      {item.offline && <span className="badge">Offline</span>}
      {item.kind === "video" && <span className="badge">Video</span>}
      {item.similar && !item.is_extra && <span className="badge">Similar</span>}
      <button className={`heart ${item.fav ? "on" : ""}`} onClick={(e) => { e.stopPropagation(); api.fav(item.id); }}>♥</button>
    </div>
  );
}

function Grid({ items, selected, clean, onOpen, onSelect }: { items: Item[]; selected?: Set<number>; clean?: boolean; onOpen: (item: Item, i: number) => void; onSelect?: (item: Item, i: number, shift: boolean) => void }) {
  return (
    <div className="grid">
      {items.map((item, i) => (
        <Thumb key={item.id} item={item} clean={clean} selected={selected?.has(item.id)} onOpen={() => onOpen(item, i)} onSelect={() => onSelect?.(item, i, false)} />
      ))}
    </div>
  );
}

export default function App() {
  const [route, setRoute] = useState(parseHash);
  const [state, setState] = useState<State | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState(route.q);
  useEffect(() => { setQuery(route.q); }, [route.q, route.route]);
  const [viewer, setViewer] = useState<{ items: Item[]; index: number } | null>(null);
  const searchRef = useRef<HTMLInputElement>(null);

  const refresh = useCallback(async () => {
    try {
      setState(await api.state());
    } catch (e) {
      setError(String(e));
    }
  }, []);

  useEffect(() => {
    refresh();
    const t = setInterval(refresh, 1500);
    const onHash = () => setRoute(parseHash());
    window.addEventListener("hashchange", onHash);
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "/" && !(e.target instanceof HTMLInputElement)) {
        e.preventDefault();
        searchRef.current?.focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => { clearInterval(t); window.removeEventListener("hashchange", onHash); window.removeEventListener("keydown", onKey); };
  }, [refresh]);

  const scanning = state?.drives.some((d) => d.scan_state === "scanning" || d.scan);
  const title = useMemo(() => {
    const names: Record<string, string> = {
      library: "Library", search: "Search", events: "Events", favorites: "Favorites", albums: "Albums", album: "Album",
      day: "On this day", clean: "Clean", dup: "Duplicates", sim: "Similar", shot: "Screenshots", rest: "Everything else",
      trash: "To Delete", drives: "Drives", history: "History", settings: "Settings", map: "Map",
    };
    return names[route.route] || "Lumen";
  }, [route.route]);

  return (
    <div className="app">
      <aside className="sidebar">
        <div className="brand">
          <svg viewBox="0 0 24 24" fill="none"><circle cx="12" cy="12" r="9" stroke="#F5A524" strokeWidth="2"/><circle cx="12" cy="12" r="3" fill="#F5A524"/></svg>
          Lumen
        </div>
        <nav className="nav">
          <div className="nav-label">FIND</div>
          {[
            ["library", "Library"], ["search", "Search"], ["events", "Events"], ["favorites", "Favorites"],
            ["albums", "Albums"], ["day", "On this day"], ["map", "Map"],
          ].map(([id, label]) => (
            <button key={id} className={route.route === id || (id === "albums" && route.route === "album") ? "on" : ""} onClick={() => go("/" + id)}>{label}</button>
          ))}
          <div className="nav-label" style={{ marginTop: 12 }}>CLEAN</div>
          {[
            ["clean", "Clean", ""],
            ["dup", "Duplicates", state?.piles.dup?.count],
            ["sim", "Similar", state?.piles.sim?.count],
            ["shot", "Screenshots", state?.piles.shot?.count],
            ["rest", "Everything else", state?.piles.rest?.count],
            ["trash", "To Delete", state?.piles.marked?.count],
          ].map(([id, label, count]) => (
            <button key={String(id)} className={route.route === id ? "on" : ""} onClick={() => go(id === "clean" ? "/clean" : id === "trash" ? "/trash" : "/clean/" + id)}>
              <span>{label}</span>{count !== "" && count != null ? <span className="count">{count}</span> : null}
            </button>
          ))}
          <div className="nav-label" style={{ marginTop: 12 }}>DRIVES</div>
          {(state?.drives || []).map((d) => (
            <div className="drive-mini" key={d.id}>
              <div className="name">{d.name}</div>
              <div className="meta">{d.connected ? `${bytes(d.used)} · ${d.items} items` : "Offline"}</div>
              <div className="bar"><span style={{ width: `${d.total ? Math.min(100, (d.used / d.total) * 100) : 0}%` }} /></div>
            </div>
          ))}
          <button className={route.route === "drives" ? "on" : ""} onClick={() => go("/drives")}>Manage drives</button>
          <button className={route.route === "history" ? "on" : ""} onClick={() => go("/history")}>History</button>
          <button className={route.route === "settings" ? "on" : ""} onClick={() => go("/settings")}>Settings</button>
        </nav>
      </aside>
      <section className="main">
        <div className={`progress ${scanning || state?.index?.running ? "on" : ""}`} />
        <div className="top">
          <h1>{title}</h1>
          <input
            ref={searchRef}
            className="search"
            placeholder="Search photos, places, text, or describe a moment"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => { if (e.key === "Enter") go("/search?q=" + encodeURIComponent(query)); }}
          />
          <button className="btn" disabled={!state?.can_undo} onClick={async () => { await api.undo(); refresh(); }}>Undo</button>
        </div>
        <div className="content">
          {error && <div className="banner">{error}</div>}
          {state?.drives.filter((d) => d.error || d.unreadable).map((d) => (
            <div className="banner" key={d.id}>{d.error || `${d.unreadable} folders on ${d.name} could not be read`}</div>
          ))}
          <Page route={route} state={state} refresh={refresh} open={(items, index) => setViewer({ items, index })} />
        </div>
      </section>
      {viewer && <Viewer items={viewer.items} index={viewer.index} onClose={() => { setViewer(null); refresh(); }} onIndex={(i) => setViewer({ ...viewer, index: i })} />}
    </div>
  );
}

function Page({ route, state, refresh, open }: { route: ReturnType<typeof parseHash>; state: State | null; refresh: () => void; open: (items: Item[], index: number) => void }) {
  if (!state) return <div className="empty">Opening library…</div>;
  if (!state.drives.length && route.route !== "drives" && route.route !== "settings") {
    return (
      <div className="empty">
        <h2>Add a folder of photos</h2>
        <p>Lumen reads the files and never changes them until you confirm a move.</p>
        <button className="btn primary" onClick={() => go("/drives")}>Add a drive</button>
      </div>
    );
  }
  switch (route.route) {
    case "library": return <Library open={open} />;
    case "search": return <Search q={route.q} open={open} />;
    case "events": return <Events id={route.event} open={open} />;
    case "favorites": return <Favorites open={open} />;
    case "albums": return <Albums />;
    case "album": return <Album id={route.album!} open={open} refresh={refresh} />;
    case "day": return <OnThisDay open={open} />;
    case "clean": return <CleanHome state={state} />;
    case "dup": case "sim": return <Groups pile={route.route} refresh={refresh} open={open} />;
    case "shot": case "rest": return <Pile pile={route.route} refresh={refresh} open={open} />;
    case "trash": return <Trash refresh={refresh} />;
    case "drives": return <Drives state={state} refresh={refresh} />;
    case "history": return <History />;
    case "settings": return <Settings state={state} refresh={refresh} />;
    case "map": return <MapView />;
    default: return null;
  }
}

type DayRow = { day: string; count: number; year: string };

function Library({ open }: { open: (items: Item[], i: number) => void }) {
  const [timeline, setTimeline] = useState<any>(null);
  const [days, setDays] = useState<Record<string, Item[]>>({});
  const parentRef = useRef<HTMLDivElement>(null);
  useEffect(() => { api.timeline().then(setTimeline); }, []);
  const rows: DayRow[] = useMemo(() => {
    const list: DayRow[] = [];
    for (const y of timeline?.years || []) for (const m of y.months || []) for (const d of m.days || []) {
      list.push({ day: d.day, count: d.count, year: String(y.year) });
    }
    return list;
  }, [timeline]);
  const virtualizer = useVirtualizer({
    count: rows.length,
    getScrollElement: () => parentRef.current,
    estimateSize: (i) => 48 + Math.ceil((rows[i]?.count || 1) / 7) * 148,
    overscan: 4,
  });
  const visible = virtualizer.getVirtualItems().map((v) => v.index).join(",");
  useEffect(() => {
    for (const idx of visible.split(",").filter(Boolean).map(Number)) {
      const day = rows[idx]?.day;
      if (!day || days[day]) continue;
      api.library("", 0, 200, day).then((res) => setDays((prev) => prev[day] ? prev : { ...prev, [day]: res.items }));
    }
  }, [visible, rows, days]);
  if (!timeline) return <div className="muted">Loading timeline…</div>;
  if (!timeline.total) return <div className="empty"><h2>No photos yet</h2><p>Scan a drive to fill the library.</p></div>;
  return (
    <div className="library-scroll" ref={parentRef}>
      <div style={{ height: virtualizer.getTotalSize(), position: "relative" }}>
        {virtualizer.getVirtualItems().map((v) => {
          const row = rows[v.index];
          const items = days[row.day] || [];
          return (
            <div key={row.day} data-index={v.index} ref={virtualizer.measureElement} style={{ position: "absolute", top: 0, left: 0, width: "100%", transform: `translateY(${v.start}px)` }}>
              {(v.index === 0 || rows[v.index - 1].year !== row.year) && <h2>{row.year}</h2>}
              <div className="day">{row.day} · {row.count}</div>
              <Grid items={items} onOpen={(item) => open(items, items.findIndex((x) => x.id === item.id))} />
            </div>
          );
        })}
      </div>
    </div>
  );
}

function Search({ q, open }: { q: string; open: (items: Item[], i: number) => void }) {
  const [res, setRes] = useState<{ items: Item[]; total: number } | null>(null);
  useEffect(() => { if (q) api.search(q).then(setRes); else setRes({ items: [], total: 0 }); }, [q]);
  if (!q) return <div className="empty"><h2>Search the library</h2><p>Try a place, a year, a camera, or words in the photo.</p></div>;
  if (!res) return <div className="muted">Searching…</div>;
  if (!res.items.length) return <div className="empty"><h2>No photos match.</h2></div>;
  return (
    <div>
      <p className="muted">{res.total} matches for “{q}”</p>
      <Grid items={res.items} onOpen={(_, i) => open(res.items, i)} />
      <div className="row" style={{ marginTop: 12 }}>
        {res.items.slice(0, 12).map((it) => <span key={it.id} className="muted">{it.name}: {(it.why || []).join(", ")}</span>)}
      </div>
    </div>
  );
}

function Events({ id, open }: { id?: number; open: (items: Item[], i: number) => void }) {
  const [data, setData] = useState<any>(null);
  const [one, setOne] = useState<any>(null);
  useEffect(() => { api.events().then(setData); }, []);
  useEffect(() => { if (id) api.event(id).then(setOne); else setOne(null); }, [id]);
  if (one) {
    const items: Item[] = one.items || [];
    return <div><button className="btn" onClick={() => go("/events")}>Back</button><h2>{one.name}</h2><Grid items={items} onOpen={(_, i) => open(items, i)} /></div>;
  }
  if (!data) return <div className="muted">Grouping events…</div>;
  const cards = [...(data.trips || []), ...(data.events || [])];
  if (!cards.length) return <div className="empty"><h2>No events yet</h2><p>Events appear after photos have dates.</p></div>;
  return (
    <div className="cards">
      {cards.map((ev) => (
        <button className="card" key={ev.id} onClick={() => go("/events/" + ev.id)} style={{ textAlign: "left", color: "inherit" }}>
          <Cover id={ev.cover} />
          <div className="body"><strong>{ev.name}</strong><div className="muted">{ev.count} photos</div></div>
        </button>
      ))}
    </div>
  );
}

function Cover({ id }: { id?: number }) {
  const [src, setSrc] = useState<string | null>(null);
  useEffect(() => { if (id) thumbUrl(id).then(setSrc); }, [id]);
  return src ? <img src={src} alt="" /> : <div className="ph" />;
}

function Favorites({ open }: { open: (items: Item[], i: number) => void }) {
  const [items, setItems] = useState<Item[] | null>(null);
  useEffect(() => { api.favorites().then((r) => setItems(r.items)); }, []);
  if (!items) return null;
  if (!items.length) return <div className="empty"><h2>No favorites yet</h2><p>Press F or the heart on a photo.</p></div>;
  return <Grid items={items} onOpen={(_, i) => open(items, i)} />;
}

function Albums() {
  const [albums, setAlbums] = useState<{ id: number; name: string; count: number }[]>([]);
  const [name, setName] = useState("");
  const load = () => api.albums().then((r) => setAlbums(r.albums));
  useEffect(() => { load(); }, []);
  return (
    <div>
      <div className="row" style={{ marginBottom: 16 }}>
        <input className="search" value={name} onChange={(e) => setName(e.target.value)} placeholder="New album" />
        <button className="btn primary" onClick={async () => { if (name.trim()) { await api.createAlbum(name.trim()); setName(""); load(); } }}>Create</button>
      </div>
      <div className="cards">
        {albums.map((a) => (
          <button className="card" key={a.id} onClick={() => go("/albums/" + a.id)} style={{ textAlign: "left", color: "inherit" }}>
            <div className="ph" />
            <div className="body"><strong>{a.name}</strong><div className="muted">{a.count} photos</div></div>
          </button>
        ))}
      </div>
    </div>
  );
}

function Album({ id, open, refresh }: { id: number; open: (items: Item[], i: number) => void; refresh: () => void }) {
  const [items, setItems] = useState<Item[]>([]);
  useEffect(() => { api.albumItems(id).then((r) => setItems(r.items)); }, [id]);
  return (
    <div>
      <div className="row" style={{ marginBottom: 12 }}>
        <button className="btn" onClick={() => go("/albums")}>Back</button>
        <button className="btn danger" onClick={async () => { await api.deleteAlbum(id); refresh(); go("/albums"); }}>Delete album</button>
      </div>
      <Grid items={items} onOpen={(_, i) => open(items, i)} />
    </div>
  );
}

function OnThisDay({ open }: { open: (items: Item[], i: number) => void }) {
  const [data, setData] = useState<any>(null);
  useEffect(() => { api.onThisDay().then(setData); }, []);
  if (!data) return null;
  if (!data.total) return <div className="empty"><h2>Nothing from this day in past years</h2></div>;
  return (
    <div>
      {(data.years || []).map((y: any) => (
        <section key={y.year}>
          <div className="day">{y.year}</div>
          <Grid items={y.items} onOpen={(_: Item, i: number) => open(y.items, i)} />
        </section>
      ))}
    </div>
  );
}

function CleanHome({ state }: { state: State }) {
  const free = Object.values(state.piles).reduce((n, p) => n + (p.bytes || 0), 0);
  return (
    <div>
      <div className="empty" style={{ paddingTop: 12 }}>
        <h2>{bytes(state.piles.dup?.bytes + state.piles.shot?.bytes)}</h2>
        <p>you can review across {state.drives.length} drives</p>
        <button className="btn primary" onClick={() => go("/clean/dup")}>Review and free space</button>
      </div>
      <div className="cards">
        {[
          ["dup", "Duplicates", state.piles.dup],
          ["sim", "Similar shots", state.piles.sim],
          ["shot", "Screenshots", state.piles.shot],
          ["rest", "Everything else", state.piles.rest],
        ].map(([id, label, pile]: any) => (
          <button className="card" key={id} onClick={() => go("/clean/" + id)} style={{ textAlign: "left", color: "inherit" }}>
            <div className="body"><strong>{label}</strong><div className="muted">{pile?.count || 0} photos</div><div>{bytes(pile?.bytes)}</div></div>
          </button>
        ))}
      </div>
      <p className="muted" style={{ marginTop: 24 }}>Nothing is deleted until you confirm. Every last copy is protected.</p>
      {!!state.folders?.length && <p className="muted">{state.folders.length} folders are mostly copies.</p>}
      <span hidden>{free}</span>
    </div>
  );
}

function Groups({ pile, refresh, open }: { pile: string; refresh: () => void; open: (items: Item[], i: number) => void }) {
  const [groups, setGroups] = useState<any[]>([]);
  const [total, setTotal] = useState(0);
  const load = async (offset = 0) => {
    const res = await api.pileGroups(pile, offset, 40);
    setTotal(res.total);
    setGroups((g) => offset ? [...g, ...res.groups] : res.groups);
  };
  useEffect(() => { load(0); }, [pile]);
  if (!groups.length) return <div className="empty"><h2>Nothing in this pile</h2></div>;
  return (
    <div>
      {groups.map((g) => (
        <div className="group" key={g.key}>
          <div className="group-head">
            <strong>{g.items.length} {pile === "sim" ? "lookalikes" : "copies"}</strong>
            <div className="row">
              <button className="btn" onClick={async () => { await api.keepAll(g.key); refresh(); load(0); }}>Keep all</button>
              <button className="btn primary" onClick={async () => { pile === "sim" ? await api.markSimilar(g.key) : await api.markExtras([g.key]); refresh(); load(0); }}>
                {pile === "sim" ? "Mark others" : "Mark extras"}
              </button>
            </div>
          </div>
          <div className="grid">
            {g.items.map((item: Item, i: number) => (
              <div key={item.id}>
                <Thumb item={item} onOpen={() => open(g.items, i)} selected={item.id === item.keeper} />
                <button className="btn" style={{ width: "100%", marginTop: 4 }} onClick={async () => { await api.keeper(item.id, pile === "sim"); load(0); }}>Keep this</button>
              </div>
            ))}
          </div>
        </div>
      ))}
      {groups.length < total && <button className="btn" onClick={() => load(groups.length)}>Show more</button>}
    </div>
  );
}

function Pile({ pile, refresh, open }: { pile: string; refresh: () => void; open: (items: Item[], i: number) => void }) {
  const [items, setItems] = useState<Item[]>([]);
  const [total, setTotal] = useState(0);
  const [sel, setSel] = useState<Set<number>>(new Set());
  const load = async (offset = 0) => {
    const res = await api.pileItems(pile, offset, 120);
    setTotal(res.total);
    setItems((prev) => offset ? [...prev, ...res.items] : res.items);
  };
  useEffect(() => { load(0); setSel(new Set()); }, [pile]);
  useEffect(() => {
    const onKey = async (e: KeyboardEvent) => {
      if (e.key === "d" || e.key === "D") { await api.decide([...sel], "delete"); refresh(); load(0); setSel(new Set()); }
      if (e.key === "k" || e.key === "K") { await api.decide([...sel], "keep"); refresh(); load(0); setSel(new Set()); }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [sel]);
  return (
    <div>
      <div className="toolbar" style={{ paddingLeft: 0 }}>
        <span>{sel.size} selected</span>
        <button className="btn" disabled={!sel.size} onClick={async () => { await api.decide([...sel], "keep"); refresh(); load(0); setSel(new Set()); }}>Keep</button>
        <button className="btn danger" disabled={!sel.size} onClick={async () => { await api.decide([...sel], "delete"); refresh(); load(0); setSel(new Set()); }}>Delete</button>
      </div>
      <Grid items={items} clean selected={sel} onOpen={(_, i) => open(items, i)} onSelect={(item) => {
        const next = new Set(sel); next.has(item.id) ? next.delete(item.id) : next.add(item.id); setSel(next);
      }} />
      {items.length < total && <button className="btn" onClick={() => load(items.length)}>Show more</button>}
    </div>
  );
}

function Trash({ refresh }: { refresh: () => void }) {
  const [review, setReview] = useState<any>(null);
  const [trash, setTrash] = useState<any>(null);
  const [allowLast, setAllowLast] = useState(false);
  const [allowShots, setAllowShots] = useState(false);
  const load = async () => { setReview(await api.review()); setTrash(await api.trash()); };
  useEffect(() => { load(); }, []);
  if (!review) return null;
  const markedItems: Item[] = [...(review.copy?.items || []), ...(review.last?.items || []), ...(review.last_shot?.items || []), ...(review.waiting?.items || [])];
  const marked = (review.copy?.count || 0) + (review.last?.count || 0) + (review.last_shot?.count || 0) + (review.waiting?.count || 0);
  const moved = trash?.count ?? trash?.items?.length ?? 0;
  const ready = (review.copy?.count || 0) + (allowLast ? review.last?.count || 0 : 0) + (allowShots ? review.last_shot?.count || 0 : 0);
  return (
    <div>
      <p>{marked} marked · {bytes((review.copy?.bytes || 0) + (review.last?.bytes || 0) + (review.last_shot?.bytes || 0) + (review.waiting?.bytes || 0))}</p>
      <p className="muted">Click a photo to unmark it. Restore and Empty apply after files have been moved.</p>
      {markedItems.length > 0 && <Grid items={markedItems} clean onOpen={() => {}} onSelect={async (item) => { await api.decide([item.id], null); refresh(); load(); }} />}
      <label className="check"><input type="checkbox" checked={allowLast} onChange={(e) => setAllowLast(e.target.checked)} /> Include last copies</label>
      <label className="check"><input type="checkbox" checked={allowShots} onChange={(e) => setAllowShots(e.target.checked)} /> Include last screenshots</label>
      <div className="row">
        <button className="btn primary" disabled={!ready} onClick={async () => { await api.move(ready, allowLast, allowShots); refresh(); load(); }}>Move to To Delete</button>
        <button className="btn" disabled={!moved} onClick={async () => { await api.restore(); refresh(); load(); }}>Restore all</button>
        <button className="btn danger" disabled={!moved} onClick={async () => { if (confirm("Delete these files for good?")) { await api.empty(moved, allowLast); refresh(); load(); } }}>Empty</button>
      </div>
      {moved > 0 && (
        <div style={{ marginTop: 16 }}>
          <h3>{moved} moved · {bytes(trash?.bytes)}</h3>
          <table>
            <tbody>
              {(trash?.items || []).map((row: any) => (
                <tr key={row.id}><td>{row.rel}</td><td>{bytes(row.size)}</td><td>{row.last ? "No other copy" : ""}</td></tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {review.need?.length > 0 && <div className="banner">Plug in the drives that still hold the kept copies.</div>}
    </div>
  );
}

function Drives({ state, refresh }: { state: State; refresh: () => void }) {
  const [volumes, setVolumes] = useState<any[]>([]);
  const [folders, setFolders] = useState<{ id: number; dir: string; tree: any } | null>(null);
  useEffect(() => { api.volumes().then(setVolumes).catch(() => setVolumes([])); }, [state.rev]);
  const openFolders = async (id: number, dir = "") => {
    setFolders({ id, dir, tree: await api.tree(id, dir) });
  };
  return (
    <div>
      <div className="row" style={{ marginBottom: 16 }}>
        <button className="btn primary" onClick={async () => {
          const pick = await api.pickDrive();
          if (pick.path) { await api.addDrive(pick.path); refresh(); }
        }}>Add folder</button>
      </div>
      {state.drives.map((d: Drive, i) => (
        <div className="group" key={d.id}>
          <div className="group-head">
            <div>
              <strong>{d.name}</strong>
              <div className="muted">{d.connected ? "Connected" : "Unplugged"} · {d.connected ? d.path : ""} · {d.items} items · {d.scan_state}</div>
              {d.scan && <div className="muted">{d.scan.phase} {d.scan.done}/{d.scan.total || "…"}</div>}
            </div>
            <div className="row">
              <button className="btn" onClick={async () => { await api.scan(d.id); refresh(); }}>Scan</button>
              <button className="btn" onClick={async () => { await api.pause(d.id); refresh(); }}>Pause</button>
              <button className="btn" onClick={() => openFolders(d.id)}>Folders</button>
              <button className="btn" onClick={async () => {
                const name = prompt("Drive name", d.name);
                if (name) { await api.renameDrive(d.id, name); refresh(); }
              }}>Rename</button>
              <button className="btn" disabled={i === 0} onClick={async () => {
                const ids = state.drives.map((x) => x.id); [ids[i - 1], ids[i]] = [ids[i], ids[i - 1]]; await api.orderDrives(ids); refresh();
              }}>Move up</button>
              <button className="btn danger" onClick={async () => { if (confirm("Remove this drive from Lumen? Files stay on disk.")) { await api.removeDrive(d.id); refresh(); } }}>Remove</button>
            </div>
          </div>
          <div className="muted">Photos {bytes(d.kinds?.rest)} · Duplicates {bytes(d.kinds?.dup)} · Screenshots {bytes(d.kinds?.shot)}</div>
        </div>
      ))}
      {folders && (
        <div className="group">
          <div className="group-head">
            <strong>Folders{folders.dir ? ` · ${folders.dir}` : ""}</strong>
            <button className="btn" onClick={() => setFolders(null)}>Close</button>
          </div>
          <p className="muted">Skipped folders are ignored. Photos in protected folders are compared, but can never be deleted.</p>
          {(folders.tree.folders || []).map((f: any) => (
            <div className="row" key={f.dir} style={{ marginBottom: 8 }}>
              <button className="btn" onClick={() => openFolders(folders.id, f.dir)}>{f.name}</button>
              <span className="muted">{f.items} items</span>
              <select value={f.rule || ""} onChange={async (e) => { await api.setRule(folders.id, f.dir, e.target.value || null); openFolders(folders.id, folders.dir); refresh(); }}>
                <option value="">Include</option>
                <option value="protect">Protect</option>
                <option value="skip">Skip</option>
              </select>
            </div>
          ))}
        </div>
      )}
      <h3>Mounted volumes</h3>
      {volumes.length === 0 && <p className="muted">No extra volumes are mounted. Use Add folder to pick a directory on this Mac.</p>}
      {volumes.map((v) => (
        <div className="row" key={v.path} style={{ marginBottom: 8 }}>
          <span>{v.name}</span><span className="muted">{v.path}</span>
          {!v.added && <button className="btn" onClick={async () => { await api.addDrive(v.path, v.name); refresh(); }}>Add</button>}
        </div>
      ))}
    </div>
  );
}

function History() {
  const [rows, setRows] = useState<any[]>([]);
  useEffect(() => { api.log().then(setRows); }, []);
  if (!rows.length) return <div className="empty"><h2>No history yet</h2></div>;
  return (
    <table>
      <thead><tr><th>When</th><th>Action</th><th>Drive</th><th>Path</th></tr></thead>
      <tbody>{rows.map((r) => <tr key={r.id}><td>{r.at}</td><td>{r.action}</td><td>{r.drive}</td><td>{r.path}</td></tr>)}</tbody>
    </table>
  );
}

function Settings({ state, refresh }: { state: State; refresh: () => void }) {
  return (
    <div>
      <p>Labels and text are read on this Mac with Apple Vision. Nothing from your photos is uploaded.</p>
      <button className="btn primary" onClick={async () => { await api.indexStart(); refresh(); }}>Read labels and places</button>
      <p className="muted">{state.index?.vision || 0} of {state.index?.photos || 0} photos indexed{state.index?.running ? " · working" : ""}</p>
      <hr style={{ borderColor: "#2a2a2a" }} />
      <p>Natural-language search stays off until you turn it on. The model is about {state.clip.download_label}.</p>
      {state.clip.enabled
        ? <button className="btn" onClick={async () => { await api.clipDisable(); refresh(); }}>Turn off CLIP</button>
        : <button className="btn" onClick={async () => { try { await api.clipEnable(); refresh(); } catch (e) { alert(String(e)); } }}>Turn on CLIP</button>}
      <p className="muted">Last copies need a separate approval. Protected folders cannot be marked. Moves never overwrite.</p>
    </div>
  );
}

function MapView() {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    let map: any;
    (async () => {
      const maplibregl = await import("maplibre-gl");
      await import("maplibre-gl/dist/maplibre-gl.css");
      if (!ref.current) return;
      map = new maplibregl.Map({
        container: ref.current,
        style: { version: 8, sources: {}, layers: [{ id: "bg", type: "background", paint: { "background-color": "#121212" } }] },
        center: [0, 20],
        zoom: 1.2,
      });
      const pts = await api.points("library", 2);
      map.on("load", () => {
        map.addSource("pts", { type: "geojson", data: { type: "FeatureCollection", features: pts.map((p) => ({ type: "Feature", geometry: { type: "Point", coordinates: [p.lon, p.lat] }, properties: { n: p.n } })) } });
        map.addLayer({ id: "pts", type: "circle", source: "pts", paint: { "circle-color": "#F5A524", "circle-radius": 6 } });
      });
    })();
    return () => map?.remove();
  }, []);
  return <div className="map" ref={ref} />;
}

function Viewer({ items, index, onClose, onIndex }: { items: Item[]; index: number; onClose: () => void; onIndex: (i: number) => void }) {
  const item = items[index];
  const [detail, setDetail] = useState<Item | null>(null);
  const [src, setSrc] = useState<string | null>(null);
  const [orig, setOrig] = useState<string | null>(null);
  useEffect(() => {
    if (!item) return;
    api.item(item.id).then(setDetail).catch(() => setDetail(item));
    thumbUrl(item.id, 1200).then(setSrc);
    api.original(item.id).then((o) => setOrig(o.online && o.path ? fileUrl(o.path) : null));
  }, [item?.id]);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
      if (e.key === "ArrowRight") onIndex(Math.min(items.length - 1, index + 1));
      if (e.key === "ArrowLeft") onIndex(Math.max(0, index - 1));
      if (e.key === "f" || e.key === "F") api.fav(item.id);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [index, item, items.length]);
  if (!item) return null;
  const info = detail || item;
  return (
    <div className="viewer">
      <div className="stage">
        {info.kind === "video" && orig ? <video src={orig} controls autoPlay /> : (orig && info.kind !== "video" ? <img src={orig} alt={info.name} /> : src ? <img src={src} alt={info.name} /> : null)}
        {info.offline && <div className="banner" style={{ position: "absolute", top: 16 }}>{info.offline_message || "Plug in the drive to open the original."}</div>}
      </div>
      <aside className="inspector">
        <button className="btn" onClick={onClose}>Close</button>
        <h2>{info.name}</h2>
        <p className="muted">{info.taken || "No date"}</p>
        <p>{info.camera || "Unknown camera"}</p>
        <p>{[info.city, info.drive].filter(Boolean).join(" · ")}</p>
        <p className="muted">{info.path}</p>
        <p>{bytes(info.size)}</p>
        <div className="row">
          <button className="btn" onClick={() => api.fav(info.id)}>Favorite</button>
          <button className="btn" onClick={() => api.reveal(info.id)}>Reveal</button>
          <button className="btn" onClick={() => api.copy(info.id)}>Copy to Desktop</button>
        </div>
      </aside>
    </div>
  );
}
