// Everything the window can ask the engine.
import { convertFileSrc, invoke } from "@tauri-apps/api/core";

export type Decision = "keep" | "delete" | null;

export type Filter = {
  q?: string;
  kind?: "photo" | "video" | "live" | "shot";
  camera?: string;
  city?: string;
  from?: string;
  to?: string;
  sources?: number[];
  place?: "yes" | "no";
  min_size?: number;
  safe?: boolean;
  fav?: boolean;
  album?: number;
  event?: number;
  person?: number;
  day?: string;
  box?: [number, number, number, number];
};

export type Sort = "new" | "old" | "big";

/** A whole pile at once, as parallel lists. `days` are [date, count, places]. */
export type Grid = {
  ids: number[];
  src: number[];
  ratio: number[];
  flags: number[];
  color: string[];
  secs: Record<string, number>;
  days: [string, number, string][];
  bytes: number;
};

export const VIDEO = 1, LIVE = 2, FAV = 4, SHOT = 8, PROTECTED = 16, MARKED = 32, KEPT = 64, COPIES = 128, ALIKE = 256;

export type Item = {
  id: number;
  source: number;
  drive: string;
  connected: boolean;
  original: boolean;
  state: "ok" | "trashed";
  name: string;
  rel: string;
  dir: string;
  kind: "photo" | "video";
  taken: string | null;
  width: number | null;
  height: number | null;
  duration: number | null;
  size: number;
  camera: string | null;
  lat: number | null;
  lon: number | null;
  city: string | null;
  region: string | null;
  country: string | null;
  live: number;
  edited: number;
  shot: number;
  copies: number;
  is_extra: number;
  protected: number;
  decision: Decision;
  placeholder: string | null;
  fav: boolean;
  album_list: { id: number; name: string }[];
  labels: string[];
  text: string;
  /** The faces in it, from left to right. */
  people: { face: number; person: number | null; name: string | null }[];
  /** Why it is suggested for deletion, when it is. */
  why: string | null;
  parts: { id: number; name: string; kind: string; size: number }[];
  copies_list: { id: number; drive: string; rel: string; connected: boolean; decision: Decision; protected: number }[];
  alike_items?: number[];
};

/** A photo inside a group of copies or lookalikes. */
export type Member = Omit<Item, "drive" | "connected" | "original" | "state" | "album_list" | "labels" | "text" | "people" | "why" | "parts" | "copies_list" | "alike_items"> & {
  keeper: number;
  /** Why it is the one to keep, or what it does worse. */
  reason?: string | null;
};
export type Group = { key: string; items: Member[]; similar?: boolean };

export type Drive = {
  id: number;
  name: string;
  items: number;
  connected: boolean;
  writable: boolean;
  whole: boolean;
  internal: boolean;
  path: string | null;
  kinds: { dup: number; shot: number; rest: number };
  last_scan: string | null;
  scan_state: "new" | "scanning" | "paused" | "done" | "failed";
  error: string | null;
  unreadable: number;
  total: number;
  used: number;
};

export type Sum = { count: number; bytes: number };
export type Pile = "dup" | "sim" | "shot" | "ideas" | "rest";
export type Album = { id: number; name: string; count: number; covers: number[] };

/** Someone in the photos. Without a name, `maybe` is who it could be. */
export type Person = { id: number; name: string | null; count: number; face: number; hidden: boolean; maybe: string | null };

export type State = {
  rev: number;
  drives: Drive[];
  piles: Record<Pile | "marked", Sum>;
  library: number;
  trash: Sum;
  can_undo: boolean;
  albums: Album[];
  favorites: number;
  trips: number;
  people: number;
  analysis_left: number;
  sample: boolean;
};

export type Job = { label: string; done: number; total: number; bytes: number; read: number };
/** A model that has to be downloaded first, and how much of it is here. */
export type Model = { on: boolean; ready: boolean; working: boolean; got: number; size: number; error: string | null };
export type Pulse = {
  rev: number;
  scan: { drive: number; stopping: boolean; status: { phase: string; done: number; total: number; errors: number } | null } | null;
  queue: number[];
  job: Job | null;
  index: { running: boolean; paused: boolean; done: number; total: number };
  /** For searching by what photos look like. */
  meaning: Model;
  /** For telling people apart. */
  people: Model;
};

export type Trip = { id: number; kind: "trip" | "event"; name: string; start: string; end: string; place: string | null; country: string | null; cover: number; count: number };
export type FolderMatch = { source: number; dir: string; total: number; clear: number; bytes: number; keeper_source: number; keeper_dir: string; keeper_folders: number };
export type FolderPair = { item: Member; keeper: Member | null; why: "copy" | "only" | "protected" | "kept" };
export type Point = { lat: number; lon: number; n: number; id: number; city: string | null; box: [number, number, number, number] };
export type Review = Record<"copy" | "last" | "last_shot" | "waiting", Sum & { ids: number[] }> & { need: number[] };
export type Trash = Record<"all" | "copies" | "last" | "waiting", Sum> & { last_ids: number[] };
export type Held = { id: number; path: string; why: string };
export type Result = { moved?: number; restored?: number; deleted?: number; bytes?: number; held: Held[]; held_count: number; stopped: boolean };
export type LogRow = { id: number; at: string; action: string; drive: string; path: string; size: number; detail: string };
export type Folder = { name: string; dir: string; rule: "skip" | "protect" | null; from_above: "skip" | "protect" | null; items: number };
export type Volume = { name: string; path: string; total: number; used: number; added: boolean };
export type Facets = { cameras: [string | null, number][]; cities: [string | null, number][]; years: [string | null, number][] };

