import { useEffect, useRef, useState } from "react";
import maplibregl, { type StyleSpecification } from "maplibre-gl";
import "maplibre-gl/dist/maplibre-gl.css";
import { feature, mesh } from "topojson-client";
import type { GeometryCollection, Topology } from "topojson-specification";
import worldUrl from "world-atlas/countries-50m.json?url";
import { api, pic, type Filter, type Point } from "../api";
import { FilterChips, FilterMenu, SearchBox } from "../Filters";
import { num } from "../format";
import { Page } from "../Page";
import { go, look, say, setView, STREETS, useAsk, usePref, useView } from "../store";
import { Empty, Icon } from "../ui";
import { PlacesTabs } from "./Cards";

type Box = [number, number, number, number];
const STREET_STYLE = "https://tiles.openfreemap.org/styles/dark";
const without = ({ q: _, ...rest }: Filter): Filter => rest;
/** Where the map was left. */
let spot: { center: [number, number]; zoom: number } | null = null;

/** The outlines are made for a sphere. Where one crosses the date line its longitudes jump from 180
 *  to -180, which would draw it straight across the map, so they go on past 180 instead. */
function unroll(line: number[][]): number[][] {
  let turn = 0;
  return line.map(([x, y], i) => {
    const step = i ? x - line[i - 1][0] : 0;
    if (Math.abs(step) > 180) turn -= Math.sign(step) * 360;
    return [x + turn, y];
  });
}
function unrollRing(ring: number[][]): number[][] {
  const out = unroll(ring);
  const [a, b] = [out[0], out[out.length - 1]];
  // All the way around: this is Antarctica, which closes at the pole.
  return Math.abs(a[0] - b[0]) > 1 ? [...out, [b[0], -89.9], [a[0], -89.9], a] : out;
}

/** Land and borders that come with the app, so the map works without asking anyone. */
async function drawWorld(): Promise<StyleSpecification> {
  const world = (await (await fetch(worldUrl)).json()) as Topology<{ countries: GeometryCollection; land: GeometryCollection }>;
  const land = feature(world, world.objects.land) as GeoJSON.FeatureCollection<GeoJSON.MultiPolygon | GeoJSON.Polygon>;
  for (const { geometry: g } of land.features) {
    if (g.type === "Polygon") g.coordinates = g.coordinates.map(unrollRing);
    else g.coordinates = g.coordinates.map((p) => p.map(unrollRing));
  }
  const borders = mesh(world, world.objects.countries, (a, b) => a !== b);
  borders.coordinates = borders.coordinates.map(unroll);
  return {
    version: 8,
    projection: { type: "globe" },
    sources: {
      land: { type: "geojson", data: land },
      borders: { type: "geojson", data: { type: "Feature", properties: {}, geometry: borders } },
    },
    layers: [
      { id: "sea", type: "background", paint: { "background-color": "#182028" } },
      { id: "land", type: "fill", source: "land", paint: { "fill-color": "#363835" } },
      { id: "coast", type: "line", source: "land", paint: { "line-color": "#5d605b", "line-width": 0.7 } },
      { id: "borders", type: "line", source: "borders", paint: { "line-color": "#50534e", "line-width": 0.7 } },
    ],
  };
}

let world: Promise<StyleSpecification> | null = null;
/** The world is drawn from its outlines once, ahead of time. */
export const prepare = () => (world ??= drawWorld().catch((e) => ((world = null), Promise.reject(e))));

/** Photos near each other share a pin. The engine groups them on a grid, so two groups on either
 *  side of a line can still be too close to tell apart, and the larger one takes the other in. */
export function spread(points: Point[], zoom: number): Point[] {
  const px = (512 * 2 ** zoom) / 360;
  const out: Point[] = [];
  for (const p of [...points].sort((a, b) => b.n - a.n)) {
    const near = out.find((o) => {
      const dx = Math.abs(((p.lon - o.lon + 540) % 360) - 180) * px;
      const dy = (Math.abs(p.lat - o.lat) * px) / Math.cos((o.lat * Math.PI) / 180);
      return Math.hypot(dx, dy) < 56;
    });
    if (!near) out.push({ ...p });
    else {
      near.n += p.n;
      near.box = [Math.min(near.box[0], p.box[0]), Math.min(near.box[1], p.box[1]), Math.max(near.box[2], p.box[2]), Math.max(near.box[3], p.box[3])];
    }
  }
  return out;
}

