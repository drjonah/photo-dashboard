import { useEffect, useState } from "react";
import { api, facePic, fileUrl, pic, type Item } from "./api";
import { basis, bytes, clock, count, date, num, place, seconds, when, within } from "./format";
import { act, ADVANCE, AUTOPLAY, decide, favorite, go, lastSeen, look, say, setView, state, undo, useAsk, usePref, useStore, viewing, type Viewing } from "./store";
import { Editable, Icon, IconButton, Menu, MenuItem, useKeys } from "./ui";
import { PhoneViewer } from "./PhoneViewer";
import { FIT, ZoomPhoto, type View } from "./Zoom";

export function close() {
  const v = viewing.get();
  viewing.set(null);
  if (v) {
    lastSeen.set(null);
    lastSeen.set(v.ids[v.at]);
  }
}

export function AlbumMenu({ ids, label, className, align }: { ids: number[]; label: React.ReactNode; className?: string; align?: "left" | "right" }) {
  const albums = useStore(state)?.albums ?? [];
  const [name, setName] = useState("");
  return (
    <Menu label={label} className={className} align={align} title="Add to album">
      {(close) => (
        <>
          <div className="menu-scroll">
            {albums.map((a) => (
              <MenuItem key={a.id} note={num(a.count)} onClick={() => (close(), act(() => api.addToAlbum(a.id, ids), () => `Added to ${a.name}`))}>{a.name}</MenuItem>
            ))}
          </div>
          <form className="menu-new" onSubmit={(e) => {
            e.preventDefault();
            if (!name.trim()) return;
            act(() => api.createAlbum(name.trim(), ids), (a) => `Added to ${a.name}`);
            setName("");
            close();
          }}>
            <input placeholder="New album" aria-label="New album" value={name} maxLength={80} onChange={(e) => setName(e.target.value)} />
            <button className="btn" disabled={!name.trim()}>Add</button>
          </form>
        </>
      )}
    </Menu>
  );
}

export const copyOut = (ids: number[]) =>
  act(() => api.copyOut(ids), (r) => (r ? `${count(r.copied, "file")} copied to ${r.folder.split("/").pop()}` : null));

export function Viewer() {
  const v = useStore(viewing);
  // Photos on a phone have numbers below zero.
  if (v && v.ids[0] < 0) return <PhoneViewer {...v} />;
  return v ? <Open key={v.ids.length + ":" + v.ids[0]} {...v} /> : null;
}

