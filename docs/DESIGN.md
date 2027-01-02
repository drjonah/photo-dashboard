# Design notes

A dark studio: the photos carry the color, and everything else stays quiet.

## Rules

1. **Photos first.** Rows of photos fill the page and scroll on under its one line of controls. An open photo has the whole window, and the controls on top of it fade when the mouse rests.
2. **No pop-ups.** A confirmation replaces the button that was pressed, in place. Nothing floats over the photos except the viewer, and a bar with actions while photos are selected.
3. **Say what will happen, with the number.** "Delete all 12", not "Confirm". Buttons outside Staging say "Stage", because that is all they do. A photo with no other copy is counted on its own, and never folded into a total.
4. **Come back to the same place.** Closing a photo or leaving a page keeps the scroll position, the filters and the last photo.
5. **Everything works from the keyboard**, and staging can be undone.
6. **Plain words.** Sentence case. No instructions for things that explain themselves.

## Window

The sidebar has only the main places: finding photos on top, cleaning up below, then Drives, with Settings at the bottom. Pages that belong together share a place: the map, trips and days out are Places, favorites and On this day are in Albums, and every pile is on Clean up, in the order that clears the most with the least thought. A new pile is a line in [`Cleanup.tsx`](../app/src/pages/Cleanup.tsx), not a place in the sidebar. What is running, and what just happened, shows at the foot of the sidebar.

Each page has one line with its title, count, search field and controls. All filters are behind one button, and the ones in use show as chips that can be taken off.

A photo grows out of its place on the page when it opens and shrinks back into it. This is only for show, in [`flight.ts`](../app/src/flight.ts): nothing waits for it, and it is skipped when macOS is set to reduce motion.

Drives has storage for each drive, folder rules, and Activity. The order of the drives decides which copy of a duplicate is kept, so they can be dragged into place.

Settings says what each choice changes, and takes effect at once. What the engine needs to know is in [`settings.rs`](../crates/lumen-core/src/settings.rs). What only the window needs is a `Pref` in [`store.ts`](../app/src/store.ts). The rules that keep photos safe are not settings.

A plugged-in iPhone appears under Drives while it is connected. Its photos use the same grid and viewer, but they can't be staged, since Staging is for photos on drives: they are copied, and deleted once a copy was checked. A green check there means that the photo is on a drive.

## Color

The values are at the top of [`styles.css`](../app/src/styles.css). Amber means a selected photo, a filter in use, or the main action of a page. The page you are on is gray in the sidebar. Red means deletion and nothing else. Green means kept.

The logo is a ring with a dot, in the sidebar, on the README and on the app icon.

Type is the system font at 13 px, and page titles are 20 px. Photos are almost square-cornered in the grid, and clearly rounded only as covers.

## Confirming

A confirmation ignores clicks for its first 0.6 seconds, so a double click can't both ask and answer.
