import type { ReactNode } from "react";
import { api } from "./api";
import { bytes, num } from "./format";
import { act, notice, pulse, state, undo, useStore } from "./store";
import { Icon } from "./ui";

/** What is running right now, or what just happened. One line, never in the way. */
function Status() {
  const p = useStore(pulse);
  const n = useStore(notice);
  const drives = useStore(state)?.drives;
  const job = p?.job;
  if (job) {
    const part = job.bytes ? job.read / job.bytes : job.done / Math.max(1, job.total);
    return (
      <div className="status">
        <span>{job.label}, {num(job.done)} of {num(job.total)}</span>
        <i className="bar"><b style={{ width: `${Math.min(100, Math.max(part, job.done / Math.max(1, job.total)) * 100)}%` }} /></i>
        <button className="link" onClick={() => act(api.stopJob)}>Stop</button>
      </div>
    );
  }
  if (n) {
    return (
      <div className={`status ${n.tone}`} role="status">
        {n.tone === "bad" && <Icon name="warn" size={15} />}
        <span title={n.text}>{n.text}</span>
        {n.undo && <button className="link" onClick={undo}>Undo</button>}
        <button className="status-x" aria-label="Dismiss" onClick={() => notice.set(null)}><Icon name="close" size={12} /></button>
      </div>
    );
  }
  if (p?.scan) {
    const s = p.scan.status;
    const name = drives?.find((d) => d.id === p.scan!.drive)?.name ?? "drive";
    return (
      <div className="status">
        <span>{p.scan.stopping ? `Pausing ${name}` : `${name}: ${s?.phase.toLowerCase() ?? "starting"}`}{s ? `, ${num(s.done)}${s.total ? ` of ${num(s.total)}` : ""}` : ""}</span>
        {s && s.total > 0 && <i className="bar"><b style={{ width: `${(s.done / s.total) * 100}%` }} /></i>}
      </div>
    );
  }
  return null;
}

export function Page({ title, sub, search, actions, tools, children }: { title: ReactNode; sub?: ReactNode; search?: ReactNode; actions?: ReactNode; tools?: ReactNode; children: ReactNode }) {
  return (
    <main>
      <header className="top" data-tauri-drag-region>
        <h1 data-tauri-drag-region>{title}</h1>
        {sub && <small className="top-sub" data-tauri-drag-region>{sub}</small>}
        <span className="grow" data-tauri-drag-region />
        <Status />
        {actions}
        {search}
      </header>
      {tools}
      {children}
    </main>
  );
}

export const sum = (n: number, b: number, one = "photo") => `${num(n)} ${n === 1 ? one : `${one}s`}${b ? `, ${bytes(b)}` : ""}`;
