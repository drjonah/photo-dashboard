import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { pic } from "./api";

export type View = { k: number; x: number; y: number };
export const FIT: View = { k: 1, x: 0, y: 0 };

/** One photo that can be zoomed and dragged. The view is held outside, so that it stays the same
 *  when flipping between lookalikes. */
export function ZoomPhoto({ id, ratio, color, view, onView, fill }: { id: number; ratio: number; color?: string | null; view: View; onView: (v: View) => void; fill?: boolean }) {
  const box = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ w: 0, h: 0 });
  const [loaded, setLoaded] = useState(0);
  const [none, setNone] = useState(false);
  const drag = useRef<{ x: number; y: number; from: View; moved: boolean } | null>(null);
  const tapped = useRef(-1000);
  useLayoutEffect(() => {
    const el = box.current!;
    const read = () => setSize({ w: el.clientWidth, h: el.clientHeight });
    read();
    const o = new ResizeObserver(read);
    o.observe(el);
    return () => o.disconnect();
  }, []);
  useEffect(() => {
    setLoaded(0);
    setNone(false);
  }, [id]);

  const w = Math.min(size.w, size.h * ratio);
  const h = w / ratio;
  const clamp = (v: View): View => {
    const k = Math.max(1, Math.min(10, v.k));
    const mx = Math.max(0, (w * k - size.w) / 2);
    const my = Math.max(0, (h * k - size.h) / 2);
    return k === 1 ? FIT : { k, x: Math.max(-mx, Math.min(mx, v.x)), y: Math.max(-my, Math.min(my, v.y)) };
  };
  /** Zoom so that the point under the pointer stays where it is. */
  const zoom = (k: number, cx: number, cy: number) => {
    const r = box.current!.getBoundingClientRect();
    const [px, py] = [cx - r.left - r.width / 2, cy - r.top - r.height / 2];
    k = Math.max(1, Math.min(10, k));
    onView(clamp({ k, x: px - ((px - view.x) * k) / view.k, y: py - ((py - view.y) * k) / view.k }));
  };
  const now = useRef({ zoom, view, clamp, onView });
  now.current = { zoom, view, clamp, onView };
  useEffect(() => {
    const el = box.current!;
    const wheel = (e: WheelEvent) => {
      const { view, zoom, clamp, onView } = now.current;
      if (e.ctrlKey) {
        e.preventDefault();
        zoom(view.k * Math.exp(-e.deltaY * 0.012), e.clientX, e.clientY);
      } else if (view.k > 1) {
        e.preventDefault();
        onView(clamp({ k: view.k, x: view.x - e.deltaX, y: view.y - e.deltaY }));
      }
    };
    // A trackpad pinch arrives as gesture events in the app's web view.
    let start = 1;
    const gs = (e: Event) => (e.preventDefault(), (start = now.current.view.k));
    const gc = (e: Event) => {
      e.preventDefault();
      const g = e as Event & { scale: number; clientX: number; clientY: number };
      now.current.zoom(start * g.scale, g.clientX, g.clientY);
    };
    el.addEventListener("wheel", wheel, { passive: false });
    el.addEventListener("gesturestart", gs);
    el.addEventListener("gesturechange", gc);
    return () => {
      el.removeEventListener("wheel", wheel);
      el.removeEventListener("gesturestart", gs);
      el.removeEventListener("gesturechange", gc);
    };
  }, []);

  const px = view.k > 1.3 ? 4096 : 2048;
  return (
    <div
      ref={box}
      className={`zoom${view.k > 1 ? " in" : ""}${fill ? " fill" : ""}`}
      onPointerDown={(e) => {
        if (e.button) return;
        e.currentTarget.setPointerCapture(e.pointerId);
        drag.current = { x: e.clientX, y: e.clientY, from: view, moved: false };
      }}
      onPointerMove={(e) => {
        const d = drag.current;
        if (!d) return;
        const [dx, dy] = [e.clientX - d.x, e.clientY - d.y];
        if (Math.abs(dx) + Math.abs(dy) > 4) d.moved = true;
        if (d.moved && view.k > 1) onView(clamp({ k: view.k, x: d.from.x + dx, y: d.from.y + dy }));
      }}
      onPointerUp={(e) => {
        const d = drag.current;
        drag.current = null;
        if (!d || d.moved) return;
        // A double click is one click here, or its second half would undo the first.
        const again = e.timeStamp - tapped.current < 350;
        tapped.current = e.timeStamp;
        if (!again) view.k > 1 ? onView(FIT) : zoom(2.5, e.clientX, e.clientY);
      }}
      onPointerCancel={() => (drag.current = null)}
    >
      <div className="zoom-in" style={{ width: w, height: h, transform: `translate(${view.x}px, ${view.y}px) scale(${view.k})`, background: color ?? undefined }}>
        <img key={`s${id}`} src={pic(id)} alt="" draggable={false} onError={() => setNone(true)} />
        {!none && [2048, 4096].filter((p) => p <= Math.max(px, loaded)).map((p) => (
          <img key={`${p}-${id}`} src={pic(id, p as 2048)} alt="" draggable={false} style={{ opacity: loaded >= p ? 1 : 0 }} onLoad={() => setLoaded((l) => Math.max(l, p))} />
        ))}
        {none && <p>{id < 0 ? "The iPhone didn't send this photo." : "This photo can't be shown until its drive is plugged in."}</p>}
      </div>
    </div>
  );
}
