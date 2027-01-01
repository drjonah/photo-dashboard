import os
import shutil
import tempfile
import time
import unittest
import unicodedata
from pathlib import Path
from unittest import mock

from photocleanup import browse, drives, library, media, search
from photocleanup.server import App
from test_similar import picture


class Mounts(unittest.TestCase):
    def test_missing_volumes_folder_is_empty(self):
        with mock.patch("os.listdir", side_effect=FileNotFoundError("/Volumes")):
            self.assertEqual(drives.mounts(fresh=True), {})

    def test_leftover_mount_folder_is_not_the_drive(self):
        with mock.patch("os.path.isdir", return_value=True), mock.patch("os.path.ismount", return_value=False):
            self.assertFalse(drives.present("/Volumes/QA-Gamma"))
            self.assertFalse(drives.present("/Volumes/QA-Gamma/Photos"))
        folder = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, folder, True)
        self.assertTrue(drives.present(str(folder)))


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.a = self.tmp / "A"
        self.a.mkdir()
        self.app = App(self.tmp / "home")
        self.db = self.app.db

    def add(self, path):
        sid = self.app.add_drive(str(path), path.name)["id"]
        self.app.scan(sid)
        while sid in self.app.scanner.jobs:
            time.sleep(0.01)
        self.assertIsNone(self.app.scanner.last_error.get(sid))
        return sid


class ScreenshotsStayVisible(Base):
    def test_similar_screenshots_remain_in_the_screenshots_pile(self):
        shot = picture(self.a / "Screenshot 2023-11-05.jpg",
                       "color=0xe76f51:s=1170x2532,drawbox=x=80:y=180:w=1010:h=160:c=white:t=fill,"
                       "drawbox=x=80:y=420:w=1010:h=700:c=0x264653:t=fill")
        twin = self.a / "Screenshot 2023-11-05 copy.jpg"
        picture(twin, "color=0xe76f51:s=1170x2532,drawbox=x=80:y=180:w=1010:h=160:c=white:t=fill,"
                "drawbox=x=80:y=420:w=1010:h=700:c=0x264653:t=fill", q=8)
        self.add(self.a)
        a = self.db.one("SELECT * FROM files WHERE name=?", (shot.name,))
        b = self.db.one("SELECT * FROM files WHERE name=?", (twin.name,))
        self.assertEqual((a["shot"], b["shot"]), (1, 1))
        names = {i["name"] for i in library.items(self.db, "shot", {})["items"]}
        self.assertEqual(names, {shot.name, twin.name})
        self.assertGreaterEqual(library.counts(self.db, {})["shot"]["count"], 2)


class SearchNames(Base):
    def test_nfc_query_finds_decomposed_filename(self):
        nfd = unicodedata.normalize("NFD", "café photo.jpg")
        (self.a / nfd).write_bytes(b"not-a-real-jpeg")
        os.utime(self.a / nfd, (1_600_000_000, 1_600_000_000))
        self.add(self.a)
        self.assertEqual(browse.items(self.db, {"q": "café"})["total"], 1)
        self.assertEqual(browse.items(self.db, {"q": unicodedata.normalize("NFD", "café")})["total"], 1)

    def test_drive_name_finds_photos_on_that_drive(self):
        (self.a / "plain.jpg").write_bytes(b"xyz")
        os.utime(self.a / "plain.jpg", (1_600_000_000, 1_600_000_000))
        self.add(self.a)
        found = browse.items(self.db, {"q": "A"})
        self.assertGreaterEqual(found["total"], 1)
        w, args = search.clause("HolidayDisk")
        self.assertIn("sources", w)
        self.assertIn("HolidayDisk", args)


class Folders(Base):
    def test_unreadable_folder_is_named_in_the_tree(self):
        locked = self.a / "Locked"
        locked.mkdir()
        (locked / "x.jpg").write_bytes(b"abc")
        self.add(self.a)
        os.chmod(locked, 0)
        self.addCleanup(os.chmod, locked, 0o755)
        tree = self.app.tree(self.app.sources()[0]["id"], "")
        row = next(f for f in tree["folders"] if f["name"] == "Locked")
        self.assertTrue(row["unread"])
        inside = self.app.tree(self.app.sources()[0]["id"], "Locked")
        self.assertTrue(inside["unread"])
        self.assertEqual(inside["folders"], [])


class Replug(Base):
    def test_failed_unplugged_scan_rescans_when_drive_returns(self):
        (self.a / "x.jpg").write_bytes(b"abc")
        sid = self.add(self.a)
        gone = self.tmp / "gone"
        self.a.rename(gone)
        self.app.scan(sid)
        while sid in self.app.scanner.jobs:
            time.sleep(0.01)
        self.assertEqual(self.app.source(sid)["scan_state"], "failed")
        gone.rename(self.a)
        self.app.scanner.last_error[sid] = "The drive isn't plugged in."
        # Same rule the watcher uses when a drive comes back.
        s = self.app.source(sid)
        self.assertIn(s["scan_state"], ("done", "failed"))
        self.app.scanner.last_error.pop(sid, None)
        self.app.scan(sid)
        while sid in self.app.scanner.jobs:
            time.sleep(0.01)
        self.assertEqual(self.app.source(sid)["scan_state"], "done")
        self.assertIsNone(self.app.scanner.last_error.get(sid))
        self.assertTrue(self.db.one("SELECT 1 FROM files WHERE name='x.jpg'"))

    def test_unplug_while_checking_duplicates_fails_the_scan(self):
        for i in range(12):
            data = b"same-photo-%02d" % i * 20
            (self.a / f"a{i:02d}.jpg").write_bytes(data)
            (self.a / f"b{i:02d}.jpg").write_bytes(data)
        sid = self.app.add_drive(str(self.a), self.a.name)["id"]
        orig = media.full_hash

        def slow(path, check=None):
            time.sleep(0.03)
            if not os.path.exists(path):
                raise OSError("gone")
            return orig(path, check)

        media.full_hash = slow
        self.addCleanup(lambda: setattr(media, "full_hash", orig))
        self.app.scan(sid)
        for _ in range(200):
            st = self.app.scanner.status(sid)
            if st and st["phase"] == "Checking duplicates" and st["done"] >= 1:
                break
            time.sleep(0.01)
        self.a.rename(self.tmp / "gone")
        while sid in self.app.scanner.jobs:
            time.sleep(0.01)
        self.assertEqual(self.app.source(sid)["scan_state"], "failed")
        self.assertIn("unplugged", (self.app.scanner.last_error.get(sid) or "").lower())
        self.assertEqual(self.app.source(sid)["last_errors"], 0)
        self.assertGreaterEqual(self.db.one("SELECT COUNT(*) n FROM files WHERE source=?", (sid,))["n"], 1)

    def test_quick_replug_rescans_even_if_the_watcher_missed_the_unplug(self):
        (self.a / "x.jpg").write_bytes(b"abc")
        sid = self.add(self.a)
        gone = self.tmp / "gone"
        self.a.rename(gone)
        self.app.scan(sid)
        while sid in self.app.scanner.jobs:
            time.sleep(0.01)
        self.assertEqual(self.app.source(sid)["scan_state"], "failed")
        gone.rename(self.a)
        # Watcher still thinks the drive never left.
        self.app.watch_tick({sid})
        while sid in self.app.scanner.jobs:
            time.sleep(0.01)
        self.assertEqual(self.app.source(sid)["scan_state"], "done")
        self.assertIsNone(self.app.scanner.last_error.get(sid))
        self.assertTrue(self.db.one("SELECT 1 FROM files WHERE name='x.jpg'"))


if __name__ == "__main__":
    unittest.main()
