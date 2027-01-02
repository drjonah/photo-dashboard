import { useState, type ReactNode } from "react";
import { api, pic, type Trip } from "../api";
import { count, iso, monthDay, num, range } from "../format";
import { Back, Page } from "../Page";
import { act, go, state, useAsk, useStore } from "../store";
import { Confirm, Editable, Empty, Icon, IconButton, Segments } from "../ui";
import { Photos } from "./Photos";

// ---- trips and events ----

/** The map, the trips and the days out are three ways to look at the same places. */
export const PlacesTabs = ({ at }: { at: "map" | "trips" | "outings" }) => (
  <Segments value={at} options={[["map", "Map"], ["trips", "Trips"], ["outings", "Days out"]]} onChange={go} />
);

export function Trips({ kind }: { kind: Trip["kind"] }) {
  const list = useAsk(api.trips, ["trips"])?.filter((t) => t.kind === kind);
  return (
    <Page title="Places" sub={list && list.length > 0 && (kind === "trip" ? count(list.length, "trip") : count(list.length, "day out", "days out"))} tools={<PlacesTabs at={kind === "trip" ? "trips" : "outings"} />}>
      {!list ? <div className="fill" /> : !list.length ? <Empty icon="trip" title={kind === "trip" ? "No trips found yet" : "No days out found yet"}>They come from when and where photos were taken.</Empty> : (
        <div className="list">
          <div className="cards">{list.map((t) => <TripCard key={t.id} t={t} />)}</div>
        </div>
      )}
    </Page>
  );
}

/** Where it was. The dates are always shown next to it, so they only stand in for a missing place. */
const where = (t: Trip) => t.place ?? t.name;

function TripCard({ t }: { t: Trip }) {
  return (
    <button className="cover" onClick={() => go(`trips/${t.id}`)}>
      <img src={pic(t.cover, 2048)} alt="" />
      <span><b>{where(t)}</b><small>{range(t.start, t.end)} · {count(t.count, "photo")}</small></span>
    </button>
  );
}

export function TripPage({ id }: { id: number }) {
  const t = useAsk(api.trips, ["trips"])?.find((t) => t.id === id);
  return (
    <Photos
      page={`trips/${id}`}
      base={{ event: id }}
      title={<><Back to={t?.kind === "event" ? "outings" : "trips"} />{t ? where(t) : "Trip"}</>}
      sub={t && `${range(t.start, t.end)}, ${count(t.count, "photo")}`}
      empty={<Empty icon="trip" title="This trip is gone"><button className="btn" onClick={() => go("trips")}>See all trips</button></Empty>}
    />
  );
}

// ---- albums ----

export function Albums() {
  const s = useStore(state);
  const [name, setName] = useState("");
  const favorites = useAsk(() => api.peek("library", { fav: true }, 4), ["favorites"]);
  const today = useAsk(() => api.grid("library", { day: iso(new Date()) }, "new"), ["today"]);
  return (
    <Page
      title="Albums"
      actions={
        <form className="new-album" onSubmit={(e) => {
          e.preventDefault();
          if (name.trim()) act(() => api.createAlbum(name.trim(), [])).then((a) => a && setName(""));
        }}>
          <input placeholder="New album" aria-label="New album" maxLength={80} value={name} onChange={(e) => setName(e.target.value)} />
          <button className="btn" disabled={!name.trim()}><Icon name="plus" size={15} />Add</button>
        </form>
      }
    >
      <div className="list">
        <div className="cards">
          {!!s?.favorites && <Album to="favorites" name="Favorites" count={s.favorites} covers={favorites?.ids ?? []} />}
          {!!today?.ids.length && <Album to="day" name="On this day" count={today.ids.length} covers={today.ids.slice(0, 4)} />}
          {s?.albums.map((a) => <Album key={a.id} to={`albums/${a.id}`} name={a.name} count={a.count} covers={a.covers} />)}
        </div>
        {s && !s.albums.length && <p className="muted hint">Select photos anywhere and add them to an album. {!s.favorites && "Press F on a photo to make it a favorite."}</p>}
      </div>
    </Page>
  );
}

const Album = ({ to, name, count, covers }: { to: string; name: string; count: number; covers: number[] }) => (
  <button className="cover" onClick={() => go(to)}><Mosaic ids={covers} /><span><b>{name}</b><small>{num(count)}</small></span></button>
);

function Mosaic({ ids }: { ids: number[] }): ReactNode {
  if (!ids.length) return <i className="mosaic none"><Icon name="album" size={30} /></i>;
  if (ids.length < 4) return <img src={pic(ids[0])} alt="" />;
  return <i className="mosaic">{ids.map((id) => <img key={id} src={pic(id)} alt="" />)}</i>;
}

export function AlbumPage({ id }: { id: number }) {
  const s = useStore(state);
  const a = s?.albums.find((a) => a.id === id);
  if (s && !a) return <Page title={<><Back to="albums" />Albums</>}><Empty icon="album" title="This album is gone"><button className="btn" onClick={() => go("albums")}>See all albums</button></Empty></Page>;
  return (
    <Photos
      page={`albums/${id}`}
      album={id}
      base={{ album: id }}
      title={<><Back to="albums" />{a && <Editable value={a.name} label="Rename" onSave={(n) => act(() => api.renameAlbum(id, n))} />}</>}
      actions={a && <Confirm ask="The photos stay in the library." yes="Delete album" onYes={() => act(() => api.deleteAlbum(id), () => `${a.name} deleted`).then(() => go("albums"))}>Delete album</Confirm>}
      empty={<Empty icon="album" title="This album is empty">Select photos anywhere and choose Album.</Empty>}
    />
  );
}

// ---- on this day ----

export function OnThisDay() {
  const [off, setOff] = useState(0);
  const d = new Date();
  d.setDate(d.getDate() + off);
  return (
    <Photos
      page="day"
      base={{ day: iso(d) }}
      title={<><Back to="albums" />{monthDay(d)}</>}
      actions={<div className="steps"><IconButton icon="back" label="Day before" onClick={() => setOff(off - 1)} /><button className="btn" disabled={!off} onClick={() => setOff(0)}>Today</button><IconButton icon="next" label="Day after" onClick={() => setOff(off + 1)} /></div>}
      empty={<Empty icon="calendar" title={`No photos from ${monthDay(d)} in earlier years`} />}
    />
  );
}
