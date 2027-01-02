import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";
import { pic } from "./api";
import { flyIn, flyOut } from "./flight";
import { lastSeen, viewing } from "./store";

export function close() {
  const v = viewing.get();
  if (!v) return;
  const id = v.ids[v.at];
  const land = flyOut(id);
  viewing.set(null);
  lastSeen.set(null);
  lastSeen.set(id);
  land();
}

/** How long the controls stay after the mouse stops. */
const REST = 2200;

/** True while nobody is reaching for the controls. Flipping through photos with the arrow keys
 *  leaves them hidden, and deciding shows them, since they say what was decided. */
function useQuiet(box: React.RefObject<HTMLElement | null>) {
  const [quiet, setQuiet] = useState(false);
  useEffect(() => {
    let timer = 0;
    let at = "";
    const rest = () => {
      if (box.current?.querySelector(".menu, .confirm, header button:hover, .film:hover, :focus-visible")) timer = window.setTimeout(rest, 600);
      else setQuiet(true);
    };
    const wake = () => {
      setQuiet(false);
      clearTimeout(timer);
      timer = window.setTimeout(rest, REST);
    };
    // A picture that changes under the mouse counts as a move too, so look if it really moved.
    const move = (e: PointerEvent) => {
      const now = `${e.clientX},${e.clientY}`;
      if (now !== at) wake();
      at = now;
    };
    const key = (e: KeyboardEvent) => !/^(Arrow|Home|End|Escape| $)/.test(e.key) && wake();
    wake();
    addEventListener("pointermove", move);
    addEventListener("pointerdown", wake);
    addEventListener("keydown", key);
    return () => {
      clearTimeout(timer);
      removeEventListener("pointermove", move);
      removeEventListener("pointerdown", wake);
      removeEventListener("keydown", key);
    };
  }, [box]);
  return quiet;
}

/** One photo filling the window, with its controls on top of it. */
export function Frame({ label, head, details, film, children }: { label: string; head: ReactNode; details?: ReactNode; film?: ReactNode; children: ReactNode }) {
  const box = useRef<HTMLDivElement>(null);
  const quiet = useQuiet(box);
  useLayoutEffect(() => flyIn(box.current!), []);
  return (
    <div ref={box} className={`viewer${details ? " with-info" : ""}${quiet ? " quiet" : ""}`} role="dialog" aria-label={label}>
      <div className="stage">{children}</div>
      <header data-tauri-drag-region>{head}</header>
      {film}
      {details && <aside>{details}</aside>}
    </div>
  );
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
