import { useEffect, useRef, useState } from "react";
import { api, type Drive, type Folder, type Pulse } from "../api";
import { ago, bytes, count, num } from "../format";
import { Page } from "../Page";
import { act, go, pulse, state, useAsk, useStore } from "../store";
import { Confirm, Editable, Icon, IconButton, Menu, MenuItem } from "../ui";

export function Drives() {
  const s = useStore(state);
  const p = useStore(pulse);
  const volumes = useAsk(api.volumes, ["volumes"]);
  const drives = s?.drives ?? [];
  const free = volumes?.filter((v) => !v.added) ?? [];
  const add = (path: string | null) => act(() => api.addDrive(path), (r) => (r ? "Added. Reading it now" : null));
  return (
    <Page title="Drives" actions={<button className="btn" onClick={() => go("log")}><Icon name="calendar" size={15} />Activity</button>}>
      <div className="list drives">
        {!drives.length && <p className="lede">Add a drive or a folder with photos. Lumen reads it and changes nothing until you say so.</p>}
        {s?.sample && <p className="lede">These are made-up photos for trying Lumen out. Nothing here is yours.</p>}
        <Order drives={drives} />
        {drives.length > 1 && <p className="muted">When a photo is on more than one drive, the highest one here keeps it. Hold and drag to reorder.</p>}
        <div className="adds">
          {free.map((v) => (
            <button key={v.path} className="add" onClick={() => add(v.path)}><Icon name="plus" /><span><b>{v.name}</b><small>{bytes(v.used)} of {bytes(v.total)} used</small></span></button>
          ))}
          <button className="add" onClick={() => add(null)}><Icon name="folder" /><span><b>Choose a folder</b><small>On this Mac or any drive</small></span></button>
        </div>
        {s && drives.length > 0 && (
          <div className="analysis">
            <Icon name="search" />
            <span>
              <b>Search by what photos show</b>
              <small>
                {!s.analysis_left ? "Every photo has been looked at" : p?.index.paused ? `Paused, ${num(s.analysis_left)} left` : p?.index.running ? `Looking at photos on this Mac, ${num(p.index.total - p.index.done)} left` : `${num(s.analysis_left)} left. It goes on when drives aren't being read`}
              </small>
            </span>
            <span className="grow" />
            {s.analysis_left > 0 && <button className="btn" onClick={() => act(() => api.pauseIndex(!p?.index.paused))}>{p?.index.paused ? "Go on" : "Pause"}</button>}
          </div>
        )}
        {s && drives.length > 0 && p && <Meaning m={p.meaning} />}
      </div>
    </Page>
  );
}

/** Searching by what a photo looks like needs a model, which is only fetched when asked for. */
function Meaning({ m }: { m: Pulse["meaning"] }) {
  const use = (on: boolean) => act(() => api.useMeaning(on));
  const say = () => {
    if (m.ready) return "On. Describe a photo in any search, such as a dog on the beach. Suggestions learn from what you delete";
    if (m.working) return m.got < m.size ? `Downloading, ${bytes(m.got)} of ${bytes(m.size)}` : "Almost ready";
    if (m.error) return m.error;
    return `Find photos by describing them, and get suggestions that learn from you. Needs a ${bytes(m.size)} download, then runs on this Mac`;
  };
  return (
    <div className="analysis">
      <Icon name="idea" />
      <span>
        <b>Search by description</b>
        <small className={m.error && !m.working ? "bad" : ""}>{say()}</small>
        {m.working && <i className="bar wide"><b style={{ width: `${(m.got / m.size) * 100}%` }} /></i>}
      </span>
      <span className="grow" />
      {m.ready ? <Confirm ask="This deletes the model." yes="Turn off" onYes={() => use(false)}>Turn off</Confirm>
        : m.working ? <button className="btn" onClick={() => use(false)}>Cancel</button>
        : <button className="btn" onClick={() => use(true)}>{m.error ? "Try again" : "Turn on"}</button>}
    </div>
  );
}

