import { useEffect, useRef, useState } from "react";
import { api, closePic, pic, type Filter, type FolderMatch, type Group, type Member } from "../api";
import { FilterChips, FilterMenu, SearchBox, SortMenu } from "../Filters";
import { bytes, clock, count, folderName, num, seconds, when } from "../format";
import { Back, Page } from "../Page";
import { act, decide, look, say, state, undo, useAsk, usePref, useStore, useView, viewing } from "../store";
import { Done } from "./Cleanup";
import { Empty, Icon, IconButton, Segments, useKeys } from "../ui";

const STEP = 40;
const without = ({ q: _, ...rest }: Filter): Filter => rest;
const scrolls = new Map<string, number>();

export function Groups({ similar }: { similar: boolean }) {
  const page = similar ? "sim" : "dup";
  const [view, setView] = useView(page);
  const [mode, setMode] = usePref<"all" | "one" | "folders">(`mode-${page}`, "all");
  const [limit, setLimit] = useState(STEP);
  const [one, setOne] = useState(0);
  // In the list each group is changed on its own. One at a time, it stays for the next one.
  const [open, setOpen] = useState<Set<string>>(new Set());
  const key = JSON.stringify(view);
  useEffect(() => (setLimit(STEP), setOne(0)), [key]);
  const s = useStore(state);
  const offset = mode === "one" ? one : 0;
  const got = useAsk(() => api.groups(similar, view.filter, view.sort, offset, mode === "one" ? 2 : limit), [page, view, mode, offset, limit], mode === "folders");
  const pile = s?.piles[page];
  const folders = mode === "folders" && !similar;
  const safe = useAsk(() => api.grid("dup", { ...view.filter, safe: true }, "big"), [view.filter], similar);
  // Deciding takes the last group away from under the one on screen.
  useEffect(() => {
    if (mode === "one" && got && one >= got.total && one > 0) setOne(Math.max(0, got.total - 1));
  }, [got, one, mode]);

  const body = () => {
    if (folders) return <Folders />;
    if (!got) return <div className="fill" />;
    if (!got.total) {
      return Object.keys(view.filter).length ? (
        <Empty icon="search" title="Nothing matches"><button className="btn" onClick={() => setView({ filter: {} })}>Clear filters</button></Empty>
      ) : (
        <Done pile={page} title={similar ? "No similar photos left" : "No duplicates left"} />
      );
    }
    if (mode === "one") return <OneGroup key={got.groups[0]?.key} group={got.groups[0]} after={got.groups[1]} at={one} total={got.total} onAt={setOne} />;
    return (
      <Scroll id={`${page}?${key}`} onEnd={() => got.groups.length < got.total && setLimit(got.groups.length + STEP)} more={got.groups.length}>
        {got.groups.map((g) => (similar ? <Alike key={g.key} group={g} close={open.has(g.key)} onClose={(on) => setOpen((was) => new Set(on ? [...was, g.key] : [...was].filter((k) => k !== g.key)))} /> : <Copies key={g.key} group={g} />))}
      </Scroll>
    );
  };
  return (
    <Page
      title={<><Back to="cleanup" />{similar ? "Similar" : "Duplicates"}</>}
      sub={folders ? "Folders that are already somewhere else" : got && pile && got.total > 0 && (similar ? count(got.total, "group") : `${count(pile.count, "extra copy", "extra copies")}, ${bytes(pile.bytes)}`)}
      actions={!similar && !folders && safe && safe.ids.length > 0 && (
        <button className="btn primary" title="One of each stays" onClick={() => decide(safe.ids, "delete")}>Stage all {num(safe.ids.length)}</button>
      )}
      search={!folders && <SearchBox value={view.filter.q ?? ""} placeholder="Search" onChange={(q) => setView({ filter: q ? { ...view.filter, q } : without(view.filter) })} />}
      tools={
        <>
          <Segments value={mode} options={similar ? [["all", "All"], ["one", "One at a time"]] : [["all", "Photos"], ["one", "One at a time"], ["folders", "Folders"]]} onChange={setMode} />
          {!folders && <FilterMenu pile={page} view={view} onView={setView} />}
          {!folders && <SortMenu sort={view.sort} onSort={(sort) => setView({ sort })} />}
        </>
      }
      chips={!folders && <FilterChips view={view} onView={setView} />}
    >
      {body()}
    </Page>
  );
}

/** A long list that remembers where it was and asks for more near its end. */
function Scroll({ id, onEnd, more, children }: { id: string; onEnd: () => void; more: number; children: React.ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    ref.current!.scrollTop = scrolls.get(id) ?? 0;
  }, [id]);
  const asked = useRef(0);
  return (
    <div className="list" ref={ref} onScroll={(e) => {
      const el = e.currentTarget;
      scrolls.set(id, el.scrollTop);
      if (el.scrollTop + el.clientHeight * 2 > el.scrollHeight && asked.current !== more) {
        asked.current = more;
        onEnd();
      }
    }}>
      {children}
    </div>
  );
}

