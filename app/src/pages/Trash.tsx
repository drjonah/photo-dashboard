import { useEffect, useMemo, useState } from "react";
import { api, type Grid, type Held, type Result } from "../api";
import { bytes, count, num } from "../format";
import { PhotoGrid } from "../Grid";
import { Page } from "../Page";
import { act, decide, go, pulse, say, state, useAsk, usePref, useStore } from "../store";
import { Confirm, Empty, Icon, IconButton, Segments } from "../ui";

/** The part of a grid that is in `ids`. */
function only(g: Grid, ids: number[]): Grid {
  const want = new Set(ids);
  const at = g.ids.flatMap((id, i) => (want.has(id) ? [i] : []));
  const take = <T,>(a: T[]) => at.map((i) => a[i]);
  return { ...g, ids: take(g.ids), src: take(g.src), ratio: take(g.ratio), flags: take(g.flags), color: take(g.color), days: [] };
}

/** Two steps: what is marked, then what was moved to the To Delete folder on each drive. */
export function Trash() {
  const s = useStore(state);
  const [tab, setTab] = useState<"marked" | "moved">(() => (!s?.piles.marked.count && s?.trash.count ? "moved" : "marked"));
  const [size] = usePref("size", 190);
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [held, setHeld] = useState<Held[]>([]);
  const [part, setPart] = useState<number[] | null>(null);
  const whole = useAsk(() => api.grid(tab === "marked" ? "marked" : "trash", {}, "new"), [tab]);
  const grid = useMemo(() => {
    const some = whole && part && only(whole, part);
    return some?.ids.length ? some : whole;
  }, [whole, part]);
  useEffect(() => (setSelected(new Set()), setPart(null)), [tab]);
  const ids = [...selected].filter((id) => grid?.ids.includes(id));
  const clear = () => setSelected(new Set());
  /** Say what happened, and list what was left alone and why. */
  const done = (verb: string, n: (r: Result) => number | undefined) => (r: Result) => {
    setHeld(r.held);
    const text = `${count(n(r) ?? 0, "photo")} ${verb}${r.stopped ? ", stopped" : ""}${r.held_count ? `, ${num(r.held_count)} left alone` : ""}`;
    return r.held_count ? (say(text, "bad"), null) : text;
  };
  const marked = s?.piles.marked.count ?? 0;
  const moved = s?.trash.count ?? 0;

  return (
    <Page
      title="To Delete"
      tools={
        <div className={`tools${ids.length ? " picked" : ""}`}>
          {ids.length ? (
            <>
              <IconButton icon="close" label="Clear selection (Esc)" onClick={clear} />
              <b>{num(ids.length)} selected</b>
              <span className="grow" />
              {tab === "marked" ? (
                <button className="btn" onClick={() => decide(ids, null).then(clear)}><Icon name="undo" size={15} />Take back</button>
              ) : (
                <button className="btn" onClick={() => act(() => api.restore(ids), done("put back", (r) => r.restored)).then(clear)}><Icon name="undo" size={15} />Put back</button>
              )}
            </>
          ) : (
            <Segments value={tab} options={[["marked", <>Marked <small>{num(marked)}</small></>], ["moved", <>In the folder <small>{num(moved)}</small></>]]} onChange={setTab} />
          )}
        </div>
      }
    >
      {tab === "marked" ? <MoveBar part={part} onPart={setPart} onDone={done("moved to To Delete", (r) => r.moved)} /> : <EmptyBar part={part} onPart={setPart} onDone={done("deleted for good", (r) => r.deleted)} onBack={done("put back", (r) => r.restored)} />}
      <LeftAlone held={held} onClose={() => setHeld([])} />
      {!grid ? <div className="fill" /> : grid.ids.length ? (
        <PhotoGrid key={tab} plain grid={grid} page={`trash-${tab}`} size={size} byDay={false} selected={selected} onSelect={setSelected} />
      ) : tab === "marked" ? (
        <Empty icon="trash" title="Nothing is marked">
          {moved ? <button className="btn" onClick={() => setTab("moved")}>See the {num(moved)} in the folder</button> : <button className="btn" onClick={() => go("dup")}>Go through duplicates</button>}
        </Empty>
      ) : (
        <Empty icon="trash" title="The folder is empty" />
      )}
    </Page>
  );
}

/** What a job didn't touch, and why. */
export function LeftAlone({ held, onClose }: { held: Held[]; onClose: () => void }) {
  if (!held.length) return null;
  return (
    <div className="held">
      <header><b>Left alone</b><span className="grow" /><IconButton icon="close" label="Close" onClick={onClose} /></header>
      {held.map((h, i) => <p key={i}><span title={h.path}>{h.path}</span><small>{h.why}</small></p>)}
    </div>
  );
}

type Part = { part: number[] | null; onPart: (ids: number[] | null) => void };
/** Show only the photos a line is about, or all of them again. */
const See = ({ ids, part, onPart }: Part & { ids: number[] }) => {
  const on = part?.join() === ids.join();
  return <button className="link" onClick={() => onPart(on ? null : ids)}>{on ? "Show all" : "Show"}</button>;
};

