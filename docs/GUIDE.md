# Using Lumen

## Cleaning up

1. **Scan.** Reads the photos and videos in the folders you add. Scanning never changes a file. A later scan reads only what is new or changed.
2. **Review.** Go through Duplicates, Similar, Screenshots, Live photos, Suggested and Everything else, and stage what should go.
   Everything else is split by month, with how many photos are left in each. Photos you can't decide about yet can be put aside: they wait under Decide later, on the same page, and are out of the other lists.
3. **Staging.** Staged photos wait together. Nothing has changed on the drives yet, and any of them can be taken back.
4. **Delete.** One button deletes everything in Staging for good, after saying how many photos exist nowhere else.

The highest drive in the list keeps its copy of a duplicate, unless another copy has more parts, such as the video of a live photo, or is the only one that still shows when the photo was taken.

A photo without a date inside gets a guess: from its file name, else its folder, else the earliest date its copies were last changed. Guesses say "About" or "Sometime in", and the details say what they are based on. Lumen never writes dates into files.

The library shows one of each photo, however many copies there are. Unplugged drives stay in it, with the small pictures that were kept.

## What keeps photos safe

All changes to files on drives are in [`mover.rs`](../crates/lumen-core/src/mover.rs).

- Two files are duplicates only when their whole contents match (SHA-256). Similar photos are never treated as copies.
- Before a duplicate is deleted, it and the copy being kept are both read in full again. A copy on an unplugged drive doesn't count.
- Photos with no other copy are counted apart, and can be left out with one click when the rest is deleted.
- The clip of a live photo is only deleted when its photo is still there, unchanged.
- Protected folders can't be staged. Nothing is ever overwritten.
- A file moves to `To Delete (Photo Cleanup)` on its own drive just before it is deleted, and that is written down first. If a crash or a pulled cable cuts a deletion short, what was left there shows up in Staging and can be put back.
- Every move, restore and deletion is listed under Activity.

## Finding photos

Of similar photos, Lumen picks the one to keep by picture quality, clear faces and sharpness, as measured by macOS 15 or later. Suggested holds photos that look weak or only practical. It never stages anything by itself, and it leaves out favorites, album photos and photos where it sees people. Each suggestion says what it is based on.

**Compare faces** on the Similar page shows everyone's face side by side, a row for each person, and points out closed eyes. It finds faces with the Mac's own face detection and needs no download. Closed eyes don't change which photo is suggested.

Similar also groups videos that are the same recording saved again, such as one sent through a chat app. It compares five frames of videos that are equally long, so a shortened version or another take isn't found.

Live photos lists the clips that belong to photos. Staging a clip removes only the clip, from every copy of that photo, and leaves a normal still photo. A clip and its photo both have to say when they were taken, and it has to be the same moment, because a video from another camera can have the same name.

Search understands file names, folders, cameras, places, dates, what is in the picture, and text in it: `beach`, `tokyo april 2024`, `receipt`. Filters, the map, trips, favorites, albums and On this day use the same index.

Search by description finds `a dog on the beach` by what photos look like. It is off until you turn it on in Settings. It then downloads a 606 MB model from Hugging Face once ([CLIP ViT-B/32 by LAION](https://huggingface.co/laion/CLIP-ViT-B-32-DataComp.XL-s13B-b90K), MIT license) and keeps 300 MB of it. Nothing about your photos is sent. With it on, Suggested also learns from what you keep and delete, once there are at least 200 choices and it has proved right on them. To keep learning from photos that are gone, it keeps a list of 512 numbers for each, never the picture.

People groups photos by face, and you say who it is. Giving two groups the same name joins them. It is off until you turn it on, under People or in Settings, which downloads a 39 MB model once ([SFace from OpenCV](https://huggingface.co/opencv/face_recognition_sface), Apache 2.0 license). A name works in any search, such as `anna beach`. Faces and names stay in the index on this computer. Turning it off forgets all of them. Needs macOS.

The map is drawn on this computer. Its optional street view loads tiles from openfreemap.org, and is off until you turn it on.

## iPhone

A plugged-in iPhone shows up under Drives: look through it, copy photos to a drive or folder, and delete the ones that have a copy. It goes over the cable, without iCloud.

- Deleting over the cable is permanent, so a photo goes only when every part of it has a copy that was just read in full and matched. This includes the clip of a live photo.
- With iCloud Photos on, the iPhone refuses to be cleared over the cable.
- It needs a Mac.

**This was never tried on a real iPhone.** The sample library has a pretend one. To look for a real one, start the app with `LUMEN_PHONE=1`.

## Keyboard shortcuts

| Key | |
| --- | --- |
| `/` | search |
| arrows, `Enter` | move, open |
| `D`, `K` | stage for deletion, keep |
| `L` | decide later |
| `F` | favorite |
| `X`, `⌘A` | select, select all |
| `I` | details, in the viewer |
| `Z`, `⌘Z` | undo the last choice |
| `Esc` | back |
| `⌘,` | settings |