const call = <T>(cmd: string, args?: Record<string, unknown>) => invoke<T>(cmd, args);

export const api = {
  pulse: () => call<Pulse>("pulse"),
  state: () => call<State>("state"),
  grid: (pile: string, filter: Filter, sort: Sort) => call<Grid>("grid", { pile, filter, sort }),
  looksLike: (pile: string, filter: Filter) => call<Grid>("looks_like", { pile, filter }),
  facets: (pile: string, filter: Filter) => call<Facets>("facets", { pile, filter }),
  item: (id: number) => call<Item>("item", { id }),
  groups: (similar: boolean, filter: Filter, sort: Sort, offset: number, limit: number) =>
    call<{ total: number; groups: Group[] }>("groups", { similar, filter, sort, offset, limit }),
  folders: () => call<FolderMatch[]>("folders"),
  folderDetail: (source: number, dir: string, limit: number) =>
    call<FolderMatch & { pairs: FolderPair[] }>("folder_detail", { source, dir, limit }),
  points: (filter: Filter, cell: number) => call<Point[]>("points", { filter, cell }),
  extent: (filter: Filter) => call<{ total: number; n: number; west: number; south: number; east: number; north: number }>("extent", { filter }),
  review: () => call<Review>("review"),
  trash: () => call<Trash>("trash"),
  log: () => call<LogRow[]>("log"),
  trips: () => call<Trip[]>("trips"),
  original: (id: number) => call<{ path: string; kind: string }>("original", { id }),
  decide: (ids: number[], decision: Decision, allCopies = false) => call<number>("decide", { ids, decision, allCopies }),
  undo: () => call<number>("undo"),
  markExtras: (keys: string[]) => call<number>("mark_extras", { keys }),
  /** The one to keep of a group of copies or lookalikes. */
  keeper: (id: number, similar: boolean) => call<void>("keeper", { id, similar }),
  markSimilar: (key: string) => call<number>("mark_similar", { key }),
  keepAll: (key: string) => call<number>("keep_all", { key }),
  markFolder: (source: number, dir: string) => call<number>("mark_folder", { source, dir }),
  move: (expected: number, allowLast: boolean, allowShots: boolean) => call<Result>("move_marked", { expected, allowLast, allowShots }),
  restore: (ids: number[] | null) => call<Result>("restore", { ids }),
  empty: (copies: number, last: number | null) => call<Result>("empty_trash", { copies, last }),
  stopJob: () => call<void>("stop_job"),
  reveal: (id: number) => call<void>("reveal", { id }),
  copyOut: (ids: number[]) => call<{ copied: number; folder: string } | null>("copy_out", { ids }),
  volumes: () => call<Volume[]>("volumes"),
  tree: (source: number, dir: string) => call<{ dir: string; folders: Folder[]; connected: boolean; unread: boolean }>("tree", { source, dir }),
  addDrive: (path: string | null) => call<{ id: number } | null>("drives_add", { path }),
  removeDrive: (id: number) => call<void>("drives_remove", { id }),
  orderDrives: (ids: number[]) => call<void>("drives_order", { ids }),
  renameDrive: (id: number, name: string) => call<void>("drives_rename", { id, name }),
  setRule: (source: number, dir: string, rule: string | null) => call<{ rescan: boolean }>("set_rule", { source, dir, rule }),
  scan: (id: number) => call<void>("scan", { id }),
  pause: (id: number) => call<void>("pause", { id }),
  pauseIndex: (on: boolean) => call<void>("index_pause", { on }),
  useMeaning: (on: boolean) => call<void>("use_meaning", { on }),
  fav: (ids: number[], on: boolean) => call<void>("fav", { ids, on }),
  createAlbum: (name: string, ids: number[]) => call<{ id: number; name: string }>("albums_create", { name, ids }),
  renameAlbum: (id: number, name: string) => call<void>("albums_rename", { id, name }),
  deleteAlbum: (id: number) => call<void>("albums_delete", { id }),
  addToAlbum: (id: number, ids: number[]) => call<void>("albums_add", { id, ids }),
  removeFromAlbum: (id: number, ids: number[]) => call<void>("albums_remove", { id, ids }),
  usePeople: (on: boolean) => call<void>("use_people", { on }),
  people: () => call<Person[]>("people_list"),
  /** Returns who it is now, which is someone else when the name was taken. */
  namePerson: (id: number, name: string) => call<number>("people_name", { id, name }),
  nameFace: (face: number, name: string) => call<number>("people_name_face", { face, name }),
  notPerson: (id: number, ids: number[]) => call<void>("people_not", { id, ids }),
  hidePerson: (id: number, on: boolean) => call<void>("people_hide", { id, on }),
};

/** A picture of a photo or video: 480 for grids, 2048 to look at, 4096 when zoomed in. */
export const pic = (id: number, px: 480 | 2048 | 4096 = 480) => convertFileSrc(`${id}/${px}`, "lumen");
export const facePic = (face: number) => convertFileSrc(`face/${face}`, "lumen");
export const fileUrl = (path: string) => convertFileSrc(path);
