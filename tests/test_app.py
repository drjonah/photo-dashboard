import os
import shutil
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

from photocleanup import drives, library, mover
from photocleanup.server import App

TRASH = drives.TRASH


class Base(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.a, self.b = self.tmp / "A", self.tmp / "B"
        self.a.mkdir()
        self.b.mkdir()
        self.app = App(self.tmp / "home")
        self.db = self.app.db

    def put(self, path, data, when=1_600_000_000):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        os.utime(path, (when, when))
        return path

    def add(self, *paths):
        ids = [self.app.add_drive(str(p))["id"] for p in paths]
        for i in ids:
            self.scan(i)
        return ids

    def scan(self, sid):
        self.app.scan(sid)
        while sid in self.app.scanner.jobs:
            time.sleep(0.01)
        self.assertIsNone(self.app.scanner.last_error.get(sid))

    def wait(self):
        while self.app.mover.busy():
            time.sleep(0.01)
        return self.app.mover.job

    def row(self, name, source=None):
        r = self.db.all("SELECT * FROM files WHERE name=?" + (f" AND source={source}" if source else ""), (name,))
        self.assertEqual(len(r), 1, name)
        return r[0]

    def files(self, root):
        return sorted(str(p.relative_to(root)) for p in root.rglob("*") if p.is_file())


class Duplicates(Base):
    def test_highest_drive_keeps_and_order_changes_it(self):
        self.put(self.a / "x.jpg", b"same" * 9)
        self.put(self.b / "y.jpg", b"same" * 9)
        a, b = self.add(self.a, self.b)
        self.assertEqual(self.row("y.jpg")["is_extra"], 1)
        self.app.reorder([b, a])
        self.assertEqual((self.row("x.jpg")["is_extra"], self.row("y.jpg")["is_extra"]), (1, 0))

    def test_same_quick_hash_but_different_middle_is_not_a_duplicate(self):
        big = bytearray(600_000)
        self.put(self.a / "x.jpg", bytes(big))
        big[150_000] = 1
        self.put(self.b / "y.jpg", bytes(big))
        self.add(self.a, self.b)
        x, y = self.row("x.jpg"), self.row("y.jpg")
        self.assertEqual(x["quick"], y["quick"])
        self.assertEqual((x["copies"], y["copies"]), (1, 1))

    def test_overlapping_folders_are_refused(self):
        self.put(self.a / "sub/x.jpg", b"1")
        self.add(self.a)
        for p in (self.a / "sub", self.a, self.tmp):
            with self.assertRaises(ValueError):
                self.app.add_drive(str(p))

    def test_live_photo_copy_with_extra_video_is_not_safe_to_clear(self):
        self.put(self.a / "IMG_1.HEIC", b"still")
        self.put(self.b / "IMG_1.HEIC", b"still")
        subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "testsrc=s=64x64:d=2", self.b / "IMG_1.MOV"], check=True)
        a, b = self.add(self.a, self.b)
        self.assertEqual(self.row("IMG_1.HEIC", b)["live"], 1)
        self.assertEqual(self.row("IMG_1.HEIC", a)["keeper"], self.row("IMG_1.HEIC", b)["id"])
        library.mark_extras(self.db, [self.row("IMG_1.HEIC", a)["full"]])
        self.assertEqual(self.row("IMG_1.HEIC", a)["decision"], "delete")
        self.assertIsNone(self.row("IMG_1.HEIC", b)["decision"])

    def test_skipped_and_protected_folders(self):
        self.put(self.a / "x.jpg", b"p")
        self.put(self.b / "safe/y.jpg", b"p")
        self.put(self.b / "junk/z.jpg", b"q")
        a, b = self.add(self.a, self.b)
        library.decide(self.db, [self.row("y.jpg")["id"]], "delete")
        self.app.set_rule(b, "safe", "protect")
        self.app.set_rule(b, "junk", "skip")
        self.assertIsNone(self.row("y.jpg")["decision"])
        self.assertEqual(library.decide(self.db, [self.row("y.jpg")["id"]], "delete"), 0)
        self.scan(b)
        self.assertFalse(self.db.all("SELECT 1 FROM files WHERE name='z.jpg'"))

    def test_undo_restores_a_whole_batch(self):
        for i in range(5):
            self.put(self.a / f"{i}.jpg", bytes([i]) * 9)
        self.add(self.a)
        ids = [r["id"] for r in self.db.all("SELECT id FROM files")]
        self.assertEqual(library.decide(self.db, ids, "delete"), 5)
        self.assertEqual(library.undo(self.db), 5)
        self.assertFalse(self.db.all("SELECT 1 FROM files WHERE decision IS NOT NULL"))