function Open({ ids, at, next, same }: Viewing) {
  const id = ids[at];
  const fresh = useAsk(() => api.item(id), [id]);
  const item = fresh?.id === id ? fresh : undefined;
  const [info, setInfo] = usePref("info", true);
  const [advance] = usePref(ADVANCE.key, ADVANCE.first);
  const [autoplay] = usePref(AUTOPLAY.key, AUTOPLAY.first);
  const [view, setZoom] = useState<View>(FIT);
  const [playing, setPlaying] = useState(false);
  const albums = useStore(state)?.albums;
  useEffect(() => {
    if (!same) setZoom(FIT);
    setPlaying(false);
    for (const k of [at + 1, at - 1, at + 2]) if (ids[k]) new Image().src = pic(ids[k], 2048);
  }, [id, at, ids, same]);

  const film = item?.kind === "video" && item.original;
  useEffect(() => {
    if (autoplay && film) setPlaying(true);
  }, [id, autoplay, film]);

  const move = (i: number) => {
    if (i < 0 || i >= ids.length) return;
    look(ids, i, next, same);
  };
  const choose = async (to: "keep" | "delete" | "later") => {
    if (!item || item.state === "trashed") return;
    if (to === "delete" && item.protected) return say("This photo is in a protected folder", "bad");
    const off = item.decision === to;
    await decide([id], off ? null : to);
    const now = viewing.get(); // closed or moved on meanwhile: stay there
    const on = advance === "always" || (advance === "piles" && next);
    if (on && !off && now?.ids === ids && now.at === at) at + 1 < ids.length ? move(at + 1) : close();
  };
  useKeys((e) => {
    if (e.metaKey && e.key === "z") return undo(), true;
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    switch (e.key) {
      case "ArrowRight": case "ArrowDown": move(at + 1); return true;
      case "ArrowLeft": case "ArrowUp": move(at - 1); return true;
      case "Home": move(0); return true;
      case "End": move(ids.length - 1); return true;
      case "Escape": view.k > 1 ? setZoom(FIT) : close(); return true;
      case " ": item?.kind === "video" || item?.live ? setPlaying(!playing) : close(); return true;
      case "d": case "Backspace": case "Delete": choose("delete"); return true;
      case "k": choose("keep"); return true;
      case "l": if (!item?.clip) choose("later"); return true;
      case "f": if (item && !item.clip) favorite([id], !item.fav); return true;
      case "i": setInfo(!info); return true;
      case "z": undo(); return true;
    }
  });

  const ratio = item?.width && item.height ? item.width / item.height : 4 / 3;
  const clip = item?.kind === "video" ? id : item?.parts.find((p) => p.kind === "video")?.id;
  return (
    <div className={`viewer${info ? " with-info" : ""}`} role="dialog" aria-label="Photo">
      <header data-tauri-drag-region>
        <IconButton icon="back" label="Back" onClick={close} />
        <div className="viewer-title" data-tauri-drag-region>
          <b>{item ? when(item, true) : ""}</b>
          <small>{item && place(item)}</small>
        </div>
        <span className="viewer-at">{num(at + 1)} of {num(ids.length)}</span>
        {item && (
          <>
            {item.state === "trashed" ? (
              <button className="btn" onClick={() => act(() => api.restore([id]), (r) => (r.restored ? "Put back" : (r.held[0]?.why ?? null))).then(close)}>Put back</button>
            ) : (
              <>
                <button className={`btn keep${item.decision === "keep" ? " on" : ""}`} onClick={() => choose("keep")} title="Keep (K)"><Icon name="check" size={15} />{item.decision === "keep" ? "Kept" : item.clip ? "Keep clip" : "Keep"}</button>
                {!item.clip && (next || item.decision === "later") && <button className={`btn${item.decision === "later" ? " on" : ""}`} onClick={() => choose("later")} title={item.decision === "later" ? "Put back (L)" : "Decide later (L)"}><Icon name="later" size={15} />Later</button>}
                <button className={`btn del${item.decision === "delete" ? " on" : ""}`} disabled={!!item.protected} onClick={() => choose("delete")} title={item.protected ? "In a protected folder" : "Stage for deletion (D)"}><Icon name="trash" size={15} />{item.decision === "delete" ? "Staged" : item.clip ? "Stage clip" : "Stage"}</button>
              </>
            )}
            {!item.clip && (
              <>
                <IconButton icon="heart" label={item.fav ? "Remove from favorites (F)" : "Favorite (F)"} on={item.fav} fill={item.fav} onClick={() => favorite([id], !item.fav)} />
                <AlbumMenu ids={[id]} label={<Icon name="album" />} className="icon-btn" align="right" />
              </>
            )}
            <IconButton icon="copyout" label="Copy to a folder" disabled={!item.original} onClick={() => copyOut([id])} />
            <IconButton icon="reveal" label="Show in Finder" disabled={!item.original} onClick={() => act(() => api.reveal(id))} />
          </>
        )}
        <IconButton icon="info" label="Details (I)" on={info} onClick={() => setInfo(!info)} />
      </header>
      <div className="stage">
        {playing && clip ? <Clip id={clip} onEnd={() => item?.live && setPlaying(false)} loop={false} /> : (
          <ZoomPhoto id={id} ratio={ratio} color={item?.placeholder} view={view} onView={setZoom} />
        )}
        {clip && !playing && (
          <button className={`play${item?.live ? " live" : ""}`} onClick={() => setPlaying(true)} disabled={!item?.original} aria-label="Play">
            <Icon name={item?.live ? "live" : "play"} size={item?.live ? 18 : 34} fill={!item?.live} />{item?.live ? "Live" : ""}
          </button>
        )}
        {at > 0 && <button className="turn left" aria-label="Previous" onClick={() => move(at - 1)}><Icon name="back" size={26} /></button>}
        {at + 1 < ids.length && <button className="turn right" aria-label="Next" onClick={() => move(at + 1)}><Icon name="next" size={26} /></button>}
      </div>
      {info && <aside>{item && <Details item={item} names={albums} />}</aside>}
      {ids.length > 1 && <Film ids={ids} at={at} onPick={move} />}
    </div>
  );
}

function Clip({ id, onEnd, loop }: { id: number; onEnd: () => void; loop: boolean }) {
  const [src, setSrc] = useState<string>();
  const [bad, setBad] = useState(false);
  useEffect(() => {
    let on = true;
    setSrc(undefined);
    api.original(id).then((o) => on && setSrc(fileUrl(o.path)), (e) => on && (setBad(true), say(String(e), "bad")));
    return () => void (on = false);
  }, [id]);
  if (bad) return <p className="cant">This video can't be played here. Show it in Finder to open it with another app.</p>;
  return src ? <video className="clip" src={src} controls autoPlay loop={loop} onEnded={onEnd} onError={() => setBad(true)} /> : null;
}

export function Film({ ids, at, onPick }: { ids: number[]; at: number; onPick: (i: number) => void }) {
  const W = 50;
  const from = Math.max(0, at - 24);
  const cells = ids.slice(from, at + 25);
  return (
    <div className="film">
      <div style={{ transform: `translateX(${-(at * W) - W / 2}px)` }}>
        {cells.map((id, k) => (
          <button key={id} tabIndex={-1} className={from + k === at ? "on" : ""} style={{ left: (from + k) * W }} onClick={() => onPick(from + k)} aria-label={`Photo ${from + k + 1}`}>
            <img src={pic(id)} alt="" draggable={false} onError={(e) => (e.currentTarget.style.visibility = "hidden")} />
          </button>
        ))}
      </div>
    </div>
  );
}

