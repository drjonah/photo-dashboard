# Design notes

A dark studio: the photos carry the color, and everything else stays quiet.

## Rules

1. **Photos first.** Rows of photos fill the width of the window. Text and controls appear only where they are needed.
2. **No pop-ups.** A confirmation replaces the button that was pressed, in place. Nothing floats over the photos except the viewer and the actions for what is selected.
3. **Say what will happen, with the number.** "Delete all 12", not "Confirm". Buttons outside Staging say "Stage", because that is all they do. A photo with no other copy is counted on its own, and never folded into a total.
4. **Come back to the same place.** Closing a photo or leaving a page keeps the scroll position, the filters and the last photo.
5. **Everything works from the keyboard**, and staging can be undone.
6. **Plain words.** Sentence case. No instructions for things that explain themselves.

## Window

The sidebar is the only navigation: finding photos on top, cleaning up below, then Drives. Settings is at the bottom. Each page has a title with its count, a search field, one line of filters, and its content.

Drives has storage for each drive, folder rules, and Activity. The order of the drives decides which copy of a duplicate is kept, so they can be dragged into place.

Settings says what each choice changes, and takes effect at once. What the engine needs to know is in [`settings.rs`](../crates/lumen-core/src/settings.rs). What only the window needs is a `Pref` in [`store.ts`](../app/src/store.ts). The rules that keep photos safe are not settings.

A plugged-in iPhone appears under Drives while it is connected. Its photos use the same grid and viewer, but they can't be staged, since Staging is for photos on drives: they are copied, and deleted once a copy was checked. A green check there means that the photo is on a drive.

## Color

The values are at the top of [`styles.css`](../app/src/styles.css). Amber means selected or active. Red means deletion and nothing else. Green means kept.

Type is the system font at 13 px, and page titles are 19 px. Photos are almost square-cornered in the grid, and clearly rounded only as covers.

## Confirming

A confirmation ignores clicks for its first 0.6 seconds, so a double click can't both ask and answer.
