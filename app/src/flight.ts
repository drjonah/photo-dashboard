// A photo grows out of its place on the page when it opens, and shrinks back into it when it closes.
// Only for show: the viewer is open or closed at once, whatever happens here.

const EASE = "cubic-bezier(0.2, 0.8, 0.2, 1)";
const still = () => document.hidden || matchMedia("(prefers-reduced-motion: reduce)").matches;

/** Where a photo is on the page behind the viewer, if it can be seen there. */
function placeOf(id: number): DOMRect | null {
  const r = document.querySelector(`.app [data-photo="${id}"]`)?.getBoundingClientRect();
  return r && r.width > 0 && r.bottom > 0 && r.top < innerHeight && r.right > 0 && r.left < innerWidth ? r : null;
}

/** The shape of a photo that is on the page, before its details are read. */
export function shapeOf(id: number): number | null {
  const r = document.querySelector(`.app [data-photo="${id}"]`)?.getBoundingClientRect();
  return r?.width && r.height ? r.width / r.height : null;
}

let from: DOMRect | null = null;
/** Remember where a photo is, just before the viewer opens with it. */
export const takeOff = (id: number) => void (from = placeOf(id));

/** Let the photo in a viewer that just opened grow from where it was. */
export function flyIn(viewer: HTMLElement) {
  const r = from;
  from = null;
  if (still()) return;
  viewer.animate([{ backgroundColor: "transparent" }, {}], { duration: 220, easing: "ease-out" });
  for (const el of viewer.querySelectorAll("header, aside, .film")) el.animate([{ opacity: 0 }, {}], { duration: 260, easing: "ease-in" });
  const photo = viewer.querySelector(".zoom-in");
  const stage = viewer.querySelector(".stage")!.getBoundingClientRect();
  if (!photo) return;
  if (!r) return void photo.animate([{ opacity: 0 }, {}], 160);
  const w = Math.min(stage.width, (stage.height * r.width) / r.height);
  const [x, y] = [r.left + r.width / 2 - stage.left - stage.width / 2, r.top + r.height / 2 - stage.top - stage.height / 2];
  photo.animate([{ transform: `translate(${x}px, ${y}px) scale(${r.width / w})` }, { transform: "none" }], { duration: 300, easing: EASE });
}

/** Call before the viewer closes. What comes back is for after: it lets a copy of the photo shrink
 *  into its place, which the page may have scrolled to meanwhile. */
export function flyOut(id: number): () => void {
  const photo = document.querySelector<HTMLElement>(".viewer .zoom-in");
  if (!photo || still()) return () => {};
  const r = photo.getBoundingClientRect();
  const shroud = document.createElement("div");
  shroud.className = "shroud";
  const copy = photo.cloneNode(true) as HTMLElement;
  Object.assign(copy.style, { position: "absolute", left: `${r.left}px`, top: `${r.top}px`, width: `${r.width}px`, height: `${r.height}px`, transform: "none" });
  shroud.append(copy);
  document.body.append(shroud);
  return () => {
    // Two frames: one for the page to scroll, one for it to draw what it scrolled to.
    requestAnimationFrame(() => requestAnimationFrame(() => {
      const to = placeOf(id);
      const time = { duration: 240, easing: EASE, fill: "forwards" } as const;
      shroud.animate([{}, { backgroundColor: "transparent" }], time);
      if (to) {
        const [x, y] = [to.left + to.width / 2 - r.left - r.width / 2, to.top + to.height / 2 - r.top - r.height / 2];
        copy.animate([{}, { transform: `translate(${x}px, ${y}px) scale(${to.width / r.width})` }], time);
      } else {
        copy.animate([{}, { opacity: 0 }], time);
      }
    }));
    setTimeout(() => shroud.remove(), 300);
  };
}