class Scanning(Base):
    def test_rescan_reads_only_changes_and_resets_changed_decisions(self):
        self.put(self.a / "x.jpg", b"1")
        self.put(self.a / "y.jpg", b"2")
        a, = self.add(self.a)
        library.decide(self.db, [self.row("x.jpg")["id"], self.row("y.jpg")["id"]], "delete")
        self.put(self.a / "x.jpg", b"changed", 1_700_000_000)
        (self.a / "y.jpg").rename(self.a / "z.jpg")
        self.scan(a)
        self.assertIsNone(self.row("x.jpg")["decision"])
        self.assertEqual([r["name"] for r in self.db.all("SELECT name FROM files ORDER BY name")], ["x.jpg", "z.jpg"])

    def test_missing_drive_keeps_its_index(self):
        self.put(self.a / "x.jpg", b"1")
        a, = self.add(self.a)
        self.a.rename(self.tmp / "gone")
        self.app.scan(a)
        while a in self.app.scanner.jobs:
            time.sleep(0.01)
        self.assertIn("plugged in", self.app.scanner.last_error[a])
        self.row("x.jpg")

    def test_unreadable_folder_is_not_forgotten(self):
        self.put(self.a / "sub/x.jpg", b"1")
        a, = self.add(self.a)
        os.chmod(self.a / "sub", 0)
        self.addCleanup(os.chmod, self.a / "sub", 0o755)
        self.scan(a)
        self.row("x.jpg")

    def test_photos_library_links_and_hidden_files_are_ignored(self):
        self.put(self.a / "My.photoslibrary/originals/x.jpg", b"1")
        self.put(self.a / "._y.jpg", b"1")
        self.put(self.tmp / "outside/z.jpg", b"1")
        (self.a / "link").symlink_to(self.tmp / "outside")
        self.add(self.a)
        self.assertFalse(self.db.all("SELECT * FROM files"))


class Details(Base):
    def test_camera_and_place_are_read_and_filled_in_later(self):
        from datetime import datetime
        from photocleanup.sample import _exif
        jpg = b"\xff\xd8" + _exif("iPhone 13", datetime(2022, 5, 6, 7), -33.8568, 151.2153) + b"\xff\xd9"
        self.put(self.a / "x.jpg", jpg)
        self.put(self.a / "y.jpg", b"no details")
        a, = self.add(self.a)
        r = self.row("x.jpg")
        self.assertEqual((r["camera"], r["taken"]), ("iPhone 13", "2022-05-06T07:00:00"))
        self.assertAlmostEqual(r["lat"], -33.8568, 4)
        self.assertAlmostEqual(r["lon"], 151.2153, 4)
        library.decide(self.db, [r["id"]], "delete")
        self.db.run("UPDATE files SET camera=NULL, lat=NULL, lon=NULL, meta=0")  # as an older version left it
        self.scan(a)
        r = self.row("x.jpg")
        self.assertEqual((r["camera"], r["decision"]), ("iPhone 13", "delete"))
        library.undo(self.db)
        inside = {"box": [151, -34, 152, -33]}
        self.assertEqual(library.items(self.db, "rest", inside)["total"], 1)
        self.assertEqual(library.items(self.db, "rest", {"camera": "-"})["total"], 1)
        self.assertEqual(library.points(self.db, "rest", {}, 1)[0]["n"], 1)


