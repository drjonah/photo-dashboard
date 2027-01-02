// What the whole window shares: the current page, the library's state, and the last message.
import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { api, type Decision, type Filter, type Pulse, type Sort, type State } from "./api";
import { takeOff } from "./flight";
import { count, num } from "./format";

function store<T>(value: T) {
  const subs = new Set<() => void>();
  return {
    get: () => value,
    set(next: T) {
      if (Object.is(next, value)) return;
      value = next;
      subs.forEach((f) => f());
    },
    sub(f: () => void) {
      subs.add(f);
      return () => void subs.delete(f);
    },
  };
}
type Store<T> = ReturnType<typeof store<T>>;
export const useStore = <T>(s: Store<T>) => useSyncExternalStore(s.sub, s.get);

// ---- the library ----

export const pulse = store<Pulse | null>(null);
export const state = store<State | null>(null);
/** Why the library can't be shown at all. */
export const broken = store<string | null>(null);

let reading: Promise<void> | null = null;
let stale = false;

/** Read the state again. Calls that come in meanwhile are answered by one more read. */
export function refresh(): Promise<void> {
  if (reading) {
    stale = true;
    return reading;
  }
  reading = (async () => {
    do {
      stale = false;
      try {
        state.set(await api.state());
        broken.set(null);
      } catch (e) {
        if (!state.get()) broken.set(String(e));
        else say(String(e), "bad");
      }
    } while (stale);
  })().finally(() => (reading = null));
  return reading;
}

export async function watch() {
  for (;;) {
    try {
      const p = await api.pulse();
      pulse.set(p);
      if (p.rev !== state.get()?.rev) await refresh();
    } catch (e) {
      if (!state.get()) broken.set(String(e));
    }
    const busy = pulse.get()?.job || pulse.get()?.scan;
    await new Promise((r) => setTimeout(r, document.hidden ? 4000 : busy ? 400 : 1200));
  }
}

// ---- messages ----

export type Notice = { text: string; tone: "plain" | "bad"; undo?: boolean; n: number };
export const notice = store<Notice | null>(null);
let said = 0;
let timer = 0;

/** A line in the title bar. Problems stay until something else is said. */
export function say(text: string, tone: Notice["tone"] = "plain", undo = false) {
  clearTimeout(timer);
  const n = ++said;
  notice.set({ text, tone, undo, n });
  timer = window.setTimeout(() => notice.get()?.n === n && notice.set(null), tone === "bad" ? 12000 : 6000);
}

/** Do something, then show what changed. Problems are said, never thrown. */
export async function act<T>(f: () => Promise<T>, done?: (r: T) => string | null | void, undo = false): Promise<T | undefined> {
  try {
    const r = await f();
    const text = done?.(r);
    if (text) say(text, "plain", undo);
    await refresh();
    return r;
  } catch (e) {
    say(String(e), "bad");
    await refresh();
  }
}

export const undo = () => act(api.undo, (n) => (n ? "Undone" : "Nothing to undo"));

// ---- remembered choices ----

type Pref<T> = { key: string; first: T };
/** The page to begin on. */
export const START: Pref<"library" | "last"> = { key: "start", first: "library" };
/** When the viewer moves on after a decision. */
export const ADVANCE: Pref<"never" | "piles" | "always"> = { key: "advance", first: "piles" };
export const AUTOPLAY: Pref<boolean> = { key: "autoplay", first: false };
export const STREETS: Pref<boolean> = { key: "streets", first: false };

function remembered<T>(key: string, first: T): T {
  try {
    const s = localStorage.getItem(key);
    return s === null ? first : JSON.parse(s);
  } catch {
    return first;
  }
}
const remember = (key: string, v: unknown) => localStorage.setItem(key, JSON.stringify(v));

export function usePref<T>(key: string, first: T): [T, (v: T) => void] {
  const [v, set] = useState<T>(() => remembered(key, first));
  return [v, (next) => (set(next), remember(key, next))];
}

// ---- pages ----

export type Route = { page: string; id?: number; key: string };

function parse(): Route {
  const [page = "library", id] = location.hash.replace(/^#\/?/, "").split("/").filter(Boolean);
  return { page, id: id ? Number(id) : undefined, key: id ? `${page}/${id}` : page };
}
if (!location.hash && remembered(START.key, START.first) === "last") location.hash = `#/${remembered("last", "library")}`;
export const route = store<Route>(parse());
window.addEventListener("hashchange", () => {
  route.set(parse());
  remember("last", route.get().key);
});
export const go = (path: string) => {
  location.hash = `#/${path}`;
};

/** Filters stay as they were when coming back to a page. */
export type View = { filter: Filter; sort: Sort };
const views = store<Record<string, View>>({});
export const defaultSort = (page: string): Sort => (["dup", "sim", "shot", "live", "ideas", "rest"].includes(page) ? "big" : "new");
export function useView(page: string): [View, (v: Partial<View>) => void] {
  const view = useStore(views)[page] ?? { filter: {}, sort: defaultSort(page) };
  return [view, (v) => setView(page, v)];
}
export function setView(page: string, v: Partial<View>) {
  const now = views.get()[page] ?? { filter: {}, sort: defaultSort(page) };
  views.set({ ...views.get(), [page]: { ...now, ...v } });
}

// ---- reading ----

/** Ask the engine, and ask again when the library changes. Keeps the last answer meanwhile. */
export function useAsk<T>(ask: () => Promise<T>, deps: unknown[], hold = false): T | undefined {
  const rev = useStore(state)?.rev;
  const [got, set] = useState<{ key: string; value: T }>();
  const key = JSON.stringify(deps);
  const turn = useRef(0);
  useEffect(() => {
    if (hold) return;
    const mine = ++turn.current;
    ask().then(
      (value) => mine === turn.current && set({ key, value }),
      (e) => mine === turn.current && say(String(e), "bad"),
    );
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, rev, hold]);
  return got?.value;
}

// ---- the open photo ----

/** `next` moves on after each decision, for going through a pile. `same` holds the zoom from one
 *  photo to the next, for comparing lookalikes. */
export type Viewing = { ids: number[]; at: number; next?: boolean; same?: boolean };
export const viewing = store<Viewing | null>(null);
export function look(ids: number[], at: number, next = false, same = false) {
  if (!viewing.get()) takeOff(ids[at]);
  viewing.set({ ids, at, next, same });
}
/** The photo that was on screen when the viewer closed, so the page can show where it is. */
export const lastSeen = store<number | null>(null);

// ---- deciding ----

/** On the page for live photos, only their clips are decided on. */
export const noun = () => (route.get().page === "live" ? "clip" : "photo");
const words = { delete: "staged", keep: "kept", later: "put aside for later" };
export const decide = (ids: number[], to: Decision) =>
  act(
    () => api.decide(ids, to),
    (n) => (to ? `${count(n, noun())} ${words[to]}` : `${count(n, noun())} taken back`) + (n < ids.length && to === "delete" ? `, ${num(ids.length - n)} protected` : ""),
    true,
  );
export const favorite = async (ids: number[], on: boolean) => (noun() === "clip" ? undefined : act(() => api.fav(ids, on)));