function MoveBar({ part, onPart, onDone }: Part & { onDone: (r: Result) => string | null }) {
  const r = useAsk(api.review, ["review"]);
  const busy = !!useStore(pulse)?.job;
  const drives = useStore(state)?.drives;
  const [last, setLast] = useState(false);
  const [shots, setShots] = useState(false);
  // A new list is a new question.
  const lasts = r ? r.last.ids.join() : "";
  useEffect(() => setLast(false), [lasts]);
  if (!r || !(r.copy.count + r.last.count + r.last_shot.count + r.waiting.count)) return null;
  const parts = [r.copy, ...(last ? [r.last] : []), ...(shots ? [r.last_shot] : [])];
  const n = parts.reduce((a, p) => a + p.count, 0);
  const b = parts.reduce((a, p) => a + p.bytes, 0);
  const need = r.need.map((id) => drives?.find((d) => d.id === id)?.name).filter(Boolean).join(" and ");
  return (
    <div className="ledger">
      <div className="ledger-rows">
        {r.copy.count > 0 && <p><Icon name="check" size={16} /><b>{num(r.copy.count)}</b> have another copy that stays<small>{bytes(r.copy.bytes)}</small></p>}
        {r.last.count > 0 && (
          <label className="warn"><input type="checkbox" checked={last} onChange={(e) => setLast(e.target.checked)} /><b>{num(r.last.count)}</b> {r.last.count === 1 ? "is the only copy" : "are the only copy"}. Include {r.last.count === 1 ? "it" : "them"}<small>{bytes(r.last.bytes)}</small><See ids={r.last.ids} part={part} onPart={onPart} /></label>
        )}
        {r.last_shot.count > 0 && (
          <label><input type="checkbox" checked={shots} onChange={(e) => setShots(e.target.checked)} /><b>{num(r.last_shot.count)}</b> {r.last_shot.count === 1 ? "screenshot" : "screenshots"} without another copy. Include {r.last_shot.count === 1 ? "it" : "them"}<small>{bytes(r.last_shot.bytes)}</small><See ids={r.last_shot.ids} part={part} onPart={onPart} /></label>
        )}
        {r.waiting.count > 0 && <p className="muted"><Icon name="drive" size={16} /><b>{num(r.waiting.count)}</b> wait until {need || "their drive"} is plugged in<small>{bytes(r.waiting.bytes)}</small></p>}
      </div>
      <div className="ledger-go">
        <button className="btn primary" disabled={!n || busy} onClick={() => act(() => api.move(n, last, shots), onDone)}>Move {num(n)} to To Delete</button>
        <small>{n ? `${bytes(b)}. You can put them back.` : "Nothing chosen"}</small>
      </div>
    </div>
  );
}

function EmptyBar({ part, onPart, onDone, onBack }: Part & { onDone: (r: Result) => string | null; onBack: (r: Result) => string | null }) {
  const t = useAsk(api.trash, ["trash"]);
  const busy = !!useStore(pulse)?.job;
  if (!t || !t.all.count) return null;
  return (
    <div className="ledger">
      <div className="ledger-rows">
        {t.copies.count > 0 && <p><Icon name="check" size={16} /><b>{num(t.copies.count)}</b> have another copy that stays<small>{bytes(t.copies.bytes)}</small></p>}
        {t.last.count > 0 && <p className="warn"><Icon name="warn" size={16} /><b>{num(t.last.count)}</b> {t.last.count === 1 ? "is the only copy" : "are the only copy"}<small>{bytes(t.last.bytes)}</small><See ids={t.last_ids} part={part} onPart={onPart} /></p>}
        {t.waiting.count > 0 && <p className="muted"><Icon name="drive" size={16} /><b>{num(t.waiting.count)}</b> on a drive that isn't plugged in<small>{bytes(t.waiting.bytes)}</small></p>}
      </div>
      <div className="ledger-go row">
        <button className="btn" disabled={busy} onClick={() => act(() => api.restore(null), onBack)}><Icon name="undo" size={15} />Put all back</button>
        {t.copies.count > 0 && (
          <Confirm className="btn del" disabled={busy} ask="This can't be undone." yes={`Delete ${num(t.copies.count)} for good`} onYes={() => act(() => api.empty(t.copies.count, null), onDone)}>
            Delete the {num(t.copies.count)} with a copy
          </Confirm>
        )}
        {t.last.count > 0 && (
          <Confirm className="btn del" disabled={busy} ask={`${count(t.last.count, "photo")} will be gone everywhere.`} yes={`Delete all ${num(t.copies.count + t.last.count)} for good`} onYes={() => act(() => api.empty(t.copies.count, t.last.count), onDone)}>
            {t.copies.count ? "Delete all, with the only copies" : `Delete the ${num(t.last.count)} for good`}
          </Confirm>
        )}
      </div>
    </div>
  );
}
