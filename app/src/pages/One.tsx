import { useEffect, useRef, useState, type ReactNode } from "react";
import { api, pic, type Decision } from "../api";
import { bytes, clock, num, place, short } from "../format";
import { decide, favorite, look, undo, useAsk, viewing, go } from "../store";
import { Empty, Icon, IconButton, useKeys } from "../ui";
import { FIT, ZoomPhoto } from "../Zoom";

const NONE = { keep: 0, delete: 0, later: 0 };

/** One photo at a time: keep, delete or decide later. The list is taken once, so deciding doesn't shift it. */
export function One({ ids, later, after }: {
  ids: number[];
  /** These were put aside before, so there is no putting them aside again. */
  later?: boolean;
  /** Where to go on once all are done. */
  after?: ReactNode;
}) {
  const [list, setList] = useState(ids);
  const [at, setAt] = useState(0);
  const [view, setView] = useState(FIT);
  const done = useRef<{ at: number; decided: boolean }[]>([]);
  const [tally, setTally] = useState(NONE);

  // Another filter is another list. A decision only takes photos away from it.
  useEffect(() => {
    const had = new Set(list);
    if (ids.some((id) => !had.has(id)) || ids.length < list.length - tally.keep - tally.delete - tally.later - 1) {
      setList(ids);
      setAt(0);
      done.current = [];
      setTally(NONE);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ids]);

  const id = list[at];
  const fresh = useAsk(() => api.item(id), [id], id === undefined);
  const item = fresh?.id === id ? fresh : undefined;
  useEffect(() => {
    setView(FIT);
    for (const k of [at + 1, at + 2]) if (list[k]) new Image().src = pic(list[k], 2048);
  }, [at, list]);

  const on = (to: Decision) => {
    if (id === undefined) return;
    done.current.push({ at, decided: !!to });
    if (to) {
      decide([id], to);
      setTally((t) => ({ ...t, [to]: t[to] + 1 }));
    }
    setAt(at + 1);
  };
  const back = () => {
    const last = done.current.pop();
    if (!last) return;
    if (last.decided) undo();
    setAt(last.at);
  };
  useKeys((e) => {
    if (viewing.get()) return;
    if (e.key === "z") return back(), true;
    if (e.metaKey || e.ctrlKey || e.altKey) return;
    switch (e.key) {
      case "k": on("keep"); return true;
      case "d": case "Backspace": case "Delete": on("delete"); return true;
      case "l": on(later ? null : "later"); return true;
      case "s": case "ArrowRight": on(null); return true;
      case "ArrowLeft": back(); return true;
      case "f": if (item) favorite([id], !item.fav); return true;
      case "Enter": case " ": if (id !== undefined) look([id], 0); return true;
    }
  });

  if (id === undefined) {
    return (
      <Empty icon="check" title="That's all of them">
        <p>{num(tally.delete)} staged, {num(tally.keep)} kept{tally.later > 0 && `, ${num(tally.later)} for later`}.</p>
        {after}
        {tally.delete > 0 && <button className="btn primary" onClick={() => go("staging")}>Go to Staging</button>}
        <button className="btn" onClick={back}>Go back one</button>
      </Empty>
    );
  }
  return (
    <div className="one">
      <div className="one-stage">
        <ZoomPhoto id={id} ratio={item?.width && item.height ? item.width / item.height : 4 / 3} color={item?.placeholder} view={view} onView={setView} />
      </div>
      <div className="one-line">
        <b>{item?.taken ? `${short(item.taken)}, ${clock(item.taken)}` : item ? "No date" : ""}</b>
        {item && <span>{[place(item), item.camera, bytes(item.size), item.drive, item.copies > 1 ? `${item.copies} copies` : "Only copy"].filter(Boolean).join(" · ")}</span>}
        {item?.why && <span className="why">{item.why}</span>}
      </div>
      <div className="one-keys">
        <IconButton icon="undo" label="Back (Z)" onClick={back} disabled={!done.current.length} />
        <button className="big del" onClick={() => on("delete")}><Icon name="trash" />Stage<kbd>D</kbd></button>
        {later ? (
          <button className="big" onClick={() => on(null)}>Skip<kbd>S</kbd></button>
        ) : (
          <button className="big" onClick={() => on("later")} title="Put aside. The right arrow skips without choosing."><Icon name="later" />Later<kbd>L</kbd></button>
        )}
        <button className="big keep" onClick={() => on("keep")}><Icon name="check" />Keep<kbd>K</kbd></button>
        <span className="one-at">{num(at + 1)} of {num(list.length)}</span>
      </div>
    </div>
  );
}