/** Hold a drive and drag it up or down. */
function Order({ drives }: { drives: Drive[] }) {
  const [drag, setDrag] = useState<{ id: number; dy: number; to: number } | null>(null);
  const cards = useRef(new Map<number, HTMLElement>());
  const start = useRef<{ y: number; tops: number[]; heights: number[]; from: number } | null>(null);
  const [order, setOrder] = useState<number[] | null>(null);
  useEffect(() => setOrder(null), [drives]);
  const list = order ? order.map((id) => drives.find((d) => d.id === id)!).filter(Boolean) : drives;
  const ids = list.map((d) => d.id);
  const save = (next: number[]) => {
    setOrder(next);
    act(() => api.orderDrives(next));
  };

  const grab = (e: React.PointerEvent, from: number) => {
    if (e.button || (e.target as HTMLElement).closest("button:not(.grip), input, .menu, .tree, .confirm")) return;
    const el = e.currentTarget as HTMLElement;
    const rects = list.map((d) => cards.current.get(d.id)!.getBoundingClientRect());
    const begin = () => {
      start.current = { y: e.clientY, tops: rects.map((r) => r.top), heights: rects.map((r) => r.height), from };
      el.setPointerCapture(e.pointerId);
      setDrag({ id: list[from].id, dy: 0, to: from });
    };
    // The handle drags at once. Anywhere else has to be held first.
    if ((e.target as HTMLElement).closest(".grip")) return begin();
    const t = setTimeout(begin, 220);
    const stop = () => {
      clearTimeout(t);
      removeEventListener("pointermove", early);
      removeEventListener("pointerup", stop);
    };
    const early = (m: PointerEvent) => !start.current && Math.hypot(m.clientX - e.clientX, m.clientY - e.clientY) > 6 && stop();
    addEventListener("pointermove", early);
    addEventListener("pointerup", stop);
  };
  const moving = (e: React.PointerEvent) => {
    const s = start.current;
    if (!s || !drag) return;
    const dy = e.clientY - s.y;
    const mid = s.tops[s.from] + s.heights[s.from] / 2 + dy;
    let to = 0;
    s.tops.forEach((top, i) => i !== s.from && mid > top + s.heights[i] / 2 && to++);
    setDrag({ ...drag, dy, to });
  };
  const drop = () => {
    const s = start.current;
    start.current = null;
    if (!s || !drag) return;
    setDrag(null);
    if (drag.to === s.from) return;
    const next = [...ids];
    next.splice(drag.to, 0, next.splice(s.from, 1)[0]);
    save(next);
  };
  const shift = (i: number): number => {
    const s = start.current;
    if (!s || !drag) return 0;
    if (i === s.from) return drag.dy;
    const h = s.heights[s.from] + 12;
    if (i > s.from && i <= drag.to) return -h;
    if (i < s.from && i >= drag.to) return h;
    return 0;
  };
  const step = (i: number, by: number) => {
    const to = i + by;
    if (to < 0 || to >= ids.length) return;
    const next = [...ids];
    next.splice(to, 0, next.splice(i, 1)[0]);
    save(next);
  };
  return (
    <div className={`order${drag ? " dragging" : ""}`}>
      {list.map((d, i) => (
        <section
          key={d.id}
          ref={(el) => void (el ? cards.current.set(d.id, el) : cards.current.delete(d.id))}
          className={`drive${drag?.id === d.id ? " held-card" : ""}`}
          style={{ transform: drag ? `translateY(${shift(i)}px)` : undefined }}
          onPointerDown={(e) => grab(e, i)}
          onPointerMove={moving}
          onPointerUp={drop}
          onPointerCancel={() => ((start.current = null), setDrag(null))}
        >
          <Card d={d} grip={list.length > 1 && (
            <button className="grip" aria-label={`Move ${d.name}. Use the up and down arrows`} onKeyDown={(e) => {
              if (e.key === "ArrowUp") (e.preventDefault(), e.stopPropagation(), step(i, -1));
              if (e.key === "ArrowDown") (e.preventDefault(), e.stopPropagation(), step(i, 1));
            }}><Icon name="grip" /></button>
          )} />
        </section>
      ))}
    </div>
  );
}

