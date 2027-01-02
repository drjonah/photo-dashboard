import { convertFileSrc, invoke } from "@tauri-apps/api/core";

export type Item = {
  id: number;
  name: string;
  kind: string;
  taken?: string | null;
  size?: number;
  fav?: boolean;
  live?: number;
  shot?: number;
  copies?: number;
  is_extra?: number;
  safe_extra?: number;
  keeper?: number | null;
  decision?: string | null;
  protected?: number;
  similar?: number | null;
  offline?: boolean;
  drive?: string;
  path?: string;
  camera?: string | null;
  city?: string | null;
  albums?: string;
  why?: string[];
  duration?: number | null;
  width?: number | null;
  height?: number | null;
  original?: boolean;
  offline_message?: string;
  alike_items?: Item[];
  album_list?: { id: number; name: string }[];
  placeholder?: string | null;
};

export type Drive = {
  id: number;
  name: string;
  items: number;
  connected: boolean;
  path?: string | null;
  writable: boolean;
  last_scan?: string | null;
  scan_state: string;
  error?: string | null;
  unreadable: number;
  total: number;
  used: number;
  kinds?: { dup: number; shot: number; rest: number };
  scan?: { phase: string; done: number; total: number; errors: number } | null;
};

export type State = {
  drives: Drive[];
  piles: Record<string, { count: number; bytes: number }>;
  library: number;
  trash: { count?: number; bytes?: number; items?: Item[] } | Item[] | Record<string, unknown>;
  can_undo: boolean;
  albums: { id: number; name: string; count: number }[];
  favorites: number;
  clip: { enabled: boolean; ready: boolean; download_label: string };
  index: { running: boolean; pending: number; photos: number; vision: number };
  folders: { source: number; dir: string; total: number; clear: number; bytes: number }[];
  sample: boolean;
  rev: number;
};

export const api = {
  state: () => invoke<State>("state"),
  library: (q = "", offset = 0, limit = 120, day?: string) =>
    invoke<{ items: Item[]; total: number }>("library_items", { q, offset, limit, day }),
  timeline: (q = "") => invoke<{ years: any[]; total: number }>("timeline", { q }),
  item: (id: number) => invoke<Item>("item", { id }),
  onThisDay: () => invoke<{ years: { year: string; count: number; items: Item[] }[]; total: number }>("on_this_day", {}),
  pileItems: (pile: string, offset = 0, limit = 120, filter: Record<string, unknown> = {}, sort = "big") =>
    invoke<{ items: Item[]; total: number }>("pile_items", { pile, filter, sort, offset, limit }),
  pileGroups: (pile: string, offset = 0, limit = 40, filter: Record<string, unknown> = {}, sort = "big") =>
    invoke<{ groups: { key: string; items: Item[]; similar?: boolean }[]; total: number }>("pile_groups", {
      pile, filter, sort, offset, limit,
    }),
  search: (q: string, limit = 120) => invoke<{ items: Item[]; total: number; query: string }>("search", { q, limit }),
  events: () => invoke<{ trips: any[]; events: any[] }>("events_list"),
  event: (id: number) => invoke<any>("event_one", { id }),
  albums: () => invoke<{ albums: { id: number; name: string; count: number }[] }>("albums_list"),
  albumItems: (id: number) => invoke<{ items: Item[]; total: number }>("album_items", { id }),
  favorites: () => invoke<{ items: Item[]; total: number }>("favorite_items"),
  review: () => invoke<any>("review"),
  trash: () => invoke<any>("trash"),
  log: () => invoke<any[]>("log"),
  volumes: () => invoke<any[]>("volumes"),
  tree: (source: number, dir = "") => invoke<any>("tree", { source, dir }),
  cameras: (pile: string) => invoke<any[]>("cameras", { pile }),
  points: (pile: string, cell = 1) => invoke<any[]>("points", { pile, filter: {}, cell }),
  folder: (source: number, dir: string) => invoke<any>("folder_detail", { source, dir, limit: 60 }),
  thumb: (id: number, px = 480) => invoke<string | null>("thumb_path", { id, px }),
  original: (id: number) => invoke<{ path?: string; kind?: string; online: boolean; error?: string }>("original_path", { id }),
  decide: (ids: number[], decision: string | null, all_copies = false) =>
    invoke("decide", { ids, decision, allCopies: all_copies }),
  undo: () => invoke("undo"),
  keeper: (id: number, similar = false) => invoke("keeper", { id, similar }),
  markExtras: (keys: string[]) => invoke("mark_extras", { keys }),
  markSimilar: (key: string) => invoke("mark_similar", { key }),
  keepAll: (key: string) => invoke("keep_all", { key }),
  markFolder: (source: number, dir: string) => invoke("mark_folder", { source, dir }),
  addDrive: (path: string, name?: string) => invoke("drives_add", { path, name }),
  removeDrive: (id: number) => invoke("drives_remove", { id }),
  orderDrives: (ids: number[]) => invoke("drives_order", { ids }),
  renameDrive: (id: number, name: string) => invoke("drives_rename", { id, name }),
  pickDrive: () => invoke<{ path: string | null }>("drives_pick"),
  setRule: (source: number, dir: string, rule: string | null) => invoke("set_rule", { source, dir, rule: rule || null }),
  scan: (id: number) => invoke("scan", { id }),
  pause: (id: number) => invoke("pause", { id }),
  move: (expected: number, allow_last = false, allow_shots = false) =>
    invoke("move_marked", { expected, allowLast: allow_last, allowShots: allow_shots }),
  restore: (ids?: number[]) => invoke("restore", { ids }),
  empty: (expected: number, allow_last = false) => invoke("empty_trash", { expected, allowLast: allow_last }),
  reveal: (id: number) => invoke("reveal", { id }),
  copy: (id: number) => invoke("copy_out", { id }),
  indexStart: () => invoke("index_start"),
  clipEnable: () => invoke("clip_enable"),
  clipDisable: () => invoke("clip_disable"),
  fav: (id: number) => invoke("fav", { id, toggle: true }),
  createAlbum: (name: string) => invoke("albums_create", { name }),
  renameAlbum: (id: number, name: string) => invoke("albums_rename", { id, name }),
  deleteAlbum: (id: number) => invoke("albums_delete", { id }),
  addToAlbum: (id: number, ids: number[]) => invoke("albums_add", { id, ids }),
};

const thumbs = new Map<string, string>();

export async function thumbUrl(id: number, px = 480): Promise<string | null> {
  const key = `${id}:${px}`;
  if (thumbs.has(key)) return thumbs.get(key)!;
  const path = await api.thumb(id, px);
  if (!path) return null;
  const url = convertFileSrc(path);
  thumbs.set(key, url);
  return url;
}

export function fileUrl(path: string): string {
  return convertFileSrc(path);
}

export function bytes(n: number | undefined): string {
  const v = n || 0;
  if (v >= 1e9) return `${(v / 1e9).toFixed(1)} GB`;
  if (v >= 1e6) return `${(v / 1e6).toFixed(1)} MB`;
  if (v >= 1e3) return `${(v / 1e3).toFixed(0)} KB`;
  return `${v} B`;
}
