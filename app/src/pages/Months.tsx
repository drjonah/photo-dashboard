import { api, pic, type Filter, type Month } from "../api";
import { bytes, count, month, monthName, num } from "../format";
import { go, setView, state, useAsk, useStore, useView } from "../store";
import { Empty, Icon, IconButton } from "../ui";
import { Photos } from "./Photos";

/** Months have addresses like `rest/202407`, and photos known only by their year `rest/2024`. Without a date it is `rest/0`. */
const number = (m: string) => Number(m.replace("-", ""));
const text = (id: number) => (id > 9999 ? `${String(id).slice(0, 4)}-${String(id).slice(4)}` : id ? String(id) : "");
const title = (m: string) => (m.length > 4 ? month(`${m}-01`) : m ? `Sometime in ${m}` : "No date");

/** What narrows down the months also narrows down the one that is opened. */
const open = (m: string, filter: Filter) => {
  setView(`rest/${number(m)}`, { filter });
  go(`rest/${number(m)}`);
};

/** What is in no other pile, month by month. */
export function Rest() {
  const later = useStore(state)?.piles.later.count;
  const lead = !!later && <button className="chip" onClick={() => go("later")}><Icon name="later" size={14} />Decide later <small>{num(later)}</small></button>;
  return <Photos page="rest" pile="rest" one title="Everything else" lead={lead} overview={{ name: "By month", show: (f) => <Months filter={f} /> }} empty={<Empty icon="rest" title="Nothing left to go through" />} />;
}

/** What was put aside, from any pile. */
export function Later() {
  return <Photos page="later" pile="later" one title={<><IconButton icon="back" label="Everything else" onClick={() => go("rest")} />Decide later</>} empty={<Empty icon="later" title="Nothing put aside">Press L on a photo you can't decide about yet.</Empty>} />;
}

function Months({ filter }: { filter: Filter }) {
  const months = useAsk(() => api.months(filter), [filter]);
  if (!months) return <div className="fill" />;
  const years = new Map<string, Month[]>();
  for (const m of months) {
    const year = m.month.slice(0, 4);
    years.set(year, [...(years.get(year) ?? []), m]);
  }
  return (
    <div className="list">
      {[...years].map(([year, list]) => {
        const left = list.reduce((n, m) => n + m.left, 0);
        return (
          <section key={year} className="year">
            <h2>{year || "No date"}<small>{left ? `${num(left)} left` : "Done"}</small></h2>
            <div className="months">{list.map((m) => <Card key={m.month} m={m} onOpen={() => open(m.month, filter)} />)}</div>
          </section>
        );
      })}
    </div>
  );
}

function Card({ m, onOpen }: { m: Month; onOpen: () => void }) {
  return (
    <button className={`cover${m.left ? "" : " done"}`} onClick={onOpen}>
      <img src={pic(m.cover)} alt="" />
      <span>
        <b>{m.month.length > 4 ? monthName(`${m.month}-01`) : title(m.month)}</b>
        <small>{m.left ? `${num(m.left)}${m.left < m.total ? ` of ${num(m.total)}` : ""} left, ${bytes(m.bytes)}` : <><Icon name="check" size={13} />Done{m.later > 0 && `, ${num(m.later)} for later`}</>}</small>
      </span>
    </button>
  );
}

export function MonthPage({ id }: { id: number }) {
  const at = text(id);
  const page = `rest/${id}`;
  const [{ filter }] = useView(page);
  const staged = useStore(state)?.piles.marked.count;
  const months = useAsk(() => api.months(filter), [filter]) ?? [];
  // Newest first. Going on means going back in time, then to newer months that were passed over.
  const older = months.filter((m) => m.month < at);
  const newer = months.filter((m) => m.month > at);
  const next = [...older, ...newer].find((m) => m.left);
  const step = (m: Month | undefined, icon: "back" | "next", label: string) => <IconButton icon={icon} label={m ? title(m.month) : label} disabled={!m} onClick={() => m && open(m.month, filter)} />;
  const on = next && <button className="btn primary" onClick={() => open(next.month, filter)}>Go on to {title(next.month)}</button>;
  const inside = at.length > 4 ? { from: `${at}-01`, to: `${at}-31` } : { from: `${at}-01-01`, to: `${at}-12-31` };
  return (
    <Photos
      page={page}
      pile="rest"
      base={{ month: at }}
      one
      title={<><IconButton icon="back" label="All months" onClick={() => go("rest")} />{title(at)}</>}
      actions={<div className="steps">{step(older[0], "back", "No earlier month")}{step(newer[newer.length - 1], "next", "No later month")}</div>}
      after={on}
      empty={
        <Empty icon="check" title={`${title(at)} is done`}>
          {next && <p>{count(next.left, "photo")} left in {title(next.month)}.</p>}
          {on}
          {!!staged && <button className="btn" onClick={() => go("staging")}>Go to Staging</button>}
          {at && <button className="link" onClick={() => (setView("library", { filter: inside }), go("library"))}>See {title(at)} in the library</button>}
        </Empty>
      }
    />
  );
}
