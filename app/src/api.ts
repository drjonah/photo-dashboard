// Everything the window can ask the engine.
import { convertFileSrc, invoke } from "@tauri-apps/api/core";

export type Decision = "keep" | "delete" | "later" | null;

export type Filter = {
  q?: string;
  kind?: "photo" | "video" | "live" | "shot";
  camera?: string;
  city?: string;
  from?: string;
  to?: string;
  sources?: number[];
  place?: "yes" | "no";
  /** Like 2024-07, 2024 when only the year is known, or empty for photos without a date. */
  month?: string;
  min_size?: number;
  safe?: boolean;
  fav?: boolean;
  album?: number;
  event?: number;
  person?: number;
  /** Leave screenshots out, unless something is searched for. */
  hide_shots?: boolean;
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

export const VIDEO = 1, LIVE = 2, FAV = 4, SHOT = 8, PROTECTED = 16, MARKED = 32, KEPT = 64, COPIES = 128, ALIKE = 256, PHONE_ONLY = 512, CLIP = 1024;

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
  /** What the date is guessed from, when the photo doesn't say. */
  dated: string | null;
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
  /** It is the clip of a live photo, and not a video of its own. */
  clip: boolean;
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
  /** How many of the people in it have their eyes closed. */
  closed?: number;
};
/** `faces` is how many people can be compared, or null while that isn't known. */
export type Group = { key: string; items: Member[]; similar?: boolean; faces?: number | null };
/** A row for each person, with their face in each photo, or null where it wasn't found. */
export type Closeups = { rows: ({ n: number; closed: boolean } | null)[][]; unread: boolean };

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
export type Pile = "dup" | "sim" | "shot" | "live" | "ideas" | "rest";
export type Album = { id: number; name: string; count: number; covers: number[] };

/** Someone in the photos. Without a name, `maybe` is who it could be. */
/** A face that could be someone. `alike` is how alike the faces are, which is not a chance of being right. */
export type Guess = { face: number; photo: number; count: number; alike: number };
export type Person = { id: number; name: string | null; count: number; face: number; hidden: boolean; maybe: string | null };

export type State = {
  rev: number;
  drives: Drive[];
  piles: Record<Pile | "marked" | "later", Sum>;
  library: number;
  hide_shots: boolean;
  trash: Sum;
  can_undo: boolean;
  albums: Album[];
  favorites: number;
  trips: number;
  people: number;
  analysis_left: number;
  sample: boolean;
};

/** Kept with the library. What only matters to the window is a `Pref` instead. */
export type Settings = { similar: "strict" | "normal" | "loose"; read_on_connect: boolean; library_shots: boolean; previews: number };
export type Settled = { values: Settings; home: string; version: string; space: { small: number; large: number; index: number; models: number; free: number | null } };

export type Job = { label: string; done: number; total: number; bytes: number; read: number };
/** A model that has to be downloaded first, and how much of it is here. */
export type Model = { on: boolean; ready: boolean; working: boolean; got: number; size: number; error: string | null };
/** A phone on the cable. `left` is how many photos still have to be compared with the drives. */
export type Phone = { name: string; locked: boolean; stage: "found" | "reading" | "ready" | "failed"; rev: number; count: number | null; left: number; why: string | null };
export type PhonePlace = "only" | "alike" | "drive" | "checking";
export type PhoneShow = "all" | PhonePlace;
export type PhoneKind = "all" | "photo" | "video";
/** KEPT here means that it is on a drive. */
export type PhoneGrid = Grid & { sizes: number[]; sums: Record<PhonePlace, Sum>; can_delete: boolean; icloud: boolean };
export type PhoneItem = {
  id: number;
  name: string;
  folder: string;
  taken: string | null;
  width: number;
  height: number;
  duration: number;
  size: number;
  video: boolean;
  live: boolean;
  edited: boolean;
  place: PhonePlace;
  parts: { name: string; size: number }[];
  copies: { drive: string; rel: string; connected: boolean }[];
  /** Photos in the library with the same name and moment. */
  alike: number[];
};
export type PhoneResult = { copied?: number; deleted?: number; bytes: number; held: Held[]; held_count: number; ended: string | null; stopped: boolean };

