import { lazy, Suspense, useEffect } from "react";
import { num } from "./format";
import { Page } from "./Page";
import { AlbumPage, Albums, OnThisDay, TripPage, Trips } from "./pages/Cards";
import { Drives } from "./pages/Drives";
import { Groups } from "./pages/Groups";
import { Log } from "./pages/Log";
import { Later, MonthPage, Rest } from "./pages/Months";
import { People, PersonPage } from "./pages/People";
import { Phone } from "./pages/Phone";
import { Photos } from "./pages/Photos";
import { Settings } from "./pages/Settings";
import { Staging } from "./pages/Staging";
import { broken, go, pulse, refresh, route, state, undo, useStore, viewing, type Route } from "./store";
import { Empty, Icon, useKeys, type IconName } from "./ui";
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
    case "favorites": return <Photos key="favorites" page="favorites" base={{ fav: true }} title="Favorites" empty={<Empty icon="heart" title="No favorites yet">Press F on any photo.</Empty>} />;
    case "albums": return r.id ? <AlbumPage key={r.id} id={r.id} /> : <Albums />;
    case "people": return r.id ? <PersonPage key={r.id} id={r.id} /> : <People />;
    case "trips": return r.id ? <TripPage key={r.id} id={r.id} /> : <Trips />;
    case "day": return <OnThisDay />;
    case "map": return <Suspense fallback={<Page title="Map"><div className="map" /></Page>}><MapPage /></Suspense>;
    case "dup": return <Groups key="dup" similar={false} />;
    case "sim": return <Groups key="sim" similar />;
    case "shot": return <Photos key="shot" page="shot" pile="shot" one title="Screenshots" empty={<Empty icon="screen" title="No screenshots left" />} />;
    case "live": return <Photos key="live" page="live" pile="live" title="Live photos" lead={<span className="muted">Staging removes the clip. The photo stays.</span>} empty={<Empty icon="live" title="No clips left">A live photo is a photo with a clip of a few seconds.</Empty>} />;
    case "ideas": return <Photos key="ideas" page="ideas" pile="ideas" one title="Suggested" empty={<Empty icon="idea" title="Nothing to suggest">Lumen suggests photos that look weak or only practical, and learns from what you delete.</Empty>} />;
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

const Mark = ({ size }: { size: number }) => (
  <svg width={size} height={size} viewBox="0 0 24 24" aria-hidden="true">
    <circle cx="12" cy="12" r="4.6" fill="var(--accent)" />
    <g stroke="var(--accent)" strokeWidth="1.7" strokeLinecap="round">
      {[0, 45, 90, 135, 180, 225, 270, 315].map((a) => <path key={a} d="M12 2.2v2.6" transform={`rotate(${a} 12 12)`} />)}
    </g>
  </svg>
);

function Sidebar({ at }: { at: Route }) {
  const s = useStore(state)!;
  const phone = useStore(pulse)?.phone;
  const link = (page: string, icon: IconName, name: string, n?: number, loud = false) => (
    <button className={at.page === page || (page === "drives" && at.page === "log") || (page === "rest" && at.page === "later") ? "on" : ""} aria-current={at.page === page ? "page" : undefined} onClick={() => go(page)}>
      <Icon name={icon} /><span>{name}</span>{n ? <small className={loud ? "loud" : undefined}>{num(n)}</small> : null}
    </button>
  );
  return (
    <nav className="side">
      <div className="brand" data-tauri-drag-region><Mark size={19} /><b data-tauri-drag-region>Lumen</b></div>
      <div className="links">
        {link("library", "library", "Library", s.library)}
        {link("people", "person", "People", s.people)}
        {link("map", "map", "Map")}
        {link("trips", "trip", "Trips", s.trips)}
        {link("day", "calendar", "On this day")}
        {link("favorites", "heart", "Favorites", s.favorites)}
        {link("albums", "album", "Albums", s.albums.length)}
        <h2>Clean up</h2>
        {link("dup", "copies", "Duplicates", s.piles.dup.count)}
        {link("sim", "similar", "Similar", s.piles.sim.count)}
        {link("shot", "screen", "Screenshots", s.piles.shot.count)}
        {link("live", "live", "Live photos", s.piles.live.count)}
        {link("ideas", "idea", "Suggested", s.piles.ideas.count)}
        {link("rest", "rest", "Everything else", s.piles.rest.count)}
        {link("staging", "trash", "Staging", s.piles.marked.count + s.trash.count, true)}
        <h2 />
        {link("drives", "drive", "Drives")}
        {phone && link("phone", "phone", phone.name, phone.count ?? undefined)}
      </div>
      <div className="links foot">{link("settings", "gear", "Settings")}</div>
    </nav>
  );
}