const kind = (i: Item) => (i.clip ? "Clip of a live photo" : i.live ? "Live photo" : i.kind === "video" ? "Video" : i.shot ? "Screenshot" : i.name.split(".").pop()!.toUpperCase());

function Details({ item, names }: { item: Item; names?: { id: number }[] }) {
  const jump = (page: string, filter: object) => {
    setView(page, { filter });
    close();
    go(page);
  };
  const d = date(item.taken);
  const mp = item.width && item.height ? (item.width * item.height) / 1e6 : 0;
  return (
    <>
      <h2 title={item.name}>{item.name}</h2>
      <p className="muted">
        {[kind(item), item.width && `${item.width} × ${item.height}`, item.kind === "photo" && mp >= 1 && `${mp.toFixed(mp < 10 ? 1 : 0)} MP`, item.duration && item.kind === "video" && seconds(item.duration), bytes(item.size)].filter(Boolean).join(" · ")}
      </p>
      {item.why && <p className="why"><Icon name="idea" size={15} />{item.why}</p>}
      <dl>
        {d && <><dt>Taken</dt><dd><button className="link" onClick={() => jump("library", within(item))}>{item.dated ? when(item) : d.toLocaleDateString("en-US", { weekday: "long", month: "long", day: "numeric", year: "numeric" })}</button><br />{item.dated ? <small className="muted">No date in the file. Guessed from {basis(item.dated)}.</small> : clock(item.taken)}</dd></>}
        {item.city && <><dt>Place</dt><dd><button className="link" onClick={() => jump("library", { city: item.city! })}>{place(item)}</button></dd></>}
        {item.camera && <><dt>Camera</dt><dd><button className="link" onClick={() => jump("library", { camera: item.camera! })}>{item.camera}</button></dd></>}
        {item.people.length > 0 && <><dt>People</dt><dd className="faces"><Faces item={item} /></dd></>}
        {item.labels.length > 0 && <><dt>Shows</dt><dd className="tags">{item.labels.map((l) => <button key={l} onClick={() => jump("library", { q: l })}>{l}</button>)}</dd></>}
        {item.album_list.length > 0 && (
          <><dt>Albums</dt><dd className="tags">{item.album_list.map((a) => (
            <span key={a.id}>
              <button onClick={() => (close(), go(`albums/${a.id}`))}>{a.name}</button>
              {names?.some((n) => n.id === a.id) && <button aria-label={`Remove from ${a.name}`} title={`Remove from ${a.name}`} onClick={() => act(() => api.removeFromAlbum(a.id, [item.id]), () => `Removed from ${a.name}`)}><Icon name="close" size={10} /></button>}
            </span>
          ))}</dd></>
        )}
        <dt>{item.copies_list.length ? `${item.copies_list.length + 1} copies` : "Only copy"}</dt>
        <dd className="spots">
          <Spot drive={item.drive} rel={item.rel} on={item.connected} note={item.state === "trashed" || item.decision === "delete" ? "Staged" : ""} lock={!!item.protected} />
          {item.copies_list.map((c) => <Spot key={c.id} drive={c.drive} rel={c.rel} on={c.connected} note={c.decision === "delete" ? "Staged" : ""} lock={!!c.protected} />)}
        </dd>
        {item.alike_items && item.alike_items.length > 0 && (
          <><dt>Similar</dt><dd className="alike">{item.alike_items.slice(0, 8).map((id) => (
            <button key={id} aria-label="Compare" onClick={() => look([item.id, ...item.alike_items!], item.alike_items!.indexOf(id) + 1, false, true)}><img src={pic(id)} alt="" /></button>
          ))}</dd></>
        )}
        {item.text.trim() && <><dt>Text</dt><dd className="read">{item.text}</dd></>}
      </dl>
    </>
  );
}

/** Who is in the photo. Each can be named, or corrected when it is someone else. */
function Faces({ item }: { item: Item }) {
  const known = useAsk(api.people, ["people"])?.flatMap((p) => p.name ?? []);
  const call = (face: number, name: string) => act(() => api.nameFace(face, name));
  return item.people.map(({ face, person, name }) => (
    <div key={face}>
      <button aria-label={name ? `Photos of ${name}` : "Photos of this person"} disabled={!person} onClick={() => (close(), go(`people/${person}`))}><img src={facePic(face)} alt="" /></button>
      <Editable value={name ?? ""} hint="Add a name" label={name ? "Say who it is instead" : "Add a name"} known={known} onSave={(n) => call(face, n)} />
      {person && name && <IconButton icon="close" label={`Not ${name}`} onClick={() => act(() => api.notPerson(person, [item.id]), () => `Not ${name}`)} />}
    </div>
  ));
}

export function Spot({ drive, rel, on, note, lock }: { drive: string; rel: string; on: boolean; note?: string; lock?: boolean }) {
  return (
    <div className={`spot${on ? "" : " off"}`}>
      <b>{drive}{lock && <Icon name="lock" size={12} />}{!on && <small>Not plugged in</small>}{note && <small className="bad">{note}</small>}</b>
      <span title={rel}>{rel}</span>
    </div>
  );
}
