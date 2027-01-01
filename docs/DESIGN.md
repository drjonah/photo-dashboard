# Photo Cleanup — design audit and target

Sample mode on this Mac (`python3 -m photocleanup --sample --no-open`), every main screen, 31 Dec 2026.

The app already does the hard work: scan, piles, last-copy approval, library, search, events, albums, viewer. What feels janky is the chrome around that work. Every page is a stack of the same drive cards, the same indexing panel, and a header that tries to be both a website nav and a toolbar. Photos and Finder stay calm because the window is a frame: sidebar, one toolbar, content. This document is the audit, then the target we will build.

## Audit

### Layout and information architecture

- The header holds the product name, Library, Cleanup, a search field, a live status string, Undo, and To Delete. It wraps on a narrow window. Status disappears below 760px, so scan and index progress vanish on the screens that most need it.
- Library, Cleanup, Events, Favorites, Albums, and On this day are not peers. Find lives under a second tab row (`Timeline / Events / Favorites / Albums / On this day`) that only appears after you have already chosen Library. Cleanup piles are a third tab row. The result is three competing navigations.
- Drive cards and the “Finding photos / Natural-language search” panel sit on Cleanup, Library, Search, Events, and Map. They push the actual photos below the fold. Search for “dog” still opens with two drive cards and a CLIP upsell before the one matching picture.
- Events repeats the drive strip and the Find tab row, then a card grid. Albums, Favorites, History, and To Delete drop the drive strip, so the window jumps when you change section.
- There is no Drives page and no Settings page. Drive order, folder rules, indexing, and the 919 MB CLIP download are mixed into photo pages.
- Default route `#/` is Cleanup. Opening the app feels like a utility, not a photo library.

### Spacing, type, hierarchy

- Type is one family at 16px body, 30px titles, 22px pile tabs, 18px section heads. Pile tabs are as loud as page titles. Counts sit in the tab label, so the eye reads “Duplicates 30” as a heading rather than a filter.
- Spacing is a handful of magic numbers (6, 8, 12, 14, 18, 22, 28). Cards, panels, and the header do not share a rhythm.
- Duplicate and Similar sets are a long vertical list of groups. Each group has a title, two actions, and a row of copies. After a few groups the page is a wall of red “Mark extra” buttons.
- Library year/month/day headings are fine, but the date scrubber is a plain text list, and unloaded days reserve a tall empty block. A full-page capture of the sample library is mostly blank reserved space.
- Event cards are identical bordered tiles. Trip vs event is only a section heading. Cover photos are cropped without a consistent aspect.

### Color, dark mode, contrast

- The UI is light-only. `prefers-color-scheme: dark` is ignored. Viewer is the only dark surface, and it does not match a system dark window.
- Accent blue `#1d55e0` and red `#c8320c` are web-bright. Selected tiles use a double ring (white + blue) that fights the photo.
- Storage bars use four saturated legend colors. Fine for a chart, loud as the first thing on every page.
- Focus is a 3px `#7aa2ff` outline. Visible, but not the Mac focus ring, and it is the same in every context.

### Components and states

- Buttons are 40px, 8px radius, 15px/600. Primary, secondary, and segmented controls all share that box. “On” is a black fill, which reads as a pressed web button, not a Mac selected segment.
- Empty states are a centered `h2` and little else: “Nothing marked”, “Nothing here yet”, “No photos yet”. No next step except on the first-run drive prompt.
- Loading is invisible. The page stays on the previous HTML until `refresh()` finishes, then the whole `#app` is replaced. There is no skeleton, no reserved toolbar, no “Reading…” in the content area.
- Scan errors from the server (`error` on a drive, and `unreadable` / `last_errors`) are not shown. A drive can finish with unread folders and the card still looks healthy.
- Index errors appear only as muted text inside the Finding photos panel.
- Toasts (`#status`) clear after 5s (12s if bad). Easy to miss. Failures should stay until dismissed or until the next action.
- History is an unstyled table. To Delete empty is a heading, a lonely “Nothing marked”, and a History link.

### Motion and refresh