const shape = (i: Member) => (i.width && i.height ? i.width / i.height : 4 / 3);
const box = (i: Member, px: number) => ({ aspectRatio: `${shape(i)}`, background: i.placeholder ?? undefined, maxHeight: px });
const driveName = (drives: { id: number; name: string }[] | undefined, id: number) => drives?.find((d) => d.id === id)?.name ?? "";

const keepAll = (g: Group) => act(() => api.keepAll(g.key), () => "All of them kept", true);

/** The same file in several places. What differs is where they are, so that is what is shown. */
function Copies({ group, big }: { group: Group; big?: boolean }) {
  const drives = useStore(state)?.drives;
  const keep = group.items.find((i) => !i.is_extra) ?? group.items[0];
  if (!keep) return null;
  const extras = group.items.filter((i) => i.is_extra && !i.protected && i.decision !== "delete");
  return (
    <section className={`copies${big ? " big-group" : ""}`}>
      <button data-photo={keep.id} className="copies-pic" style={box(keep, 1000)} onClick={() => look([keep.id], 0)} aria-label="Open"><img src={pic(keep.id, big ? 2048 : 480)} alt="" /></button>
      <div>
        <header>
          <b>{keep.name}</b>
          <small>{[keep.taken && when(keep), keep.city, `${bytes(keep.size)} each`].filter(Boolean).join(" · ")}</small>
          <span className="grow" />
          <button className="btn" onClick={() => keepAll(group)}>Keep all<kbd hidden={!big}>K</kbd></button>
          <button className="btn del" disabled={!extras.length} onClick={() => act(() => api.markExtras([group.key]), (n) => `${count(n, "extra copy", "extra copies")} staged`, true)}>
            <Icon name="trash" size={15} />{extras.length === 1 ? "Stage the extra" : `Stage ${extras.length} extras`}<kbd hidden={!big}>D</kbd>
          </button>
        </header>
        <ul>
          {group.items.map((i) => {
            const kept = i.id === keep.id;
            const off = drives?.find((d) => d.id === i.source)?.connected === false;
            return (
              <li key={i.id} className={kept ? "kept" : i.decision === "delete" ? "gone" : ""}>
                <button className="radio" disabled={kept} aria-label={kept ? "Keeping this one" : "Keep this one"} title={kept ? "Keeping this one" : "Keep this one"} onClick={() => act(() => api.keeper(i.id, false))}><Icon name="check" size={12} /></button>
                <b>{driveName(drives, i.source)}</b>
                <span title={i.rel}>{i.rel}</span>
                <small>{[i.live ? "With its video" : "", i.protected ? "Protected" : "", off ? "Not plugged in" : "", kept ? "Keep" : i.decision === "delete" ? "Staged" : i.decision === "keep" ? "Kept too" : "Extra"].filter(Boolean).join(" · ")}</small>
              </li>
            );
          })}
        </ul>
      </div>
    </section>
  );
}

const what = (g: Group) => (g.items[0]?.kind === "video" ? "video" : "photo");
const mp = (i: Member) => (i.width && i.height ? (i.width * i.height) / 1e6 : 0);

const shut = (i: Member) => (!i.closed ? "" : i.closed === 1 ? "Eyes closed" : `${i.closed} with eyes closed`);

/** Lookalikes side by side, with what is better about each one. Photos can be changed for the faces
 *  in them, and then each row is one person. */
