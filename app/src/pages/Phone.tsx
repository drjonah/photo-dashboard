import { useCallback, useEffect, useState, type ReactNode } from "react";
import { api, ALIKE, KEPT, PHONE_ONLY, type Held, type PhoneKind, type PhoneResult, type PhoneShow, type Sort } from "../api";
import { bytes, count, num } from "../format";
import { PhotoGrid } from "../Grid";
import { Page, sum } from "../Page";
import { act, pulse, say, state, useAsk, usePref, useStore } from "../store";
import { Confirm, Empty, Icon, IconButton, Menu, MenuItem, Segments } from "../ui";
import { LeftAlone } from "./Trash";

const kinds: Record<PhoneKind, string> = { all: "Photos and videos", photo: "Photos", video: "Videos" };
const sorts: Record<Sort, string> = { new: "Newest first", old: "Oldest first", big: "Largest first" };
const nothing: Record<PhoneShow, string> = {
  all: "No photos on this iPhone",
  only: "Everything here is on a drive",
  drive: "None of these are on a drive yet",
  alike: "Nothing looks like a copy",
  checking: "Everything was compared",
};

/** Say how a job on the phone went. Problems stay on screen longer. */
export function told(r: PhoneResult): string | null {
  const text = [
    r.copied !== undefined ? `${count(r.copied, "photo")} copied and checked` : `${count(r.deleted ?? 0, "photo")} deleted from the iPhone`,
    r.held_count && `${num(r.held_count)} left alone`,
    r.ended ?? (r.stopped && "stopped"),
  ].filter(Boolean).join(", ");
  return r.held_count || r.ended ? (say(text, "bad"), null) : text;
}

/** Where to copy to: a drive in the list, or any folder. */
export function CopyMenu({ ids, children, className = "btn", onDone }: { ids: number[]; children: ReactNode; className?: string; onDone?: (r: PhoneResult) => void }) {
  const drives = useStore(state)?.drives.filter((d) => d.connected && d.writable) ?? [];
  const busy = !!useStore(pulse)?.job;
  const copy = (source: number | null) => act(() => api.phoneCopy(ids, source), (r) => r && told(r)).then((r) => r && onDone?.(r));
  if (busy || !ids.length) return <button className={className} disabled>{children}</button>;
  return (
    <Menu className={className} align="right" title="Copy to" label={children}>
      {(close) => (
        <>
          {drives.map((d) => <MenuItem key={d.id} note={`${bytes(d.total - d.used)} free`} onClick={() => (close(), copy(d.id))}>{d.name}</MenuItem>)}
          <MenuItem onClick={() => (close(), copy(null))}>Choose a folder</MenuItem>
        </>
      )}
    </Menu>
  );
}