- Almost no motion, which is better than bounce, but page changes are hard cuts because `paint()` replaces `#app` wholesale.
- A 1.5s poll calls `refresh()` whenever drive scan, job, trash, index, or CLIP job JSON changes. That rebuilds the page, drops hover, and can jump layout while a scan or index is running. Video time is restored; scroll and filled library days are not reliably kept.
- Library day blocks set `min-height` from a guessed column count, then collapse when thumbnails arrive. That is layout jank by construction.
- Drag-reorder of drives uses a rotated ghost. Fine, but it lives on pages where reordering is not the task.

### Keyboard and pointer

- Shortcuts exist and are good: `/` search, Cleanup one-at-a-time arrows, grid D/K, viewer F, Esc. They are not discoverable except as `<kbd>` on some buttons.
- Focus restoration after `paint()` is partial (`data-do` only). Sidebar and search need a stable tab order.
- Library tiles: click opens the viewer, a corner checkbox selects, a heart favorites. Three hit targets on a 150px tile. Cleanup tiles: click selects, a hover “View” opens one-at-a-time. The two grids teach opposite click meanings.
- Shift-select works in Cleanup, not in Library. Easy to miss.

### Grids and scale

- Cleanup grid loads 120 items, then “Show more” asks for a larger `limit`. Duplicate groups cap at 200 per request (`min(limit, 200)`), so Show more stops even when more groups exist. Library collections request `limit: 500` once. Search match reasons are computed with a 2,000 cap. A real library will stall or silently truncate.
- There is no virtualization. A large pile would mount every tile.

### Known bugs confirmed

1. `unreadable` is on each drive in `/api/state` and never rendered.
2. Grid “Show more” does not keep going through a large pile: groups stop at 200; collections stop at 500; search why-data stops at 2,000.

## Target

Feel: Apple Photos / Finder. Restrained, fast, content-first. Chrome is gray, type is SF, photos are the color.

### Window

```
┌────────────┬──────────────────────────────────────────┐
│ Photos     │  Title                    search    ⋯    │
│            ├──────────────────────────────────────────┤
│ Library    │  toolbar (filters, view, selection)      │
│ Search     │                                          │
│ Events     │  content                                 │
│ Favorites  │                                          │
│ Albums     │                                          │
│ On this day│                                          │
│            │                                          │
│ CLEAN      │                                          │
│ Duplicates │                                          │
│ Similar    │                                          │
│ Screenshots│                                          │
│ Everything │                                          │
│ To Delete  │                                          │
│            │                                          │
│ Drives     │                                          │
│ History    │                                          │
│ Settings   │                                          │
└────────────┴──────────────────────────────────────────┘
```

- Sidebar is the only primary navigation. Header holds the page title, search, Undo, and a quiet progress line.
- `#/` opens Library. Cleanup piles are `#/clean/dup` (and `sim`, `shot`, `rest`). Old `#/` cleanup links still resolve.
- Search is `#/search?q=` with a results grid and “why it matched” under each tile. The header field always searches.
- Drives is the only place for storage bars, add, reorder, scan, pause, folder rules.
- Settings holds indexing, CLIP opt-in (same 919 MB confirm), and a short safety reminder.
- Viewer stays a full-window overlay. One-at-a-time stays a focused review, with Esc back.

### Find

| Place | Content |
| --- | --- |
| Library | Timeline by year / month / day. Date scrubber on the right. Drive filter chips, not full drive cards. |
| Search | Query, result count, grid, why-matched. Empty: “No photos match.” |
| Events | Trips, then Events. Cards with cover, name, date range, count. |
| Favorites | Grid. Empty: how to favorite (heart or F). |
| Albums | Cards + create. Album page: rename, delete, remove from album. |
| On this day | Years stacked. Empty when this date has no past photos. |
| Viewer | Photo, filmstrip of lookalikes, inspector: date, camera, size, drive, path, albums, Reveal, Copy, Share. Offline: “Plug in \<drive\>”. |

Click a Find tile opens the viewer. Command-click or the checkbox selects. Heart on hover or F.

### Clean