function Alike({ group, big, close, onClose }: { group: Group; big?: boolean; close: boolean; onClose: (on: boolean) => void }) {
  const items = group.items;
  const wanted = close && group.faces !== 0;
  // In an order of its own, so that choosing another one to keep changes nothing.
  const asked = items.map((i) => i.id).sort((a, b) => a - b);
  const got = useAsk(() => api.closeups(asked).then((r) => ({ ...r, of: asked })), [asked], !wanted);
  // The photos stay until the faces are here.
  const rows = wanted && got?.rows.length && items.every((i) => got.of.includes(i.id)) ? got.rows : null;
  const keep = items.find((i) => i.keeper === i.id || !i.is_extra) ?? items[0];
  if (!keep) return null;
  const most = Math.max(...items.map(mp));
  const ids = items.map((i) => i.id);
  const others = items.filter((i) => i.id !== keep.id && !i.protected && i.decision !== "delete").length;
  // A few are shown whole, side by side. More than that scroll sideways.
  const fits = !big && items.length <= 5;
  const tile = (i: Member) => {
    const kept = i.id === keep.id;
    return (
      <figure key={i.id} className={`${kept ? "kept" : ""}${i.decision === "delete" ? " gone" : ""}`} style={fits && !rows ? { flex: `${shape(i)} 1 0`, maxWidth: shape(i) * 300 } : undefined}>
        {rows ? rows.map((row, n) => <Face key={n} face={row[got!.of.indexOf(i.id)]} id={i.id} onOpen={() => look(ids, ids.indexOf(i.id), false, true)} />) : <button data-photo={i.id} className="alike-pic" style={box(i, 2000)} onClick={() => look(ids, ids.indexOf(i.id), false, true)} aria-label="Compare up close"><img src={pic(i.id, big ? 2048 : 480)} alt="" /></button>}
        <figcaption>
          <button className="radio" disabled={kept} aria-label={kept ? "Keeping this one" : "Keep this one"} title={kept ? "Keeping this one" : "Keep this one"} onClick={() => act(() => api.keeper(i.id, true))}><Icon name="check" size={12} /></button>
          <span>
            <b>{kept ? "Keep" : i.decision === "delete" ? "Staged" : i.decision === "keep" ? "Kept too" : i.dated ? when(i) : clock(i.taken)}</b>
            <small>
              <em className={mp(i) === most && items.some((o) => mp(o) < most) ? "best" : ""}>{i.width ? `${i.width} × ${i.height}` : ""}</em> {bytes(i.size)}{i.kind === "video" && i.duration ? ` · ${seconds(i.duration)}` : ""}{i.edited ? " · Edited" : ""}{i.fav ? " · Favorite" : ""}
            </small>
            {(i.reason || shut(i)) && <small>{shut(i) && <em className="shut">{shut(i)}</em>}{i.reason && shut(i) && " · "}{i.reason}</small>}
          </span>
          <IconButton icon="trash" label={i.decision === "delete" ? "Take back" : "Stage this one"} on={i.decision === "delete"} disabled={!!i.protected} onClick={() => decide([i.id], i.decision === "delete" ? null : "delete")} />
        </figcaption>
      </figure>
    );
  };
  return (
    <section className={`alike-group${big ? " big-group" : ""}`}>
      <header>
        <b>{[keep.taken && when(keep), keep.city].filter(Boolean).join(", ") || "No date"}</b>
        <small>{count(items.length, what(group))}</small>
        <span className="grow" />
        {wanted && got && !got.rows.length && <small>{got.unread ? "Plug in the drive to see faces" : "No faces found"}</small>}
        {group.faces !== 0 && <button className={`btn${close ? " on" : ""}`} aria-pressed={close} onClick={() => onClose(!close)}><Icon name="person" size={15} />Compare faces<kbd hidden={!big}>C</kbd></button>}
        <button className="btn" onClick={() => keepAll(group)}>Keep all<kbd hidden={!big}>K</kbd></button>
        <button className="btn del" disabled={!others} onClick={() => markOthers(group)}><Icon name="trash" size={15} />Keep one, stage {others}<kbd hidden={!big}>D</kbd></button>
      </header>
      <div className={`alike-row${rows ? " close" : fits ? " fits" : ""}`} style={rows ? ({ "--rows": rows.length } as React.CSSProperties) : undefined}>{items.map(tile)}</div>
    </section>
  );
}

function Face({ face, id, onOpen }: { face: { n: number; closed: boolean } | null; id: number; onOpen: () => void }) {
  const [none, setNone] = useState(false);
  if (!face || none) return <div className="face none">{face ? "Can't be shown" : "Not found here"}</div>;
  return (
    <button className="face" onClick={onOpen} aria-label={face.closed ? "Eyes closed. Open the photo" : "Open the photo"}>
      <img src={closePic(id, face.n)} alt="" onError={() => setNone(true)} />
      {face.closed && <span>Eyes closed</span>}
    </button>
  );
}

const markOthers = (g: Group) => act(() => api.markSimilar(g.key), (n) => (n ? `${count(n, what(g))} staged` : "The others don't look enough like the kept one. Choose them yourself."), true);