export type Pulse = {
  phone: Phone | null;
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

/** A month of "Everything else". `total` counts what was decided too, `left` and `bytes` only what wasn't. */
export type Month = { month: string; total: number; left: number; bytes: number; later: number; cover: number };
export type Trip = { id: number; kind: "trip" | "event"; name: string; start: string; end: string; place: string | null; country: string | null; cover: number; count: number };
export type FolderMatch = { source: number; dir: string; total: number; clear: number; bytes: number; keeper_source: number; keeper_dir: string; keeper_folders: number };
export type FolderPair = { item: Member; keeper: Member | null; why: "copy" | "only" | "protected" | "kept" };
export type Point = { lat: number; lon: number; n: number; id: number; city: string | null; box: [number, number, number, number] };
/** What is staged: has another copy, exists nowhere else, or waits for a drive. */
export type Staged = Record<"copies" | "last" | "waiting", Sum & { shots: number; clips: number; ids: number[] }> & { need: number[]; left: number[] };
export type Held = { id: number; path: string; why: string };
export type Result = { restored?: number; deleted?: number; bytes?: number; held: Held[]; held_count: number; stopped: boolean };
export type LogRow = { id: number; at: string; action: string; drive: string; path: string; size: number; detail: string };
export type Folder = { name: string; dir: string; rule: "skip" | "protect" | null; from_above: "skip" | "protect" | null; items: number };
export type Volume = { name: string; path: string; total: number; used: number; added: boolean };
export type Facets = { cameras: [string | null, number][]; cities: [string | null, number][]; years: [string | null, number][] };

const call = <T>(cmd: string, args?: Record<string, unknown>) => invoke<T>(cmd, args);

export const api = {
  pulse: () => call<Pulse>("pulse"),
  state: () => call<State>("state"),
  grid: (pile: string, filter: Filter, sort: Sort) => call<Grid>("grid", { pile, filter, sort }),
  /** The largest few of a pile, to show what is in it. */
  peek: (pile: string, filter: Filter, limit: number) => call<Grid>("peek", { pile, filter, limit }),
  looksLike: (pile: string, filter: Filter) => call<Grid>("looks_like", { pile, filter }),
  facets: (pile: string, filter: Filter) => call<Facets>("facets", { pile, filter }),
  months: (filter: Filter) => call<Month[]>("months", { filter }),
  item: (id: number) => call<Item>("item", { id }),
  groups: (similar: boolean, filter: Filter, sort: Sort, offset: number, limit: number) =>
    call<{ total: number; groups: Group[] }>("groups", { similar, filter, sort, offset, limit }),
  closeups: (ids: number[]) => call<Closeups>("closeups", { ids }),
  folders: () => call<FolderMatch[]>("folders"),
  folderDetail: (source: number, dir: string, limit: number) =>
    call<FolderMatch & { pairs: FolderPair[] }>("folder_detail", { source, dir, limit }),
  points: (filter: Filter, cell: number) => call<Point[]>("points", { filter, cell }),
  extent: (filter: Filter) => call<{ total: number; n: number; west: number; south: number; east: number; north: number }>("extent", { filter }),
  staging: () => call<Staged>("staging"),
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
  restore: (ids: number[] | null) => call<Result>("restore", { ids }),
  deleteStaged: (copies: number, last: number | null) => call<Result>("delete_staged", { copies, last }),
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
  settings: () => call<Settled>("settings"),
  changeSettings: (change: Partial<Settings>) => call<void>("change_settings", { change }),
  clearPreviews: () => call<void>("clear_previews"),
  revealHome: () => call<void>("reveal_home"),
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
  possible: (id: number) => call<Guess[]>("people_possible", { id }),
  isPerson: (id: number, face: number) => call<void>("people_yes", { id, face }),
  notFaces: (id: number, faces: number[]) => call<void>("people_no", { id, faces }),
  hidePerson: (id: number, on: boolean) => call<void>("people_hide", { id, on }),
  phoneOpen: () => call<void>("phone_open"),
  phoneGrid: (show: PhoneShow, kind: PhoneKind, sort: Sort) => call<PhoneGrid>("phone_grid", { show, kind, sort }),
  phoneItem: (id: number) => call<PhoneItem>("phone_item", { id }),
  phoneClip: (id: number) => call<string>("phone_clip", { id }),
  /** To a drive, or without one to a folder the person picks. */
  phoneCopy: (ids: number[], source: number | null) => call<PhoneResult | null>("phone_copy", { ids, source }),
  phoneDelete: (ids: number[]) => call<PhoneResult>("phone_delete", { ids, expected: ids.length }),
};

/** A picture of a photo or video: 480 for grids, 2048 to look at, 4096 when zoomed in. */
export const pic = (id: number, px: 480 | 2048 | 4096 = 480) => convertFileSrc(`${id}/${px}`, "lumen");
export const facePic = (face: number) => convertFileSrc(`face/${face}`, "lumen");
/** A face from `closeups`, cut from the whole photo. */
export const closePic = (id: number, n: number) => convertFileSrc(`close/${id}-${n}`, "lumen");
export const fileUrl = (path: string) => convertFileSrc(path);