export function MapPage() {
  const [view, onView] = useView("map");
  const [streets, setStreets] = usePref(STREETS.key, STREETS.first);
  const box = useRef<HTMLDivElement>(null);
  const map = useRef<maplibregl.Map | null>(null);
  const [area, setArea] = useState<{ box: Box | null; cell: number } | null>(null);
  const filter: Filter = view.filter;
  const extent = useAsk(() => api.extent(filter), [filter]);
  const points = useAsk(() => api.points(area!.box ? { ...filter, box: area!.box } : filter, area!.cell), [filter, area], !area);
  const inside = points?.reduce((n, p) => n + p.n, 0) ?? 0;

  useEffect(() => {
    let gone = false;
    (async () => {
      let style: StyleSpecification | string;
      try {
        style = streets ? STREET_STYLE : await prepare();
      } catch (e) {
        return say(String(e), "bad");
      }
      if (gone || !box.current) return;
      const m = new maplibregl.Map({
        container: box.current, style, center: spot?.center ?? [0, 25], zoom: spot?.zoom ?? 2.1, maxZoom: streets ? 18 : 13,
        attributionControl: streets ? { compact: true } : false, dragRotate: false, pitchWithRotate: false,
      });
      m.touchZoomRotate.disableRotation();
      map.current = m;
      const moved = () => {
        const c = m.getCenter();
        const z = m.getZoom();
        spot = { center: [c.lng, c.lat], zoom: z };
        const b = m.getBounds();
        const wide = z < 3 || b.getEast() - b.getWest() > 180;
        const wrap = (x: number) => ((((x + 180) % 360) + 360) % 360) - 180;
        setArea({ box: wide ? null : [wrap(b.getWest()), b.getSouth(), wrap(b.getEast()), b.getNorth()], cell: (360 / 2 ** z) * 0.13 });
      };
      m.on("load", () => {
        if (streets) m.setProjection({ type: "globe" });
        moved();
      });
      m.on("moveend", moved);
      m.on("error", (e) => streets && say(`The street map didn't load. ${e.error?.message ?? ""}`, "bad"));
    })();
    return () => {
      gone = true;
      map.current?.remove();
      map.current = null;
      setArea(null);
    };
  }, [streets]);

  // The first time, go to where the photos are.
  const placed = useRef(!!spot);
  useEffect(() => {
    if (placed.current || !extent?.n || !points?.length) return;
    placed.current = true;
    if (extent.east - extent.west >= 120) map.current?.jumpTo({ center: [points[0].lon, Math.max(-40, Math.min(40, points[0].lat))] });
    if (extent.east - extent.west < 120) map.current?.fitBounds([[extent.west, extent.south], [extent.east, extent.north]], { padding: 90, maxZoom: 9, duration: 0 });
  }, [extent, points]);

  useEffect(() => {
    const m = map.current;
    if (!m || !points) return;
    const open = async (p: Point) => {
      const wide = Math.max(p.box[2] - p.box[0], p.box[3] - p.box[1]);
      if (p.n > 1 && wide > 0.002 && m.getZoom() < m.getMaxZoom() - 1) {
        return m.fitBounds([[p.box[0], p.box[1]], [p.box[2], p.box[3]]], { padding: 120, maxZoom: m.getMaxZoom() });
      }
      const pad = 1e-5;
      const g = await api.grid("library", { ...filter, box: [p.box[0] - pad, p.box[1] - pad, p.box[2] + pad, p.box[3] + pad] }, "new");
      if (g.ids.length) look(g.ids, 0);
    };
    const markers = spread(points, m.getZoom()).map((p) => {
      const el = document.createElement("button");
      el.className = `pin${p.n > 1 ? " many" : ""}`;
      el.title = p.city ?? "";
      el.setAttribute("aria-label", `${num(p.n)} photos${p.city ? ` in ${p.city}` : ""}`);
      const s = Math.min(76, 42 + Math.log10(p.n) * 12);
      el.style.width = el.style.height = `${s}px`;
      const img = new Image();
      img.src = pic(p.id);
      img.alt = "";
      img.draggable = false;
      el.append(img);
      if (p.n > 1) {
        const b = document.createElement("b");
        b.textContent = num(p.n);
        el.append(b);
      }
      el.onclick = (e) => (e.stopPropagation(), void open(p).catch((x) => say(String(x), "bad")));
      return new maplibregl.Marker({ element: el, opacityWhenCovered: "0" }).setLngLat([p.lon, p.lat]).addTo(m);
    });
    return () => markers.forEach((x) => x.remove());
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [points]);

  const none = extent && !extent.n;
  return (
    <Page
      title="Places"
      sub={extent && extent.n > 0 && `${num(extent.n)} of ${num(extent.total)} photos have a place`}
      search={<SearchBox value={filter.q ?? ""} placeholder="Search" onChange={(q) => onView({ filter: q ? { ...filter, q } : without(filter) })} />}
      tools={<><PlacesTabs at="map" /><FilterMenu pile="library" base={{ place: "yes" }} view={view} onView={onView} /></>}
      chips={<FilterChips view={view} onView={onView} />}
    >
      <div className="map">
        <div ref={box} className="map-in" />
        {none && <div className="map-none"><Empty icon="map" title="No photos with a place" /></div>}
        <div className="map-tools">
          <button onClick={() => map.current?.zoomIn()} aria-label="Zoom in"><Icon name="plus" /></button>
          <button onClick={() => map.current?.zoomOut()} aria-label="Zoom out"><span>−</span></button>
        </div>
        <div className="map-foot">
          {area?.box && inside > 0 && <button className="btn" onClick={() => (setView("library", { filter: { ...filter, box: area.box! } }), go("library"))}>Show these {num(inside)} in the library</button>}
          <label title="Loads map pictures from openfreemap.org, which can see the areas you look at. Photos stay on this Mac."><input type="checkbox" checked={streets} onChange={(e) => setStreets(e.target.checked)} />Streets, from openfreemap.org</label>
        </div>
      </div>
    </Page>
  );
}