/** The photos on a plugged-in iPhone: what is nowhere else, and what can go. */
export function Phone() {
  const phone = useStore(pulse)?.phone;
  const stage = phone?.stage;
  const locked = phone?.locked;
  const open = useCallback(() => act(api.phoneOpen), []);
  // Opening also starts again by itself when the phone is unlocked.
  useEffect(() => {
    if (stage === "found" || (stage === "failed" && !locked)) open();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [stage === "found", locked]);
  if (!phone) {
    return <Page title="iPhone"><Empty icon="phone" title="No iPhone is plugged in">Connect it with a cable, unlock it, and tap Trust.</Empty></Page>;
  }
  if (stage === "ready") return <Roll name={phone.name} rev={phone.rev} left={phone.left} />;
  return (
    <Page title={phone.name}>
      {stage === "failed" ? (
        <Empty icon={locked ? "lock" : "warn"} title={locked ? `${phone.name} is locked` : "The iPhone can't be read"}><p>{phone.why}</p><button className="btn" onClick={open}>Try again</button></Empty>
      ) : (
        <Empty icon="phone" title={`Reading ${phone.name}`}>A large library can take a few minutes. Keep the iPhone unlocked.</Empty>
      )}
    </Page>
  );
}

function Roll({ name, rev, left }: { name: string; rev: number; left: number }) {
  const [show, setShow] = useState<PhoneShow>("all");
  const [kind, setKind] = useState<PhoneKind>("all");
  const [sort, setSort] = useState<Sort>("new");
  const [size, setSize] = usePref("size", 190);
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const [held, setHeld] = useState<Held[]>([]);
  const grid = useAsk(() => api.phoneGrid(show, kind, sort), [rev, show, kind, sort]);
  const busy = !!useStore(pulse)?.job;
  const clear = useCallback(() => setSelected(new Set()), []);

  useEffect(() => {
    if (!grid || !selected.size) return;
    const here = new Set(grid.ids);
    const stay = [...selected].filter((id) => here.has(id));
    if (stay.length !== selected.size) setSelected(new Set(stay));
  }, [grid, selected]);
  if (!grid) return <Page title={name}><div className="fill" /></Page>;

  /** The shown photos with this mark, or the chosen ones among them. */
  const having = (flag: number, among?: Set<number>) => {
    let b = 0;
    const ids = grid.ids.filter((id, i) => (grid.flags[i] & flag) !== 0 && (!among || among.has(id)) && ((b += grid.sizes[i]), true));
    return { ids, bytes: b };
  };
  const sums = grid.sums;
  const all = Object.values(sums).reduce((a, s) => ({ count: a.count + s.count, bytes: a.bytes + s.bytes }), { count: 0, bytes: 0 });
  const only = having(PHONE_ONLY);
  const alike = having(ALIKE);
  const safe = having(KEPT);
  const ids = [...selected];
  const mine = having(KEPT, selected);
  const done = (r?: PhoneResult) => (setHeld(r?.held ?? []), clear());
  const remove = (which: number[]) => act(() => api.phoneDelete(which), told).then(done);
  const tab = (key: PhoneShow, text: string, n: number): [PhoneShow, ReactNode] => [key, <>{text} <small>{num(n)}</small></>];

  return (
    <Page
      title={name}
      sub={left ? `Comparing with your drives, ${num(left)} left` : sum(all.count, all.bytes)}
      tools={ids.length ? (
        <div className="tools picked">
          <IconButton icon="close" label="Clear selection (Esc)" onClick={clear} />
          <b>{num(ids.length)} selected</b>
          {mine.ids.length < ids.length && <small>{num(ids.length - mine.ids.length)} without a copy</small>}
          <span className="grow" />
          <CopyMenu ids={ids} onDone={done}><Icon name="copyout" size={15} />Copy to<Icon name="down" size={12} /></CopyMenu>
          {grid.can_delete && (
            <Confirm className="btn del" hot="d" disabled={busy || !mine.ids.length} title={mine.ids.length ? "Delete from the iPhone (D)" : "Copy them to a drive first"} ask="They go from the iPhone for good." yes={`Delete ${num(mine.ids.length)}`} onYes={() => remove(mine.ids)}>
              <Icon name="trash" size={15} />Delete {mine.ids.length > 0 && num(mine.ids.length)}
            </Confirm>
          )}
        </div>
      ) : (
        <div className="tools">
          <Segments value={show} onChange={setShow} options={[
            tab("all", "All", all.count), tab("only", "Only here", sums.only.count), tab("drive", "On a drive", sums.drive.count),
            ...(sums.alike.count ? [tab("alike", "Similar", sums.alike.count)] : []),
          ]} />
          <Menu on={kind !== "all"} label={<>{kinds[kind]}<Icon name="down" size={12} /></>}>
            {(close) => (Object.keys(kinds) as PhoneKind[]).map((k) => <MenuItem key={k} on={kind === k} onClick={() => (setKind(k), close())}>{kinds[k]}</MenuItem>)}
          </Menu>
          <span className="grow" />
          <Menu align="right" className="chip quiet sort" title={sorts[sort]} label={<><Icon name="sort" size={15} /><span>{sorts[sort]}</span><Icon name="down" size={12} /></>}>
            {(close) => (Object.keys(sorts) as Sort[]).map((s) => <MenuItem key={s} on={sort === s} onClick={() => (setSort(s), close())}>{sorts[s]}</MenuItem>)}
          </Menu>
          <input className="size" type="range" min={100} max={360} value={size} aria-label="Photo size" title="Photo size" onChange={(e) => setSize(+e.target.value)} />
        </div>
      )}
    >
      {grid.ids.length > 0 && (
        <div className="ledger">
          <div className="ledger-rows phone-rows">
            {only.ids.length > 0 && (
              <p className="alone"><Icon name="phone" size={16} /><b>{num(only.ids.length)}</b> {only.ids.length === 1 ? "is" : "are"} only on this iPhone<small>{bytes(only.bytes)}</small><span className="grow" />
                <CopyMenu ids={only.ids} className="btn primary" onDone={done}>Copy {num(only.ids.length)} to<Icon name="down" size={12} /></CopyMenu></p>
            )}
            {alike.ids.length > 0 && (
              <p className="muted"><Icon name="similar" size={16} /><b>{num(alike.ids.length)}</b> {alike.ids.length === 1 ? "has" : "have"} a version on a drive that isn't identical<small>{bytes(alike.bytes)}</small><span className="grow" />
                <CopyMenu ids={alike.ids} onDone={done}>Copy {num(alike.ids.length)} to<Icon name="down" size={12} /></CopyMenu></p>
            )}
            {safe.ids.length > 0 && (
              <p><Icon name="check" size={16} /><b>{num(safe.ids.length)}</b> {safe.ids.length === 1 ? "is" : "are"} on a drive<small>{bytes(safe.bytes)}</small><span className="grow" />
                {grid.can_delete ? (
                  <Confirm className="btn del" disabled={busy} ask="Each copy is read first. Then they go from the iPhone for good." yes={`Delete ${num(safe.ids.length)}`} onYes={() => remove(safe.ids)}>
                    <Icon name="trash" size={15} />Delete {num(safe.ids.length)} from the iPhone
                  </Confirm>
                ) : <small>{grid.icloud ? "iCloud Photos is on, so they can only be deleted on the iPhone" : "This iPhone doesn't allow deleting over the cable"}</small>}</p>
            )}
          </div>
        </div>
      )}
      <LeftAlone held={held} onClose={() => setHeld([])} />
      {grid.ids.length ? (
        <PhotoGrid grid={grid} page={`phone?${show}${kind}${sort}`} key={`${show}${kind}${sort}`} size={size} byDay={sort !== "big"} selected={selected} onSelect={setSelected} />
      ) : (
        <Empty icon="phone" title={kind === "all" ? nothing[show] : `No ${kinds[kind].toLowerCase()} here`} />
      )}
    </Page>
  );
}
