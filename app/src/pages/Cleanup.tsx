import { useEffect, useState } from "react";
import { api, pic, type Grid, type Pile, type State, type Sum } from "../api";
import { bytes, count, num } from "../format";
import { Page } from "../Page";
import { go, state, useAsk, useStore } from "../store";
import { Empty, Icon, type IconName } from "../ui";

type Row = { pile: Pile | "later"; icon: IconName; name: string; left: (s: Sum) => string };
const photos = (s: Sum) => `${count(s.count, "photo")}, ${bytes(s.bytes)}`;

/** In the order that clears the most with the least thought. */
const PILES: Row[] = [
  { pile: "dup", icon: "copies", name: "Duplicates", left: (s) => `${count(s.count, "extra copy", "extra copies")}, ${bytes(s.bytes)}` },
  { pile: "sim", icon: "similar", name: "Similar", left: photos },
  { pile: "shot", icon: "screen", name: "Screenshots", left: photos },
  { pile: "live", icon: "live", name: "Live photos", left: (s) => `${count(s.count, "clip")}, ${bytes(s.bytes)}` },
  { pile: "ideas", icon: "idea", name: "Suggested", left: photos },
  { pile: "rest", icon: "rest", name: "Everything else", left: photos },
  { pile: "later", icon: "later", name: "Decide later", left: photos },
];

/** Everything there is to go through, each pile with a look at what is in it. */
export function Cleanup() {
  const s = useStore(state)!;
  const left = PILES.filter((p) => s.piles[p.pile].count > 0);
  const done = PILES.filter((p) => !s.piles[p.pile].count && p.pile !== "later");
  return (
    <Page title="Clean up">
      {!s.drives.length ? (
        <Empty icon="drive" title="Add a drive to see what can go"><button className="btn primary" onClick={() => go("drives")}>Add a drive</button></Empty>
      ) : !left.length ? (
        <Empty icon="check" title="Nothing left to go through"><Next s={s} /></Empty>
      ) : (
        <div className="list piles">
          {left.map((p) => <PileRow key={p.pile} p={p} s={s.piles[p.pile]} />)}
          {done.length > 0 && <p className="muted"><Icon name="check" size={15} />Nothing in {done.map((p) => p.name).join(", ")}</p>}
        </div>
      )}
    </Page>
  );
}

function PileRow({ p, s }: { p: Row; s: Sum }) {
  const some = useAsk(() => api.peek(p.pile, {}, 14), ["peek", p.pile]);
  return (
    <button className="pile" onClick={() => go(p.pile)}>
      <span><b>{p.name}</b><small>{p.left(s)}</small></span>
      <Strip some={some} />
      <Icon name="next" size={16} />
    </button>
  );
}

/** A row of photos in their own shapes, running out of sight. */
function Strip({ some }: { some?: Grid }) {
  return (
    <i className="strip">
      {some?.ids.map((id, i) => <i key={id} style={{ aspectRatio: some.ratio[i] / 100, background: some.color[i] ? `#${some.color[i]}` : undefined }}><Picture id={id} /></i>)}
    </i>
  );
}

function Picture({ id }: { id: number }) {
  const [there, setThere] = useState(true);
  useEffect(() => setThere(true), [id]);
  return there ? <img src={pic(id)} alt="" draggable={false} onError={() => setThere(false)} /> : null;
}

/** Where to go from a pile that is finished. */
function Next({ s, after }: { s: State; after?: Row["pile"] }) {
  const at = PILES.findIndex((p) => p.pile === after) + 1;
  const next = [...PILES.slice(at), ...PILES.slice(0, at)].find((p) => p.pile !== after && p.pile !== "later" && s.piles[p.pile].count > 0);
  const staged = s.piles.marked.count;
  return (
    <>
      {next && <button className="btn primary" onClick={() => go(next.pile)}>Go on to {next.name}</button>}
      {staged > 0 && <button className="btn" onClick={() => go("staging")}>Review {num(staged)} in Staging</button>}
    </>
  );
}

/** A pile with nothing left in it. */
export function Done({ pile, title }: { pile: Row["pile"]; title: string }) {
  return <Empty icon="check" title={title}><Next s={useStore(state)!} after={pile} /></Empty>;
}
