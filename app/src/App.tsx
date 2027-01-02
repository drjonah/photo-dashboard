import { lazy, Suspense, useEffect } from "react";
import { num } from "./format";
import { Back, Page, Status } from "./Page";
import { AlbumPage, Albums, OnThisDay, TripPage, Trips } from "./pages/Cards";
import { Drives } from "./pages/Drives";
import { Cleanup, Done } from "./pages/Cleanup";
import { Groups } from "./pages/Groups";
import { Log } from "./pages/Log";
import { Later, MonthPage, Rest } from "./pages/Months";
import { People, PersonPage } from "./pages/People";
import { Phone } from "./pages/Phone";
import { Photos } from "./pages/Photos";
import { Settings } from "./pages/Settings";
import { Staging } from "./pages/Staging";
import { broken, go, pulse, refresh, route, state, undo, useStore, viewing, type Route } from "./store";
import { Empty, Icon, Mark, useKeys, type IconName } from "./ui";
import { Viewer } from "./Viewer";

const loadMap = () => import("./pages/MapPage");
const MapPage = lazy(() => loadMap().then((m) => ({ default: m.MapPage })));
// The map is by far the largest part, so it loads once everything else is on screen.
setTimeout(() => void loadMap().then((m) => m.prepare()), 2500);

export default function App() {
  const r = useStore(route);
  const s = useStore(state);
  const why = useStore(broken);
  const open = !!useStore(viewing);
  useKeys((e) => {
    if (e.metaKey && e.key === "z" && !viewing.get()) return undo(), true;
    if (e.metaKey && e.key === ",") return viewing.set(null), go("settings"), true;
  });
  // A first start begins where there is something to do.
  const first = s && !s.drives.length;
  useEffect(() => {
    if (first && !location.hash) go("drives");
  }, [first]);
  if (!s) {
    return (
      <div className="start" data-tauri-drag-region>
        {why ? <Empty icon="warn" title="Lumen can't open its library"><p>{why}</p><button className="btn" onClick={refresh}>Try again</button></Empty> : <div className="opening"><Mark size={44} /><p>Opening your library</p></div>}
      </div>
    );
  }
  return (
    <>
      <div className="app" inert={open}>
        <Sidebar at={r} />
        <Current r={r} />
      </div>
      <Viewer />
    </>
  );
}

function Current({ r }: { r: Route }) {
  const hide = useStore(state)?.hide_shots;
  switch (r.page) {
    case "favorites": return <Photos key="favorites" page="favorites" base={{ fav: true }} title={<><Back to="albums" />Favorites</>} empty={<Empty icon="heart" title="No favorites yet">Press F on any photo.</Empty>} />;
    case "albums": return r.id ? <AlbumPage key={r.id} id={r.id} /> : <Albums />;
    case "people": return r.id ? <PersonPage key={r.id} id={r.id} /> : <People />;
    case "trips": return r.id ? <TripPage key={r.id} id={r.id} /> : <Trips kind="trip" />;
    case "outings": return <Trips kind="event" />;
    case "day": return <OnThisDay />;
    case "map": return <Suspense fallback={<Page title="Places"><div className="map" /></Page>}><MapPage /></Suspense>;
    case "cleanup": return <Cleanup />;
    case "dup": return <Groups key="dup" similar={false} />;
    case "sim": return <Groups key="sim" similar />;
    case "shot": return <Photos key="shot" page="shot" pile="shot" one title={<><Back to="cleanup" />Screenshots</>} empty={<Done pile="shot" title="No screenshots left" />} />;
    case "live": return <Photos key="live" page="live" pile="live" title={<><Back to="cleanup" />Live photos</>} empty={<Done pile="live" title="No clips left" />} />;
    case "ideas": return <Photos key="ideas" page="ideas" pile="ideas" one title={<><Back to="cleanup" />Suggested</>} empty={<Empty icon="idea" title="Nothing to suggest">Lumen suggests photos that look weak or only practical, and learns from what you delete.</Empty>} />;
    case "rest": return r.id === undefined ? <Rest key="rest" /> : <MonthPage key={r.id} id={r.id} />;
    case "later": return <Later key="later" />;
    case "staging": return <Staging />;
    case "phone": return <Phone />;
    case "drives": return <Drives />;
    case "log": return <Log />;
    case "settings": return <Settings />;
    default: return <Photos key="library" page="library" base={hide ? { hide_shots: true } : undefined} title="Library" empty={<Empty icon="library" title="No photos yet"><button className="btn" onClick={() => go("drives")}>See drives</button></Empty>} />;
  }
}

/** The few places to go, and the pages that belong to each. */
const PLACES: { page: string; icon: IconName; name: string; holds?: string[] }[][] = [
  [
    { page: "library", icon: "library", name: "Library" },
    { page: "people", icon: "person", name: "People" },
    { page: "map", icon: "map", name: "Places", holds: ["trips", "outings"] },
    { page: "albums", icon: "album", name: "Albums", holds: ["favorites", "day"] },
  ],
  [
    { page: "cleanup", icon: "broom", name: "Clean up", holds: ["dup", "sim", "shot", "live", "ideas", "rest", "later"] },
    { page: "staging", icon: "trash", name: "Staging" },
  ],
  [{ page: "drives", icon: "drive", name: "Drives", holds: ["log"] }],
];

function Sidebar({ at }: { at: Route }) {
  const s = useStore(state)!;
  const phone = useStore(pulse)?.phone;
  const staged = s.piles.marked.count + s.trash.count;
  const link = (page: string, icon: IconName, name: string, holds: string[] = [], n = 0) => (
    <button key={page} className={at.page === page || holds.includes(at.page) ? "on" : ""} aria-current={at.page === page ? "page" : undefined} onClick={() => go(page)}>
      <Icon name={icon} /><span>{name}</span>{n > 0 && <small>{num(n)}</small>}
    </button>
  );
  return (
    <nav className="side">
      <div className="brand" data-tauri-drag-region><Mark size={18} /><b data-tauri-drag-region>Lumen</b></div>
      {PLACES.map((group, i) => (
        <div key={i} className="links">
          {group.map((p) => link(p.page, p.icon, p.name, p.holds, p.page === "staging" ? staged : 0))}
          {i === PLACES.length - 1 && phone && link("phone", "phone", phone.name)}
        </div>
      ))}
      <span className="grow" data-tauri-drag-region />
      <Status />
      <div className="links">{link("settings", "gear", "Settings")}</div>
    </nav>
  );
}
