import { useCallback, useEffect, useMemo, useState, type ReactNode } from "react";
import { api, type Filter, type Grid } from "../api";
import { FilterBar, SearchBox } from "../Filters";
import { num } from "../format";
import { PhotoGrid } from "../Grid";
import { withAlso } from "../layout";
import { Page, sum } from "../Page";
import { act, decide, favorite, go, pulse, state, useAsk, usePref, useStore, useView } from "../store";
import { Empty, Icon, IconButton, Segments } from "../ui";
import { AlbumMenu, copyOut } from "../Viewer";
import { One } from "./One";

/** Any set of photos: the library, a pile to go through, an album, a trip. */
export function Photos({ page, pile = "library", base = {}, title, sub, actions, empty, one, overview, after, lead, album, person }: {
  page: string; pile?: string; base?: Filter; title: ReactNode; sub?: ReactNode; actions?: ReactNode; empty: ReactNode;
  /** Offer going through them one at a time. */
  one?: boolean;
  /** Another way to look at the whole page, which comes first. */
  overview?: { name: string; show: (filter: Filter) => ReactNode };
  /** Where to go on once all are gone through one at a time. */
  after?: ReactNode;
  lead?: ReactNode;
  album?: number;
  /** Whose photos these are, so that ones of someone else can be taken out. */
  person?: { id: number; name: string | null };
}) {
  const [view, setView] = useView(page);
  const [size, setSize] = usePref("size", 190);
  const [mode, setMode] = usePref<"over" | "all" | "one">(`mode-${base.month === undefined ? page : "month"}`, overview ? "over" : "all");
  const [selected, setSelected] = useState<Set<number>>(new Set());
  const filter = { ...view.filter, ...base };
  const asked = JSON.stringify([pile, filter]);
  const tag = (grid: Grid) => ({ asked, grid });
  const exact = useAsk(() => api.grid(pile, filter, view.sort).then(tag), [page, asked, view.sort]);
  // Photos that fit the words without being labelled with them come after the ones that are.
  const meaning = useStore(pulse)?.meaning;
  const smart = !!view.filter.q && !!meaning?.ready;
  const also = useAsk(() => api.looksLike(pile, filter).then(tag), [page, asked, smart], !smart);
  const more = smart && also?.asked === exact?.asked && also?.grid.ids.length ? also.grid : undefined;
  const grid = useMemo(() => (exact && more ? withAlso(exact.grid, more) : exact?.grid), [exact, more]);
  const drives = useStore(state)?.drives;
  const narrowed = Object.keys(view.filter).length > 0;

  // Photos that left the page are no longer selected.
  useEffect(() => {
    if (!grid || !selected.size) return;
    const here = new Set(grid.ids);
    const left = [...selected].filter((id) => here.has(id));
    if (left.length !== selected.size) setSelected(new Set(left));
  }, [grid, selected]);
  const clear = useCallback(() => setSelected(new Set()), []);

  const body = () => {
    if (!grid) return <div className="fill" />;
    if (!grid.ids.length) {
      if (narrowed) {
        return <Empty icon="search" title="Nothing matches">
          {view.filter.q && meaning && !meaning.on && <p>Lumen can also search by what a photo looks like. <button className="link" onClick={() => go("settings")}>Turn it on in Settings</button></p>}
          <button className="btn" onClick={() => setView({ filter: {} })}>Clear filters</button>
        </Empty>;
      }
      return <>{empty}</>;
    }
    if (overview && mode === "over") return overview.show(filter);
    if (one && mode === "one") return <One ids={grid.ids} later={pile === "later"} after={after} />;
    return <PhotoGrid key={page} grid={grid} page={`${page}?${JSON.stringify(view)}`} size={size} byDay={view.sort !== "big" || !!more} selected={selected} onSelect={setSelected} next={one || pile === "live"} />;
  };
  if (drives && !drives.length) {
    return (
      <Page title={title}>
        <Empty icon="drive" title="Add a drive to see your photos"><button className="btn primary" onClick={() => go("drives")}>Add a drive</button></Empty>
      </Page>
    );
  }
  const ids = [...selected];
  // Here it is about the clips of the photos shown, and not about the photos.
  const clips = pile === "live";
  return (
    <Page
      title={title}
      sub={sub ?? (grid && sum(grid.ids.length, pile === "library" ? 0 : grid.bytes, clips ? "clip" : "photo"))}
      actions={actions ?? (clips && grid && grid.ids.length > 0 && <button className="btn primary" title="The photos stay" onClick={() => decide(grid.ids, "delete")}>Stage {grid.ids.length === 1 ? "the clip" : `all ${num(grid.ids.length)} clips`}</button>)}
      search={<SearchBox value={view.filter.q ?? ""} onChange={(q) => setView({ filter: q ? { ...view.filter, q } : without(view.filter) })} placeholder={pile === "library" ? "Beach, Tokyo, July 2023, receipt" : "Search here"} />}
      tools={
        selected.size ? (
          <div className="tools picked">
            <IconButton icon="close" label="Clear selection (Esc)" onClick={clear} />
            <b>{num(ids.length)} selected</b>
            <span className="grow" />
            <button className="btn keep" onClick={() => decide(ids, "keep").then(clear)} title="Keep (K)"><Icon name="check" size={15} />{clips ? "Keep clips" : "Keep"}</button>
            <button className="btn del" onClick={() => decide(ids, "delete").then(clear)} title="Stage for deletion (D)"><Icon name="trash" size={15} />{clips ? "Stage clips" : "Stage"}</button>
            {pile !== "library" && pile !== "later" && !clips && <button className="btn" onClick={() => decide(ids, "later").then(clear)} title="Decide later (L)"><Icon name="later" size={15} />Later</button>}
            {pile !== "library" && pile !== "later" ? null : <button className="btn" onClick={() => decide(ids, null).then(clear)}>{pile === "later" ? "Put back" : "Clear choice"}</button>}
            {!clips && (
              <>
                <button className="btn" onClick={() => favorite(ids, true).then(clear)} title="F"><Icon name="heart" size={15} />Favorite</button>
                <AlbumMenu ids={ids} className="btn" align="right" label={<><Icon name="album" size={15} />Album</>} />
              </>
            )}
            {album !== undefined && <button className="btn" onClick={() => act(() => api.removeFromAlbum(album, ids), () => "Removed from this album").then(clear)}>Remove from album</button>}
            {person && <button className="btn" onClick={() => act(() => api.notPerson(person.id, ids), () => (person.name ? `Not ${person.name}` : "Taken out")).then(clear)}>Not {person.name ?? "this person"}</button>}
            <button className="btn" onClick={() => copyOut(ids)}><Icon name="copyout" size={15} />Copy to</button>
          </div>
        ) : (
          <div className="tools">
            {one && <Segments value={mode} options={[...(overview ? [["over", overview.name] as ["over", string]] : []), ["all", "All"], ["one", "One at a time"]]} onChange={setMode} />}
            {lead}
            <FilterBar pile={pile} base={base} view={view} onView={setView} sortable={!(overview && mode === "over")} />
            {(!one || mode === "all") && (
              <input className="size" type="range" min={100} max={360} value={size} aria-label="Photo size" title="Photo size" onChange={(e) => setSize(+e.target.value)} />
            )}
          </div>
        )
      }
    >
      {body()}
    </Page>
  );
}

const without = ({ q: _, ...rest }: Filter): Filter => rest;
