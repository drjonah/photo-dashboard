import { useEffect, useState } from "react";
import { api, fileUrl, pic, type PhoneItem } from "./api";
import { bytes, clock, date, num, seconds, short } from "./format";
import { CopyMenu, told } from "./pages/Phone";
import { act, look, pulse, say, useAsk, usePref, useStore, type Viewing } from "./store";
import { Confirm, Icon, IconButton, useKeys } from "./ui";
import { close, Film, Spot } from "./Viewer";
import { FIT, ZoomPhoto, type View } from "./Zoom";

/** One photo on the phone. Like the library's viewer, without marks: nothing waits in To Delete
 *  on a phone. */
export function PhoneViewer({ ids, at }: Viewing) {
  const id = ids[at];
  const p = useStore(pulse);
  const rev = p?.phone?.rev;
  const gone = !!p && p.phone?.stage !== "ready";
  const fresh = useAsk(() => api.phoneItem(id), [id, rev], gone);
  const item = fresh?.id === id ? fresh : undefined;
  const [info, setInfo] = usePref("info", true);
  const [view, setZoom] = useState<View>(FIT);
  const [clip, setClip] = useState<{ id: number; src: string | null } | null>(null);
  const [shape, setShape] = useState<{ id: number; ratio: number } | null>(null);
  useEffect(() => {
    setZoom(FIT);
    setClip(null);
    // The phone often reports a photo lying on its side, so the picture itself decides its shape.
    let on = true;
    const img = new Image();
    img.onload = () => {
      if (!on) return;
      setShape({ id, ratio: img.naturalWidth / img.naturalHeight });
      if (ids[at + 1]) new Image().src = pic(ids[at + 1], 2048);
    };
    img.src = pic(id, 2048);
    return () => void (on = false);
  }, [id, at, ids]);
  useEffect(() => {
    if (gone) close();
  }, [gone]);

  const move = (i: number) => i >= 0 && i < ids.length && look(ids, i);
  const moving = item?.video || item?.live;
  const play = () => {
    setClip({ id, src: null });
    api.phoneClip(id).then(
      (path) => setClip((c) => (c?.id === id ? { id, src: fileUrl(path) } : c)),
      (e) => (setClip(null), say(String(e), "bad")),
    );
  };
  useKeys((e) => {
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    switch (e.key) {
      case "ArrowRight": case "ArrowDown": move(at + 1); return true;
      case "ArrowLeft": case "ArrowUp": move(at - 1); return true;
      case "Home": move(0); return true;
      case "End": move(ids.length - 1); return true;
      case "Escape": view.k > 1 ? setZoom(FIT) : close(); return true;
      case " ": moving ? (clip ? setClip(null) : play()) : close(); return true;
      case "i": setInfo(!info); return true;
    }
  });

  const ratio = shape?.id === id ? shape.ratio : item?.width && item.height ? item.width / item.height : 4 / 3;
  return (
    <div className={`viewer${info ? " with-info" : ""}`} role="dialog" aria-label="Photo on the iPhone">
      <header data-tauri-drag-region>
        <IconButton icon="back" label="Back" onClick={close} />
        <div className="viewer-title" data-tauri-drag-region>
          <b>{item ? (item.taken ? `${short(item.taken)}, ${clock(item.taken)}` : "No date") : ""}</b>
          <small>{p?.phone?.name}</small>
        </div>
        <span className="viewer-at">{num(at + 1)} of {num(ids.length)}</span>
        {item && <CopyMenu ids={[id]}><Icon name="copyout" size={15} />Copy to<Icon name="down" size={12} /></CopyMenu>}
        {item?.place === "drive" && (
          <Confirm key={id} className="btn del" hot="d" disabled={!!p?.job} title="Delete from the iPhone (D)" ask="It goes from the iPhone for good." yes="Delete" onYes={() => act(() => api.phoneDelete([id]), told).then(() => close())}>
            <Icon name="trash" size={15} />Delete
          </Confirm>
        )}
        <IconButton icon="info" label="Details (I)" on={info} onClick={() => setInfo(!info)} />
      </header>
      <div className="stage">
        {clip?.src ? (
          <video className="clip" src={clip.src} controls autoPlay onEnded={() => item?.live && setClip(null)} onError={() => (setClip(null), say("This video can't be played here. Copy it to open it with another app", "bad"))} />
        ) : (
          <ZoomPhoto id={id} ratio={ratio} view={view} onView={setZoom} />
        )}
        {moving && !clip && (
          <button className={`play${item.live ? " live" : ""}`} onClick={play} aria-label="Play">
            <Icon name={item.live ? "live" : "play"} size={item.live ? 18 : 34} fill={!item.live} />{item.live ? "Live" : ""}
          </button>
        )}
        {clip && !clip.src && <p className="cant">Getting {bytes(item?.size ?? 0)} from the iPhone</p>}
        {at > 0 && <button className="turn left" aria-label="Previous" onClick={() => move(at - 1)}><Icon name="back" size={26} /></button>}
        {at + 1 < ids.length && <button className="turn right" aria-label="Next" onClick={() => move(at + 1)}><Icon name="next" size={26} /></button>}
      </div>
      {info && <aside>{item && <Details item={item} />}</aside>}
      {ids.length > 1 && <Film ids={ids} at={at} onPick={move} />}
    </div>
  );
}

const where = { only: "Only on this iPhone", alike: "A version is on a drive", drive: "On a drive", checking: "Comparing with your drives" };

function Details({ item }: { item: PhoneItem }) {
  const d = date(item.taken);
  return (
    <>
      <h2 title={item.name}>{item.name}</h2>
      <p className="muted">
        {[item.live ? "Live photo" : item.video ? "Video" : item.name.split(".").pop()!.toUpperCase(), item.width > 0 && `${item.width} × ${item.height}`, item.video && seconds(item.duration), bytes(item.size), item.edited && "Edited"].filter(Boolean).join(" · ")}
      </p>
      <dl>
        {d && <><dt>Taken</dt><dd>{d.toLocaleDateString("en-US", { weekday: "long", month: "long", day: "numeric", year: "numeric" })}<br />{clock(item.taken)}</dd></>}
        <dt>{where[item.place]}</dt>
        <dd className="spots">
          {item.copies.map((c) => <Spot key={c.rel} drive={c.drive} rel={c.rel} on={c.connected} />)}
          {item.place === "only" && <span className="muted">Copy it to a drive before you delete it.</span>}
          {item.place === "alike" && <span className="muted">Same name and moment, but not the same file. It may have been converted when it was imported.</span>}
        </dd>
        {item.alike.length > 0 && <dd className="alike">{item.alike.slice(0, 8).map((id) => <img key={id} src={pic(id)} alt="The version on a drive" />)}</dd>}
        {item.parts.length > 1 && <><dt>Files</dt><dd>{item.parts.map((f) => <div key={f.name}>{f.name} <small>{bytes(f.size)}</small></div>)}</dd></>}
      </dl>
    </>
  );
}
