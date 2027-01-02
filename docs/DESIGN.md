# Lumen — Dark studio

Lumen is a desktop photo library. The window is a dark studio: photos carry the color, chrome stays quiet.

## Window

```
┌────────────┬──────────────────────────────────────────┐
│ Lumen      │  Title                         search    │
│ FIND       │                                          │
│ Library    │  content                                 │
│ Search     │                                          │
│ Events     │                                          │
│ Favorites  │                                          │
│ Albums     │                                          │
│ On this day│                                          │
│ Map        │                                          │
│ CLEAN      │                                          │
│ Duplicates │                                          │
│ Similar    │                                          │
│ Screenshots│                                          │
│ Everything │                                          │
│ To Delete  │                                          │
│ Drives     │                                          │
└────────────┴──────────────────────────────────────────┘
```

- Sidebar is the only primary navigation.
- `#/` and `#/library` open Library.
- Cleanup piles are `#/clean/dup`, `sim`, `shot`, `rest`.
- Search is `#/search?q=`.
- Drives holds add, scan, pause, reorder, and remove.
- Settings holds Vision/places indexing and CLIP opt-in.
- Viewer is a full-window overlay.

## Color

| Token | Value | Use |
| --- | --- | --- |
| `--bg` | `#121212` | window |
| `--bg-sidebar` | `#0e0e0e` | sidebar |
| `--bg-elev` | `#1c1c1c` | cards, fields |
| `--ink` | `#f3f3f3` | text |
| `--mute` | `#9a9a9a` | secondary text |
| `--line` | `#2a2a2a` | hairlines |
| `--accent` | `#F5A524` | selection, primary buttons, keep ring |
| `--danger` | `#e25b4a` | delete, empty |

Type is the system UI font. Body 13px. Page title 22px.

## Interaction

1. Find tiles open the viewer. Clean tiles select. D and K mark the selection.
2. Destructive actions stay confirmed. Empty still asks. Last copies still need the checkbox. Protected folders still cannot be marked.
3. Keyboard: `/` search, Esc closes the viewer, arrows move in the viewer, F favorites.
4. Unplugged drives stay in the library. Opening an original asks you to plug the drive in.
5. Scan and index progress is a 2px amber line under the title row. Errors stay on screen.

## Safety copy

Nothing is deleted until you confirm. Every last copy is protected.
