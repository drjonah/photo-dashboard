import { Fragment, type ReactNode } from "react";
import { api, type Model, type Pulse, type Settings as Values, type Settled } from "../api";
import { bytes, num } from "../format";
import { Page } from "../Page";
import { act, ADVANCE, AUTOPLAY, pulse, START, state, STREETS, useAsk, usePref, useStore } from "../store";
import { Confirm, Segments, Switch } from "../ui";

const GB = 1e9;
const LIMITS = [1, 3, 10, 25].map((n): [string, ReactNode] => [String(n * GB), `${n} GB`]);

const KEYS: [string[], string][] = [
  [["/"], "Search"],
  [["←", "→"], "Move between photos"],
  [["Enter"], "Open a photo"],
  [["Esc"], "Back"],
  [["D"], "Stage for deletion"],
  [["K"], "Keep"],
  [["L"], "Decide later"],
  [["S"], "Skip, one at a time"],
  [["Z"], "Undo the last choice"],
  [["F"], "Favorite"],
  [["I"], "Details, in the viewer"],
  [["X"], "Select"],
  [["⌘", "A"], "Select all"],
  [["⌘", ","], "Settings"],
];

export function Settings() {
  const got = useAsk(api.settings, ["settings"]);
  const s = useStore(state)!;
  const p = useStore(pulse);
  const [start, setStart] = usePref(START.key, START.first);
  const [advance, setAdvance] = usePref(ADVANCE.key, ADVANCE.first);
  const [autoplay, setAutoplay] = usePref(AUTOPLAY.key, AUTOPLAY.first);
  const [streets, setStreets] = usePref(STREETS.key, STREETS.first);
  if (!got) return <Page title="Settings"><div className="fill" /></Page>;
  const { values, space } = got;
  const set = (change: Partial<Values>) => act(() => api.changeSettings(change));
  return (
    <Page title="Settings">
      <div className="list settings">
        <Section title="Library">
          <Row name="Open Lumen to"><Segments value={start} options={[["library", "Library"], ["last", "Where I left off"]]} onChange={setStart} /></Row>
          <Row name="Show screenshots in the library" note="Searches find them either way">
            <Switch label="Show screenshots in the library" on={values.library_shots} onChange={(library_shots) => set({ library_shots })} />
          </Row>
          <Row name="Play videos when they open"><Switch label="Play videos when they open" on={autoplay} onChange={setAutoplay} /></Row>
        </Section>

        <Section title="Clean up">
          <Row name="After Keep or Stage, go to the next photo" note="In the large view">
            <Segments value={advance} options={[["never", "Never"], ["piles", "When cleaning up"], ["always", "Always"]]} onChange={setAdvance} />
          </Row>
          <Row name="Similar photos" note="How close two photos have to be to end up in one group">
            <Segments value={values.similar} options={[["strict", "Almost the same"], ["normal", "Normal"], ["loose", "Looser"]]} onChange={(similar) => set({ similar })} />
          </Row>
        </Section>

        <Section title="Drives">
          <Row name="Look for new photos when a drive is plugged in" note="Also when Lumen opens. Reading never changes a file">
            <Switch label="Look for new photos when a drive is plugged in" on={values.read_on_connect} onChange={(read_on_connect) => set({ read_on_connect })} />
          </Row>
        </Section>

        <Section title="Search and people">
          <Analysis left={s.analysis_left} index={p?.index} />
          {p && (
            <>
              <Extra
                name="Search by description"
                m={p.meaning}
                on="Describe a photo in any search, such as a dog on the beach. Suggestions learn from what you delete"
                off="Find photos by describing them, and get suggestions that learn from you"
                ask="This deletes the model."
                use={api.useMeaning}
              />
              <Extra
                name="People"
                m={p.people}
                on="Photos are grouped by face, and a name works in any search"
                off="Group photos by who is in them"
                ask="This forgets every face and name."
                use={api.usePeople}
              />
            </>
          )}
        </Section>

        <Section title="Space on this Mac">
          <Space space={space} />
          <Row name="Limit for previews" note="Small ones let you see photos on unplugged drives. Large ones go first">
            <Segments value={String(values.previews)} options={LIMITS} onChange={(n) => set({ previews: +n })} />
          </Row>
          <Row name="Large previews" note="Made again when you open a photo">
            <button className="btn" disabled={!space.large} onClick={() => act(api.clearPreviews, () => `${bytes(space.large)} freed`)}>{space.large ? `Clear ${bytes(space.large)}` : "Nothing to clear"}</button>
          </Row>
          <Row name="Lumen's own folder" note={got.home}><button className="btn" onClick={() => act(api.revealHome)}>Show in Finder</button></Row>
        </Section>

        <Section title="Internet">
          <Row name="Street map" note="Loads map pictures from openfreemap.org, which can see the areas you look at. Photos stay on this Mac">
            <Switch label="Street map" on={streets} onChange={setStreets} />
          </Row>
        </Section>

        <Section title="Keyboard">
          <dl className="keys">
            {KEYS.map(([keys, what]) => <Fragment key={what}><dt>{keys.map((k) => <kbd key={k}>{k}</kbd>)}</dt><dd>{what}</dd></Fragment>)}
          </dl>
        </Section>
        <p className="muted">Lumen {got.version}</p>
      </div>
    </Page>
  );
}