function OneGroup({ group, after, at, total, onAt }: { group?: Group; after?: Group; at: number; total: number; onAt: (n: number) => void }) {
  const [close, setClose] = usePref("faces", false);
  // Cutting out faces takes a moment, so the next ones are made while looking at these.
  useEffect(() => {
    if (close && after?.similar && after.faces !== 0) api.closeups(after.items.map((i) => i.id)).catch(() => {});
  }, [close, after?.key]);
  const go = (n: number) => onAt(Math.max(0, Math.min(total - 1, n)));
  useKeys((e) => {
    if (viewing.get() || !group) return;
    if (e.key === "z") return undo(), true;
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    switch (e.key) {
      case "k": keepAll(group); return true;
      case "d": group.similar ? markOthers(group) : act(() => api.markExtras([group.key]), (n) => `${count(n, "extra copy", "extra copies")} staged`, true); return true;
      case "c": if (!group.similar || group.faces === 0) return; setClose(!close); return true;
      case "s": case "ArrowRight": go(at + 1); return true;
      case "ArrowLeft": go(at - 1); return true;
      case "1": case "2": case "3": case "4": case "5": case "6": case "7": case "8": case "9": {
        const i = group.items[+e.key - 1];
        if (i) act(() => api.keeper(i.id, !!group.similar));
        return true;
      }
    }
  });
  if (!group) return <div className="fill" />;
  return (
    <div className="one-group">
      {group.similar ? <Alike group={group} big close={close} onClose={setClose} /> : <Copies group={group} big />}
      <div className="one-keys">
        <IconButton icon="undo" label="Undo (Z)" onClick={undo} />
        <IconButton icon="back" label="Previous" onClick={() => go(at - 1)} disabled={at === 0} />
        <span className="one-at">{num(at + 1)} of {num(total)}</span>
        <IconButton icon="next" label="Next" onClick={() => go(at + 1)} disabled={at + 1 >= total} />
      </div>
    </div>
  );
}

// ---- whole folders ----

function Folders() {
  const list = useAsk(() => api.folders(), ["folders"]);
  const [open, setOpen] = useState<string | null>(null);
  if (!list) return <div className="fill" />;
  if (!list.length) return <Empty icon="folder" title="No folder is mostly copies of another one" />;
  return <div className="list">{list.map((m) => {
    const key = `${m.source}/${m.dir}`;
    return <Folder key={key} m={m} open={open === key} onOpen={() => setOpen(open === key ? null : key)} />;
  })}</div>;
}

function Folder({ m, open, onOpen }: { m: FolderMatch; open: boolean; onOpen: () => void }) {
  const drives = useStore(state)?.drives;
  const d = useAsk(() => api.folderDetail(m.source, m.dir, 300), [m.source, m.dir], !open);
  const [diff, setDiff] = useState(false);
  const left = m.total - m.clear;
  const pairs = d?.pairs.filter((p) => !diff || p.why !== "copy") ?? [];
  const why = { copy: "", only: "Only here", protected: "Protected", kept: "Kept here" };
  const end = (source: number, dir: string, note: string) => (
    <div className="end"><Icon name="folder" size={20} /><span><b>{dir ? folderName(dir) : driveName(drives, source)}</b><small title={dir}>{dir ? `${driveName(drives, source)} / ${dir}` : "The whole drive"}</small><small>{note}</small></span></div>
  );
  return (
    <section className="folder">
      <header>
        {end(m.source, m.dir, left ? `${num(m.clear)} of ${num(m.total)} are copies` : `All ${num(m.total)} are copies`)}
        <Icon name="next" size={18} />
        {end(m.keeper_source, m.keeper_dir, m.keeper_folders > 1 ? `and ${count(m.keeper_folders - 1, "other folder")}` : "Stays")}
        <span className="grow" />
        <button className="btn" onClick={onOpen} aria-expanded={open}>{open ? "Close" : "Compare"}</button>
        <button className="btn del" onClick={() => act(() => api.markFolder(m.source, m.dir), (n) => (n ? `${count(n, "copy", "copies")} staged` : (say("Nothing here is safe to mark", "bad"), null)), true)}>
          <Icon name="trash" size={15} />Stage {num(m.clear)}, {bytes(m.bytes)}
        </button>
      </header>
      {open && d && (
        <>
          {left > 0 && <Segments value={diff ? "diff" : "all"} options={[["all", `All ${num(m.total)}`], ["diff", `Not copied ${num(left)}`]]} onChange={(v) => setDiff(v === "diff")} />}
          <div className="pairs">
            {pairs.map((p) => (
              <div key={p.item.id} className={p.why}>
                <button onClick={() => look(p.keeper ? [p.item.id, p.keeper.id] : [p.item.id], 0, false, true)} aria-label={p.item.name}><img src={pic(p.item.id)} alt="" loading="lazy" /></button>
                <small title={p.item.rel}>{p.item.name}</small>
                <small className={p.why === "copy" ? "" : "stay"} title={p.keeper?.rel}>{p.keeper ? p.keeper.rel : why[p.why]}</small>
              </div>
            ))}
          </div>
          {d.total > d.pairs.length && <p className="muted">The first {num(d.pairs.length)} of {num(d.total)} are shown.</p>}
        </>
      )}
    </section>
  );
}