| Place | Content |
| --- | --- |
| Piles | Segmented Copies / Folders / Map / One at a time as the pile allows. Sort and Filters in the toolbar. |
| Duplicates / Similar | Groups of copies. Keep is a ring on the photo, not a blue caption. Mark extras stays explicit. Similar still requires last-copy approval. |
| Screenshots / Everything else | Grid. Click selects. Double-click or Return opens one-at-a-time. |
| One at a time | Large stage, facts, Delete / Skip / Keep. Same keys as today. |
| To Delete | Review classes, last-copy checkboxes, Move. Moved files: Restore, Empty with the same confirm and “include last copies” checkbox. |
| History | Table of moves and deletes. |

Safety stays as README: last-copy approval, Empty confirm, protected folders, no overwrite.

### Design system

**Type** (SF Pro / `-apple-system`):

| Token | Size | Use |
| --- | --- | --- |
| `--text-xs` | 11px | badges, why-matched |
| `--text-sm` | 12px | sidebar section, captions |
| `--text-md` | 13px | toolbar, body |
| `--text-lg` | 15px | tile titles, inspector |
| `--text-xl` | 22px | page title |
| `--text-2xl` | 28px | year in Library |

Weights: 400 body, 500 labels, 600 titles. No 700 except the window title.

**Spacing:** 4, 8, 12, 16, 20, 24, 32. Sidebar 220px. Toolbar 44px. Page padding 20px 24px.

**Color, light**

| Token | Value |
| --- | --- |
| `--bg` | `#f5f5f7` |
| `--bg-sidebar` | `#ececee` |
| `--bg-elev` | `#ffffff` |
| `--ink` | `#1d1d1f` |
| `--mute` | `#6e6e73` |
| `--line` | `#d2d2d7` |
| `--accent` | `#0071e3` |
| `--danger` | `#d70015` |
| `--keep` | `#0071e3` |
| `--fill` | `#e8e8ed` |

**Color, dark** (`prefers-color-scheme: dark`)

| Token | Value |
| --- | --- |
| `--bg` | `#1c1c1e` |
| `--bg-sidebar` | `#161617` |
| `--bg-elev` | `#2c2c2e` |
| `--ink` | `#f5f5f7` |
| `--mute` | `#98989d` |
| `--line` | `#3a3a3c` |
| `--accent` | `#0a84ff` |
| `--danger` | `#ff453a` |
| `--fill` | `#3a3a3c` |

Storage: photos `#64d2ff`, duplicates `#ff9f0a`, screenshots `#30d158`, other `#8e8e93`. Same hues in both schemes, slightly quieter.

**Components**

- Sidebar item: 28px row, 6px radius, selected = fill + accent label.
- Button: 28px, 6px radius, 13px. Primary = accent fill. Danger = danger fill. Quiet = no border.
- Segmented control: 28px, fill track, selected elev background.
- Field: 28px, 6px radius, hairline.
- Tile: square, 2px gap, 4px radius. Selected = 3px accent inset. Offline badge, video duration, Similar badge.
- Toolbar: sticky under the title row, hairline bottom.
- Empty: title, one sentence, one action. Centered in the content pane, not the whole window.
- Banner: scan error, unread folders, offline drive. Stays until the condition clears.
- Progress: 2px bar under the title row while scanning or indexing. No layout shift.

### Interaction rules

1. Content first. Drive management and CLIP live on Drives and Settings.
2. One click meaning per grid. Find: open. Clean: select. Always a visible checkbox or ring.
3. Destructive actions stay confirmed. Empty still asks. Last copies still need the checkbox. Protected folders still cannot be marked.
4. Keyboard: `/` search, Esc clears selection or closes, arrows in viewer and one-at-a-time, D/K in Clean grid, F favorite, Space play.
5. Focus: 2px accent ring, 2px offset. Never remove outlines.
6. Refresh must not jump. Keep scroll. Update progress in place. Do not rebuild filled library days unless the filter changed.
7. Load more by paging (`offset` + `limit`) and infinite scroll. No hard stop at 200, 500, or 2,000. Render in pages; do not mount an unbounded DOM in one shot.
8. Motion: 120ms opacity/background only. No sliding pages. Respect `prefers-reduced-motion`.
9. Errors stay on screen. Unreadable folders: “N folders could not be read” on the drive and in a banner.
10. Light and dark follow the system. No in-app theme toggle unless Settings later needs one.

### Out of scope

No new scan, search, or move behavior. No change to safety checks. Server changes only where the UI cannot page or show an error the API already returns.
