import { useState, type ReactNode } from "react";
import { api, pic, type Trip } from "../api";
import { iso, monthDay, num, range } from "../format";
import { Page } from "../Page";
import { act, go, state, useAsk, usePref, useStore } from "../store";
import { Confirm, Editable, Empty, Icon, IconButton, Segments } from "../ui";
import { Photos } from "./Photos";

// ---- trips and events ----

export function Trips() {
  const trips = useAsk(api.trips, ["trips"]);
  const [kind, setKind] = usePref<"trip" | "event">("trips", "trip");
  if (!trips) return <Page title="Trips"><div className="fill" /></Page>;
  const list = trips.filter((t) => t.kind === kind);
  const n = (k: string) => num(trips.filter((t) => t.kind === k).length);
  const years = [...new Set(list.map((t) => t.start.slice(0, 4)))];
  return (
    <Page title="Trips" tools={trips.length > 0 && <div className="tools"><Segments value={kind} options={[["trip", <>Trips <small>{n("trip")}</small></>], ["event", <>Days out <small>{n("event")}</small></>]]} onChange={setKind} /></div>}>
      {!list.length ? <Empty icon="trip" title={kind === "trip" ? "No trips found yet" : "No days out found yet"}>They come from when and where photos were taken.</Empty> : (
        <div className="list">
          {years.map((y) => (
            <section key={y}>
              <h2 className="year">{y}</h2>
              <div className="cards">{list.filter((t) => t.start.startsWith(y)).map((t) => <TripCard key={t.id} t={t} />)}</div>
            </section>
          ))}
        </div>
      )}
    </Page>
  );
}

function TripCard({ t }: { t: Trip }) {
  return (
    <button className="cover" onClick={() => go(`trips/${t.id}`)}>
      <img src={pic(t.cover)} alt="" />
      <span><b>{t.name}</b><small>{range(t.start, t.end)} · {num(t.count)}</small></span>
    </button>
  );
}

export function TripPage({ id }: { id: number }) {
  const t = useAsk(api.trips, ["trips"])?.find((t) => t.id === id);
  return (
    <Photos
      page={`trips/${id}`}
      base={{ event: id }}
      title={<><Back to="trips" />{t?.name ?? "Trip"}</>}
      sub={t && `${range(t.start, t.end)}, ${num(t.count)} photos`}
      empty={<Empty icon="trip" title="This trip is gone"><button className="btn" onClick={() => go("trips")}>See all trips</button></Empty>}
    />
  );
}

const Back = ({ to }: { to: string }) => <IconButton icon="back" label="Back" onClick={() => go(to)} />;

// ---- albums ----

export function Albums() {
  const albums = useStore(state)?.albums;
  const [name, setName] = useState("");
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
      {albums && !albums.length ? <Empty icon="album" title="No albums yet">Select photos anywhere and choose Album.</Empty> : (
        <div className="list">
          <div className="cards">
            {albums?.map((a) => (
              <button key={a.id} className="cover" onClick={() => go(`albums/${a.id}`)}>
                <Mosaic ids={a.covers} />
                <span><b>{a.name}</b><small>{num(a.count)}</small></span>
              </button>
            ))}
          </div>
        </div>
      )}
    </Page>
  );
}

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
      title={monthDay(d)}
      actions={<div className="steps"><IconButton icon="back" label="Day before" onClick={() => setOff(off - 1)} /><button className="btn" disabled={!off} onClick={() => setOff(0)}>Today</button><IconButton icon="next" label="Day after" onClick={() => setOff(off + 1)} /></div>}
      empty={<Empty icon="calendar" title={`No photos from ${monthDay(d)} in earlier years`} />}
    />
  );
}
