import { createContext, type ReactNode } from "react";
import { api } from "./api";
import { bytes, num } from "./format";
import { act, go, notice, pulse, state, undo, useStore } from "./store";
import { Icon, IconButton, useSize } from "./ui";

/** What is running right now, or what just happened. At the foot of the sidebar, never in the way. */
export function Status() {
  const p = useStore(pulse);
  const n = useStore(notice);
  const drives = useStore(state)?.drives;
  const bar = (part: number) => <i className="bar wide"><b style={{ width: `${Math.min(1, part) * 100}%` }} /></i>;
  const job = p?.job;
  if (job) {
    const files = job.done / Math.max(1, job.total);
    return (
      <div className="status">
        <p><span>{job.label}</span><button className="link" onClick={() => act(api.stopJob)}>Stop</button></p>
        {bar(job.bytes ? Math.max(job.read / job.bytes, files) : files)}
        <small>{num(job.done)} of {num(job.total)}</small>
      </div>
    );
  }
  if (n) {
    return (
      <div className={`status ${n.tone}`} role="status">
        <p><span title={n.text}>{n.text}</span><button className="status-x" aria-label="Dismiss" onClick={() => notice.set(null)}><Icon name="close" size={12} /></button></p>
        {n.undo && <button className="link" onClick={undo}>Undo</button>}
      </div>
    );
  }
  if (p?.scan) {
    const s = p.scan.status;
    const name = drives?.find((d) => d.id === p.scan!.drive)?.name ?? "drive";
    return (
      <div className="status">
        <p><span>{p.scan.stopping ? `Pausing ${name}` : `${name}: ${s?.phase.toLowerCase() ?? "starting"}`}</span></p>
        {s && s.total > 0 && bar(s.done / s.total)}
        {s && <small>{num(s.done)}{s.total ? ` of ${num(s.total)}` : ""}</small>}
      </div>
    );
  }
  return null;
}

/** How tall the header is, for photos that scroll on under it. */
export const HeaderHeight = createContext(0);

/** `tools` change how the page is shown, and go on a line of their own when there is no room.
 *  `chips` is the line with the filters in use, and `bar` the one for what is selected. */
export function Page({ title, sub, search, actions, tools, chips, bar, children }: {
  title: ReactNode; sub?: ReactNode; search?: ReactNode; actions?: ReactNode; tools?: ReactNode; chips?: ReactNode; bar?: ReactNode; children: ReactNode;
}) {
  const [head, { h }] = useSize<HTMLElement>();
  return (
    <main>
      <header className="top" ref={head} data-tauri-drag-region>
        <div className="title" data-tauri-drag-region>
          <h1 data-tauri-drag-region>{title}</h1>
          {sub && <small data-tauri-drag-region>{sub}</small>}
        </div>
        {(actions || search) && <div className="tools">{actions}{search}</div>}
        {tools && <div className="tools">{tools}</div>}
        {chips}
      </header>
      <HeaderHeight.Provider value={h}>{children}</HeaderHeight.Provider>
      {bar}
    </main>
  );
}

export const Back = ({ to }: { to: string }) => <IconButton icon="back" label="Back" onClick={() => go(to)} />;

/** What can be done with the selected photos. */
export function Selected({ count, note, onClear, children }: { count: number; note?: ReactNode; onClear: () => void; children: ReactNode }) {
  return (
    <div className="picked" role="toolbar" aria-label="Selected photos">
      <IconButton icon="close" label="Clear selection (Esc)" onClick={onClear} />
      <b>{num(count)} selected</b>
      {note && <small>{note}</small>}
      <i />
      {children}
    </div>
  );
}

export const sum = (n: number, b: number, one = "photo") => `${num(n)} ${n === 1 ? one : `${one}s`}${b ? `, ${bytes(b)}` : ""}`;