function Card({ d, grip }: { d: Drive; grip: React.ReactNode }) {
  const p = useStore(pulse);
  const [folders, setFolders] = useState(false);
  const scanning = p?.scan?.drive === d.id;
  const waiting = p?.queue.includes(d.id);
  const st = scanning ? p!.scan!.status : null;
  const photos = d.kinds.rest;
  const other = Math.max(0, d.used - d.kinds.dup - d.kinds.shot - photos);
  const part = (b: number) => `${d.total ? Math.max(b > 0 ? 0.4 : 0, (b / d.total) * 100) : 0}%`;
  const legend: [string, string, number][] = [["rest", "Photos and videos", photos], ["shot", "Screenshots", d.kinds.shot], ["dup", "Extra copies", d.kinds.dup], ["other", "Everything else", other], ["free", "Free", Math.max(0, d.total - d.used)]];
  const line = scanning
    ? p!.scan!.stopping ? "Pausing" : st ? `${st.phase}, ${num(st.done)}${st.total ? ` of ${num(st.total)}` : ""}` : "Starting"
    : waiting ? "Waiting to be read"
    : !d.connected ? "Not plugged in. Its photos stay in the library"
    : d.scan_state === "paused" ? "Reading is paused"
    : d.scan_state === "new" ? "Not read yet"
    : `Read ${ago(d.last_scan)}`;
  return (
    <>
      <header>
        {grip}
        <Icon name="drive" size={24} />
        <div>
          <Editable value={d.name} label="Rename" onSave={(name) => act(() => api.renameDrive(d.id, name))} />
          <small>{num(d.items)} photos and videos. {line}{d.connected && !d.writable ? ". Read only" : ""}</small>
        </div>
        <span className="grow" />
        {scanning || waiting ? (
          <button className="btn" disabled={p?.scan?.stopping && scanning} onClick={() => act(() => api.pause(d.id))}><Icon name="pause" size={15} />Pause</button>
        ) : (
          <button className="btn" disabled={!d.connected} onClick={() => act(() => api.scan(d.id))}>{d.scan_state === "paused" ? "Go on" : d.scan_state === "new" ? "Read" : "Read again"}</button>
        )}
        <Menu align="right" className="icon-btn" label={<Icon name="more" />} title="More">
          {(close) => (
            <>
              <MenuItem onClick={() => (setFolders(!folders), close())}>{folders ? "Hide folders" : "Protect or skip folders"}</MenuItem>
              <div className="menu-confirm">
                <Confirm className="menu-item danger" ask="Its files stay where they are." yes="Remove" onYes={() => (close(), act(() => api.removeDrive(d.id), () => `${d.name} removed from Lumen`))}>Remove from Lumen</Confirm>
              </div>
            </>
          )}
        </Menu>
      </header>
      {scanning && st && st.total > 0 && <i className="bar wide"><b style={{ width: `${(st.done / st.total) * 100}%` }} /></i>}
      {d.error && <p className="bad-line"><Icon name="warn" size={15} />{d.error}</p>}
      {d.unreadable > 0 && !scanning && <p className="bad-line"><Icon name="warn" size={15} />{count(d.unreadable, "file or folder", "files and folders")} couldn't be read. Nothing known about them was removed.</p>}
      {d.total > 0 && (
        <>
          <div className="storage" role="img" aria-label={`${bytes(d.used)} of ${bytes(d.total)} used`}>
            {legend.slice(0, 4).map(([k, , b]) => b > 0 && <i key={k} className={`s-${k}`} style={{ width: part(b) }} />)}
          </div>
          <div className="legend">
            {legend.map(([k, name, b]) => (k === "free" || b > 0) && <span key={k}><i className={`s-${k}`} />{name}<b>{bytes(b)}</b></span>)}
          </div>
        </>
      )}
      {folders && <Tree source={d.id} dir="" />}
    </>
  );
}

function Tree({ source, dir }: { source: number; dir: string }) {
  const t = useAsk(() => api.tree(source, dir), [source, dir]);
  const [open, setOpen] = useState<Set<string>>(new Set());
  if (!t) return null;
  if (!t.folders.length) return dir ? null : <p className="muted tree">No folders with photos.</p>;
  const rule = (f: Folder, to: "skip" | "protect") => {
    const next = f.rule === to ? null : to;
    return act(async () => {
      const r = await api.setRule(source, f.dir, next);
      if (r.rescan) await api.scan(source);
    }, () => (next === "protect" ? `${f.name} is protected. Nothing in it can be deleted` : next === "skip" ? `${f.name} is skipped` : `${f.name} is back to normal`));
  };
  return (
    <ul className={dir ? "" : "tree"}>
      {t.folders.map((f) => (
        <li key={f.dir}>
          <div>
            <IconButton icon={open.has(f.dir) ? "down" : "next"} label="Show folders" onClick={() => setOpen((s) => { const n = new Set(s); if (!n.delete(f.dir)) n.add(f.dir); return n; })} />
            <Icon name="folder" size={16} /><span>{f.name}</span><small>{f.items ? num(f.items) : ""}</small>
            <span className="grow" />
            {f.from_above ? <small>{f.from_above === "protect" ? "Protected" : "Skipped"} with its folder</small> : (
              <>
                <button className={`chip${f.rule === "protect" ? " on" : ""}`} onClick={() => rule(f, "protect")}><Icon name="lock" size={13} />{f.rule === "protect" ? "Protected" : "Protect"}</button>
                <button className={`chip${f.rule === "skip" ? " on" : ""}`} onClick={() => rule(f, "skip")}>{f.rule === "skip" ? "Skipped" : "Skip"}</button>
              </>
            )}
          </div>
          {open.has(f.dir) && <Tree source={source} dir={f.dir} />}
        </li>
      ))}
    </ul>
  );
}