const Section = ({ title, children }: { title: string; children: ReactNode }) => (
  <section>
    <h2>{title}</h2>
    <div className="panel">{children}</div>
  </section>
);

const Row = ({ name, note, bad, children }: { name: string; note?: ReactNode; bad?: boolean; children?: ReactNode }) => (
  <div className="row">
    <span><b>{name}</b>{note && <small className={bad ? "bad" : ""}>{note}</small>}</span>
    {children}
  </div>
);

/** What is in each photo, and the text in it. Worked out on this computer, in the background. */
function Analysis({ left, index }: { left: number; index?: Pulse["index"] }) {
  const note = !left ? "Every photo has been looked at"
    : index?.paused ? `Paused, ${num(left)} left`
    : index?.running ? `Looking at photos on this Mac, ${num(left)} left`
    : `${num(left)} left. It goes on when drives aren't being read`;
  return (
    <Row name="Search by what photos show" note={note}>
      {(left > 0 || index?.paused) && <button className="btn" onClick={() => act(() => api.pauseIndex(!index?.paused))}>{index?.paused ? "Go on" : "Pause"}</button>}
    </Row>
  );
}

/** Something that needs a model, which is only fetched when asked for. */
function Extra({ name, m, on, off, ask, use }: { name: string; m: Model; on: string; off: string; ask: string; use: (on: boolean) => Promise<void> }) {
  const turn = (to: boolean) => act(() => use(to));
  const note = m.ready ? `On. ${on}`
    : m.working ? (m.got < m.size ? `Downloading, ${bytes(m.got)} of ${bytes(m.size)}` : "Almost ready")
    : (m.error ?? `${off}. Needs a ${bytes(m.size)} download, then runs on this Mac`);
  return (
    <>
      <Row name={name} note={note} bad={!!m.error && !m.working}>
        {m.ready ? <Confirm ask={ask} yes="Turn off" onYes={() => turn(false)}>Turn off</Confirm>
          : m.working ? <button className="btn" onClick={() => turn(false)}>Cancel</button>
          : <button className="btn" onClick={() => turn(true)}>{m.error ? "Try again" : "Turn on"}</button>}
      </Row>
      {m.working && <i className="bar wide"><b style={{ width: `${(m.got / m.size) * 100}%` }} /></i>}
    </>
  );
}

function Space({ space }: Pick<Settled, "space">) {
  const parts: [string, string, number][] = [["rest", "Small previews", space.small], ["shot", "Large previews", space.large], ["dup", "Index", space.index], ["other", "Models", space.models]];
  const all = parts.reduce((n, [, , b]) => n + b, 0);
  return (
    <div className="space">
      <p><b>{bytes(all)}</b> used by Lumen{space.free !== null && <small>{bytes(space.free)} free on this Mac</small>}</p>
      <div className="storage" aria-hidden="true">{parts.map(([k, , b]) => b > 0 && <i key={k} className={`s-${k}`} style={{ flex: b }} />)}</div>
      <div className="legend">{parts.map(([k, name, b]) => b > 0 && <span key={k}><i className={`s-${k}`} />{name}<b>{bytes(b)}</b></span>)}</div>
    </div>
  );
}
