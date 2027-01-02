import { useState } from "react";
import { api, facePic, type Model, type Person } from "../api";
import { bytes, count, num } from "../format";
import { Page } from "../Page";
import { act, go, pulse, state, useAsk, useStore } from "../store";
import { Confirm, Editable, Empty, Icon, IconButton, Menu, MenuItem } from "../ui";
import { Photos } from "./Photos";

const use = (on: boolean) => act(() => api.usePeople(on));
/** Naming two people the same makes them one, so the page may have to move to the other. */
const name = (p: Person, to: string, then?: (id: number) => void) =>
  act(() => api.namePerson(p.id, to), (id) => (id === p.id ? null : `Added to ${to}`)).then((id) => id !== undefined && then?.(id));
const hide = (p: Person, on: boolean) => act(() => api.hidePerson(p.id, on), () => `${p.name ?? "This person"} ${on ? "is hidden" : "is back"}`);

export function People() {
  const s = useStore(state);
  const p = useStore(pulse);
  const all = useAsk(api.people, ["people"]);
  const [hidden, setHidden] = useState(false);
  if (!p || !all) return <Page title="People"><div className="fill" /></Page>;
  if (!p.people.ready) return <Page title="People"><Off m={p.people} /></Page>;

  const list = all.filter((x) => x.hidden === hidden);
  const away = all.filter((x) => x.hidden).length;
  const known = all.flatMap((x) => x.name ?? []);
  const looking = p.index.running && !!s?.analysis_left;
  const left = looking ? `Still looking, ${num(p.index.total - p.index.done)} photos left` : s?.analysis_left && p.index.paused ? "Looking at photos is paused" : null;
  return (
    <Page
      title={hidden ? <><IconButton icon="back" label="Back" onClick={() => setHidden(false)} />Hidden people</> : "People"}
      sub={left ?? (list.length > 0 && num(list.length))}
      actions={
        <Menu align="right" className="icon-btn" label={<Icon name="more" />} title="More">
          {(close) => (
            <>
              {away > 0 && !hidden && <MenuItem note={num(away)} onClick={() => (setHidden(true), close())}>Hidden people</MenuItem>}
              <div className="menu-confirm">
                <Confirm className="menu-item danger" ask="This forgets every face and name." yes="Turn off" onYes={() => (close(), use(false))}>Turn off People</Confirm>
              </div>
            </>
          )}
        </Menu>
      }
    >
      {!list.length ? (
        <Empty icon="person" title={hidden ? "Nobody is hidden" : looking ? "Looking for people" : "Nobody found yet"}>
          {!hidden && "Someone shows up here once they are in three photos."}
        </Empty>
      ) : (
        <div className="list">
          <div className="people">{list.map((x) => <Tile key={x.id} p={x} known={known} />)}</div>
        </div>
      )}
    </Page>
  );
}

function Tile({ p, known }: { p: Person; known: string[] }) {
  return (
    <div className="person">
      <button onClick={() => go(`people/${p.id}`)} aria-label={`Photos of ${p.name ?? "this person"}`}><img src={facePic(p.face)} alt="" /></button>
      <Editable value={p.name ?? ""} hint="Add a name" label={p.name ? "Rename" : "Add a name"} known={known} onSave={(to) => name(p, to)} />
      {p.maybe ? <button className="link" onClick={() => name(p, p.maybe!)}>Is this {p.maybe}?</button> : <small>{count(p.count, "photo")}</small>}
      <IconButton icon={p.hidden ? "undo" : "close"} label={p.hidden ? "Show again" : "Hide"} onClick={() => hide(p, !p.hidden)} />
    </div>
  );
}

/** Before it is turned on, and while the model is on its way. */
function Off({ m }: { m: Model }) {
  return (
    <Empty icon="person" title={m.working ? "Getting ready" : "See who is in your photos"}>
      {m.working ? (
        <>
          <p>{m.got < m.size ? `Downloading, ${bytes(m.got)} of ${bytes(m.size)}` : "Almost ready"}</p>
          <i className="bar"><b style={{ width: `${(m.got / m.size) * 100}%` }} /></i>
          <button className="btn" onClick={() => use(false)}>Cancel</button>
        </>
      ) : (
        <>
          {m.error ? <p className="bad">{m.error}</p> : <p>Lumen groups photos by face, and you say who it is. It needs a {bytes(m.size)} download. Faces and names never leave this Mac.</p>}
          <button className="btn primary" onClick={() => use(true)}>{m.error ? "Try again" : "Turn on"}</button>
        </>
      )}
    </Empty>
  );
}

export function PersonPage({ id }: { id: number }) {
  const all = useAsk(api.people, ["people"]);
  const p = all?.find((x) => x.id === id);
  const back = <IconButton icon="back" label="Back" onClick={() => go("people")} />;
  if (all && !p) return <Page title={<>{back}People</>}><Empty icon="person" title="This person isn't in the list any more"><button className="btn" onClick={() => go("people")}>See everyone</button></Empty></Page>;
  return (
    <Photos
      page={`people/${id}`}
      base={{ person: id }}
      person={p}
      title={<>{back}{p && <Editable value={p.name ?? ""} hint="Add a name" label={p.name ? "Rename" : "Add a name"} known={all?.flatMap((x) => x.name ?? [])} onSave={(to) => name(p, to, (now) => now !== id && go(`people/${now}`))} />}</>}
      actions={p?.maybe && <button className="btn" onClick={() => name(p, p.maybe!, (now) => go(`people/${now}`))}>Is this {p.maybe}?</button>}
      empty={<Empty icon="person" title="No photos of this person" />}
    />
  );
}