class Moving(Base):
    def pair(self):
        self.put(self.a / "keep/x.jpg", b"same" * 50)
        self.put(self.b / "dump/x.jpg", b"same" * 50)
        self.sa, self.sb = self.add(self.a, self.b)
        library.mark_extras(self.db, [self.row("x.jpg", self.sa)["full"]])

    def test_move_restore_move_empty(self):
        self.pair()
        self.app.mover.move(1, False, False)
        self.assertEqual(self.wait().held, [])
        self.assertEqual(self.files(self.b), [f"{TRASH}/dump/x.jpg"])
        self.app.mover.restore()
        self.wait()
        self.assertEqual(self.files(self.b), ["dump/x.jpg"])
        library.decide(self.db, [self.row("x.jpg", self.sb)["id"]], "delete")
        self.app.mover.move(1, False, False)
        self.wait()
        self.app.mover.empty(1, False)
        self.assertEqual(self.wait().held, [])
        self.assertEqual((self.files(self.a), self.files(self.b)), (["keep/x.jpg"], []))
        self.assertEqual(self.app.mover.trash()["count"], 0)

    def test_kept_copy_changed_same_size_and_date_blocks_move(self):
        self.pair()
        self.put(self.a / "keep/x.jpg", b"rot!" * 50)  # silent corruption
        self.app.mover.move(1, False, False)
        self.assertEqual(len(self.wait().held), 1)
        self.assertEqual(self.files(self.b), ["dump/x.jpg"])

    def test_kept_copy_deleted_behind_our_back_blocks_move(self):
        self.pair()
        (self.a / "keep/x.jpg").unlink()
        self.app.mover.move(1, False, False)
        self.assertEqual(len(self.wait().held), 1)
        self.assertEqual(self.files(self.b), ["dump/x.jpg"])

    def test_hard_link_is_not_another_copy(self):
        self.put(self.a / "x.jpg", b"one")
        os.link(self.a / "x.jpg", self.a / "zz.jpg")
        self.add(self.a)
        library.mark_extras(self.db, [self.row("x.jpg")["full"]])
        self.app.mover.move(1, False, False)
        self.assertEqual(len(self.wait().held), 1)

    def test_marking_every_copy_needs_separate_approval(self):
        self.pair()
        library.decide(self.db, [self.row("x.jpg", self.sa)["id"]], "delete", all_copies=True)
        s = mover.summary(self.db)
        self.assertEqual((s["copy"]["count"], s["last"]["count"]), (0, 2))
        with self.assertRaises(ValueError):
            self.app.mover.move(2, False, False)
        self.assertEqual(len(self.files(self.a) + self.files(self.b)), 2)

    def test_unplugged_keeper_waits(self):
        self.pair()
        self.a.rename(self.tmp / "gone")
        self.assertEqual(mover.summary(self.db)["waiting"]["count"], 1)
        with self.assertRaises(ValueError):
            self.app.mover.move(0, False, False)

    def test_empty_holds_files_whose_copy_is_gone(self):
        self.pair()
        self.app.mover.move(1, False, False)
        self.wait()
        (self.a / "keep/x.jpg").unlink()
        self.assertEqual(self.app.mover.trash()["last"], 1)
        with self.assertRaises(ValueError):
            self.app.mover.empty(1, False)
        self.assertEqual(self.files(self.b), [f"{TRASH}/dump/x.jpg"])

    def test_nothing_is_overwritten(self):
        self.pair()
        self.put(self.b / TRASH / "dump/x.jpg", b"older")
        self.app.mover.move(1, False, False)
        self.wait()
        self.assertEqual(self.files(self.b), [f"{TRASH}/dump/x (2).jpg", f"{TRASH}/dump/x.jpg"])
        self.put(self.b / "dump/x.jpg", b"new file")
        self.app.mover.restore()
        self.assertEqual(len(self.wait().held), 1)
        self.assertEqual((self.b / "dump/x.jpg").read_bytes(), b"new file")

    def test_interrupted_move_is_recovered(self):
        self.pair()
        f = self.row("x.jpg", self.sb)
        self.db.run("INSERT INTO trash(file,item,source,rel,trash_rel,size,full,reason,status,at) "
                    "VALUES(?,?,?,?,?,?,?,'copy','moving','')",
                    (f["id"], f["id"], self.sb, "dump/x.jpg", f"{TRASH}/dump/x.jpg", f["size"], f["full"]))
        (self.b / TRASH / "dump").mkdir(parents=True)
        (self.b / "dump/x.jpg").rename(self.b / TRASH / "dump/x.jpg")
        self.app.mover.recover()
        self.assertEqual(self.app.mover.trash()["count"], 1)
        self.assertEqual(self.row("x.jpg", self.sb)["state"], "trashed")

    def test_live_photo_moves_together(self):
        for d in (self.a, self.b):
            self.put(d / "IMG_1.HEIC", b"still")
        subprocess.run(["ffmpeg", "-v", "error", "-f", "lavfi", "-i", "testsrc=s=64x64:d=2", self.a / "IMG_1.MOV"], check=True)
        shutil.copy2(self.a / "IMG_1.MOV", self.b)
        a, b = self.add(self.a, self.b)
        library.mark_extras(self.db, [self.row("IMG_1.HEIC", a)["full"]])
        self.app.mover.move(1, False, False)
        self.assertEqual(self.wait().held, [])
        self.assertEqual(self.files(self.b), [f"{TRASH}/IMG_1.HEIC", f"{TRASH}/IMG_1.MOV"])
        self.assertEqual(len(self.files(self.a)), 2)


if __name__ == "__main__":
    unittest.main()
