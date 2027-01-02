import { useMemo, useState } from "react";
import { api, type Grid, type Held, type Result, type Staged } from "../api";
import { bytes, count, num } from "../format";
import { PhotoGrid } from "../Grid";
import { Page, sum } from "../Page";
import { act, decide, go, pulse, say, state, useAsk, usePref, useStore } from "../store";
import { Confirm, Empty, Icon, IconButton } from "../ui";

/** The part of a grid that is in `ids`. */
function only(g: Grid, ids: number[]): Grid {
  const want = new Set(ids);
  const at = g.ids.flatMap((id, i) => (want.has(id) ? [i] : []));
  const take = <T,>(a: T[]) => at.map((i) => a[i]);
  return { ...g, ids: take(g.ids), src: take(g.src), ratio: take(g.ratio), flags: take(g.flags), color: take(g.color), days: [] };
}

/** Photos that were staged for deletion. Nothing happens to them until the one button that deletes them. */
export function Staging() {
  const drives = useStore(state)?.drives;
  const busy = !!useStore(pulse)?.job;
  const [size] = usePref("size", 190);
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [held, setHeld] = useState<Held[]>([]);
  const [lastOnly, setLastOnly] = useState(false);
  const staged = useAsk(api.staging, ["staging"]);
  const whole = useAsk(() => api.grid("staged", {}, "new"), ["staged"]);
  const showLast = lastOnly && !!staged?.last.count;
  const grid = useMemo(() => (whole && showLast ? only(whole, staged!.last.ids) : whole), [whole, staged, showLast]);
  const ids = [...selected].filter((id) => grid?.ids.includes(id));
  const clear = () => setSelected(new Set());

  /** Say what happened, and list what was left alone and why. */
  const done = (verb: string, n: (r: Result) => number | undefined) => (r: Result) => {
    setHeld(r.held);
    const text = `${clips ? `${num(n(r) ?? 0)} photos and clips` : count(n(r) ?? 0, "photo")} ${verb}${r.stopped ? ", stopped" : ""}${r.held_count ? `, ${num(r.held_count)} left alone` : ""}`;
    return r.held_count ? (say(text, "bad"), null) : text;
  };
  const takeBack = async (these: number[]) => {
    const left = new Set(staged?.left);
    const moved = these.filter((id) => left.has(id));
    const marked = these.filter((id) => !left.has(id));
    if (marked.length) await decide(marked, null);
    if (moved.length) await act(() => api.restore(moved), done("put back", (r) => r.restored));
    clear();
  };
  const clips = staged ? staged.copies.clips + staged.last.clips + staged.waiting.clips : 0;
  const need = staged?.need.map((id) => drives?.find((d) => d.id === id)?.name).filter(Boolean).join(" and ");

  return (
    <Page
      title="Staging"
      sub={whole && whole.ids.length > 0 && (clips ? `${named(whole.ids.length, clips)}, ${bytes(whole.bytes)}` : sum(whole.ids.length, whole.bytes))}
      actions={staged && <DeleteAll staged={staged} busy={busy} onDone={done("deleted", (r) => r.deleted)} />}
      tools={
        grid && grid.ids.length > 0 && (
          <div className={`tools${ids.length ? " picked" : ""}`}>
            {ids.length ? (
              <>
                <IconButton icon="close" label="Clear selection (Esc)" onClick={clear} />
                <b>{num(ids.length)} selected</b>
                <span className="grow" />
                <button className="btn" disabled={busy} onClick={() => takeBack(ids)}><Icon name="undo" size={15} />Take back</button>
              </>
            ) : (
              <>
                <div className="staged">
                  <p className="muted">These aren't deleted yet.</p>
                  {staged && staged.last.count > 0 && (
                    <p className="warn">
                      <Icon name="warn" size={15} />{nowhere(staged)}
                      <button className="link" onClick={() => setLastOnly(!showLast)}>{showLast ? "Show all" : "Show"}</button>
                    </p>
                  )}
                  {clips > 0 && <p className="muted"><Icon name="live" size={15} />{clips === 1 ? "1 is the clip of a live photo. Its photo stays." : `${num(clips)} are clips of live photos. Their photos stay.`}</p>}
                  {staged && staged.waiting.count > 0 && <p className="muted"><Icon name="drive" size={15} />{num(staged.waiting.count)} wait until {need || "their drive"} is plugged in</p>}
                </div>
                <button className="btn" disabled={busy} onClick={() => takeBack(grid.ids)}><Icon name="undo" size={15} />Take {showLast ? "these" : "all"} back</button>
              </>
            )}
          </div>
        )
      }
    >
      <LeftAlone held={held} onClose={() => setHeld([])} />
      {!grid ? <div className="fill" /> : grid.ids.length ? (
        <PhotoGrid plain grid={grid} page="staging" size={size} byDay={false} selected={selected} onSelect={setSelected} />
      ) : (
        <Empty icon="trash" title="Nothing is staged">
          <p>Photos you stage wait here until you delete them all at once.</p>
          <button className="btn" onClick={() => go("dup")}>Go through duplicates</button>
        </Empty>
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

/** "3 exist nowhere else, 2 of them screenshots" */
function nowhere({ last }: Staged) {
  const { count: all, shots, clips } = last;
  const kinds = [shots && count(shots, "screenshot"), clips && count(clips, "clip")].filter(Boolean).join(" and ");
  const rest =
    shots && !clips ? (shots === all ? (all === 1 ? ", a screenshot" : ", all screenshots") : `, ${num(shots)} of them ${shots === 1 ? "a screenshot" : "screenshots"}`)
    : clips === all ? (all === 1 ? ", a clip" : ", all clips")
    : kinds && `, ${kinds} among them`;
  return `${num(all)} ${all === 1 ? "exists" : "exist"} nowhere else${rest}`;
}

/** "3 photos and 2 clips" */
function named(all: number, clips: number) {
  return [all > clips && count(all - clips, "photo"), clips && count(clips, "clip")].filter(Boolean).join(" and ");
}

function DeleteAll({ staged, busy, onDone }: { staged: Staged; busy: boolean; onDone: (r: Result) => string | null }) {
  const { copies, last } = staged;
  const all = copies.count + last.count;
  const clips = copies.clips + last.clips;
  if (!all) return null;
  const run = (lasts: number | null) => () => act(() => api.deleteStaged(copies.count, lasts), onDone);
  return (
    <Confirm
      key={`${copies.count} ${last.count}`} // new totals are a new question
      className="btn danger"
      disabled={busy}
      ask={last.count ? `${num(last.count)} ${last.count === 1 ? "exists" : "exist"} nowhere else.` : "This can't be undone."}
      yes={`Delete ${all === 1 ? "it" : `all ${num(all)}`} for good`}
      onYes={run(last.count || null)}
      or={last.count && copies.count ? { label: `Only the ${num(copies.count)} with a copy`, onYes: run(null) } : undefined}
    >
      Delete {clips || all === 1 ? named(all, clips) : `all ${num(all)}`}, {bytes(copies.bytes + last.bytes)}
    </Confirm>
  );
}
