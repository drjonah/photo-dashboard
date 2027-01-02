import { api } from "../api";
import { bytes, day, clock } from "../format";
import { Page } from "../Page";
import { go, useAsk } from "../store";
import { Empty, IconButton } from "../ui";

/** Every file that was deleted, moved or put back. */
export function Log() {
  const rows = useAsk(api.log, ["log"]);
  const days = new Map<string, typeof rows>();
  // A deletion moves the file first. Show both only when time passed between them.
  const gone = new Map<string, number>();
  const shown = rows?.filter((r) => {
    const where = `${r.drive}/${r.path}`;
    if (r.action === "Deleted for good") gone.set(where, Date.parse(r.at));
    return !(r.action === "Moved to To Delete" && gone.has(where) && gone.get(where)! - Date.parse(r.at) < 60_000);
  });
  shown?.forEach((r) => days.set(r.at.slice(0, 10), [...(days.get(r.at.slice(0, 10)) ?? []), r]));
  return (
    <Page title={<><IconButton icon="back" label="Back" onClick={() => go("drives")} />Activity</>}>
      {!rows ? <div className="fill" /> : !rows.length ? <Empty icon="calendar" title="Nothing has been moved or deleted" /> : (
        <div className="list log">
          {[...days].map(([d, list]) => (
            <section key={d}>
              <h2 className="log-day">{day(d)}</h2>
              {list!.map((r) => (
                <div key={r.id}><time>{clock(r.at)}</time><b>{r.action}</b><span title={`${r.drive} / ${r.path}`}>{r.drive} / {r.path}</span><small title={r.detail}>{r.detail}</small><small>{r.size ? bytes(r.size) : ""}</small></div>
              ))}
            </section>
          ))}
        </div>
      )}
    </Page>
  );
}
