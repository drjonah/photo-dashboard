import { api } from "../api";
import { bytes, day, clock } from "../format";
import { Page } from "../Page";
import { go, useAsk } from "../store";
import { Empty, IconButton } from "../ui";

/** Every file that was moved, put back or deleted. */
export function Log() {
  const rows = useAsk(api.log, ["log"]);
  const days = new Map<string, typeof rows>();
  rows?.forEach((r) => days.set(r.at.slice(0, 10), [...(days.get(r.at.slice(0, 10)) ?? []), r]));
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
