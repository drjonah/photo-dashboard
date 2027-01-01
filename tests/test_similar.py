import os
import subprocess
import unittest
from datetime import datetime
from pathlib import Path

from photocleanup import drives, library, media, mover
from test_app import Base

TRASH = drives.TRASH


def ff(*args):
    subprocess.run(["ffmpeg", "-v", "error", "-y", *map(str, args)], check=True)


def picture(path, src, q=3):
    path.parent.mkdir(parents=True, exist_ok=True)
    ff("-f", "lavfi", "-i", src, "-frames:v", "1", "-q:v", str(q), path)
    os.utime(path, (1_600_000_000, 1_600_000_000))
    return path


class Hashes(unittest.TestCase):
    def setUp(self):
        import shutil
        import tempfile
        self.root = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.root, True)

    def test_resized_and_reencoded_are_close_unrelated_are_not(self):
        a = picture(self.root / "a.jpg",
                    "mandelbrot=s=1600x1200:start_scale=3:end_scale=3:inner=convergence")
        small = self.root / "a_small.jpg"
        ff("-i", a, "-vf", "scale=800:600", "-q:v", "8", small)
        re = self.root / "a_re.jpg"
        ff("-i", a, "-q:v", "16", re)
        b = picture(self.root / "b.jpg",
                    "color=0x2a9d8f:s=1600x1200,drawbox=x=100:y=300:w=500:h=500:c=0xe9c46a:t=fill")
        ha, hs, hr, hb = (media.phash(p) for p in (a, small, re, b))
        self.assertTrue(all((ha, hs, hr, hb)))
        self.assertTrue(media.alike(ha, hs))
        self.assertTrue(media.alike(ha, hr))
        self.assertFalse(media.alike(ha, hb))
        self.assertNotEqual(a.read_bytes(), small.read_bytes())


class Similar(Base):
    def scene(self, path, kind="mandel"):
        src = ("mandelbrot=s=1600x1200:start_scale=3:end_scale=3:inner=convergence" if kind == "mandel"
               else "color=0x2a9d8f:s=1600x1200,drawbox=x=100:y=300:w=500:h=500:c=0xe9c46a:t=fill")
        return picture(path, src)

    def test_similar_but_not_identical_group_together(self):
        a = self.scene(self.a / "orig.jpg")
        ff("-i", a, "-vf", "scale=800:600", "-q:v", "8", self.b / "small.jpg")
        os.utime(self.b / "small.jpg", (1_600_000_000, 1_600_000_000))
        self.scene(self.a / "other.jpg", "box")
        self.add(self.a, self.b)
        orig, small, other = self.row("orig.jpg"), self.row("small.jpg"), self.row("other.jpg")
        self.assertNotEqual(orig["quick"], small["quick"])
        self.assertEqual(orig["copies"], 1)
        self.assertEqual(small["copies"], 1)
        self.assertEqual(orig["is_extra"], 0)
        self.assertIsNotNone(orig["similar"])
        self.assertEqual(orig["similar"], small["similar"])
        self.assertNotEqual(orig["similar"], other["similar"])
        self.assertEqual(library.counts(self.db, {})["sim"]["count"], 2)
        g = library.similar_groups(self.db, {})
        self.assertEqual(g["total"], 1)
        keep = next(i for i in g["groups"][0]["items"] if i["id"] == i["keeper"])
        self.assertEqual(keep["name"], "orig.jpg")  # largest resolution

    def test_unrelated_images_do_not_group(self):
        self.scene(self.a / "a.jpg")
        self.scene(self.b / "b.jpg", "box")
        self.add(self.a, self.b)
        self.assertIsNone(self.row("a.jpg")["similar"])
        self.assertIsNone(self.row("b.jpg")["similar"])
        self.assertEqual(library.counts(self.db, {})["sim"]["count"], 0)

    def test_exact_duplicates_still_need_a_full_match(self):
        data_a = self.scene(self.a / "x.jpg")
        (self.b / "y.jpg").write_bytes(data_a.read_bytes())
        os.utime(self.b / "y.jpg", (1_600_000_000, 1_600_000_000))
        self.add(self.a, self.b)
        x, y = self.row("x.jpg"), self.row("y.jpg")
        self.assertEqual(x["full"], y["full"])
        self.assertEqual((x["copies"], y["copies"]), (2, 2))
        self.assertEqual(x["is_extra"] + y["is_extra"], 1)
        extra = y if y["is_extra"] else x
        self.assertEqual(extra["safe_extra"], 1)
        self.assertEqual(library.counts(self.db, {})["dup"]["count"], 1)
        self.assertEqual(library.counts(self.db, {})["sim"]["count"], 0)
        library.mark_extras(self.db, [extra["full"]])
        self.assertEqual(self.row(extra["name"])["decision"], "delete")
        s = mover.summary(self.db)
        self.assertEqual((s["copy"]["count"], s["last"]["count"]), (1, 0))

    def test_similar_photos_cannot_move_without_approval(self):
        a = self.scene(self.a / "orig.jpg")
        ff("-i", a, "-vf", "scale=640:480", "-q:v", "10", self.b / "small.jpg")
        os.utime(self.b / "small.jpg", (1_600_000_000, 1_600_000_000))
        self.add(self.a, self.b)
        small = self.row("small.jpg")
        self.assertEqual(small["is_extra"], 0)
        self.assertEqual(small["safe_extra"], 0)
        library.decide(self.db, [small["id"]], "delete")
        s = mover.summary(self.db)
        self.assertEqual((s["copy"]["count"], s["last"]["count"]), (0, 1))
        with self.assertRaises(ValueError):
            self.app.mover.move(1, False, False)
        self.assertEqual(self.files(self.b), ["small.jpg"])
        self.app.mover.move(1, True, False)
        self.assertEqual(self.wait().held, [])
        self.assertEqual(self.files(self.b), [f"{TRASH}/small.jpg"])

    def test_user_can_pick_which_similar_photo_to_keep(self):
        a = self.scene(self.a / "orig.jpg")
        ff("-i", a, "-vf", "scale=800:600", "-q:v", "8", self.b / "small.jpg")
        os.utime(self.b / "small.jpg", (1_600_000_000, 1_600_000_000))
        self.add(self.a, self.b)
        g = library.similar_groups(self.db, {})["groups"][0]
        library.set_similar_keep(self.db, self.row("small.jpg")["id"])
        g = library.similar_group(self.db, self.row("small.jpg")["similar"])
        keep = next(i for i in g["items"] if i["id"] == i["keeper"])
        self.assertEqual(keep["name"], "small.jpg")
        n = library.mark_similar_others(self.db, g["key"])
        self.assertEqual(n, 1)
        self.assertEqual(self.row("orig.jpg")["decision"], "delete")
        self.assertIsNone(self.row("small.jpg")["decision"])
        self.assertEqual(mover.summary(self.db)["last"]["count"], 1)


class JpegShots(Base):
    def jpeg(self, path, w, h, exif=False):
        picture(path, f"color=0x3a86ff:s={w}x{h},drawgrid=w={w}:h=80:t=8:c=white@0.7")
        if exif:
            from photocleanup.sample import _exif
            b = path.read_bytes()
            path.write_bytes(b[:2] + _exif("iPhone 13", datetime(2022, 5, 6, 7), 0, 0) + b[2:])
        return path

    def test_jpg_screenshot_is_flagged_camera_jpg_is_not(self):
        self.jpeg(self.a / "IMG_1.JPG", 1170, 2532)
        picture(self.a / "IMG_2.JPG",
                "color=0xe76f51:s=1170x2532,drawbox=x=80:y=200:w=900:h=900:c=0x264653:t=fill")
        from photocleanup.sample import _exif
        b = (self.a / "IMG_2.JPG").read_bytes()
        (self.a / "IMG_2.JPG").write_bytes(b[:2] + _exif("iPhone 13", datetime(2022, 5, 6, 7), 0, 0) + b[2:])
        self.jpeg(self.a / "IMG_3.JPG", 1600, 1200, exif=True)
        picture(self.a / "IMG_4.JPG",
                "mandelbrot=s=1600x1200:start_scale=2:end_scale=2:inner=convergence")
        self.add(self.a)
        self.assertEqual(self.row("IMG_1.JPG")["shot"], 1)
        self.assertEqual(self.row("IMG_2.JPG")["shot"], 0)
        self.assertEqual(self.row("IMG_3.JPG")["shot"], 0)
        self.assertEqual(self.row("IMG_4.JPG")["shot"], 0)
        shots = {i["name"] for i in library.items(self.db, "shot", {})["items"]}
        self.assertIn("IMG_1.JPG", shots)
        self.assertNotIn("IMG_2.JPG", shots)
        self.assertGreaterEqual(library.counts(self.db, {})["shot"]["count"], 1)

    def test_rescan_reclassifies_already_indexed_jpgs(self):
        self.jpeg(self.a / "IMG_1.JPG", 1170, 2532)
        a, = self.add(self.a)
        self.assertEqual(self.row("IMG_1.JPG")["shot"], 1)
        self.db.run("UPDATE files SET shot=0, meta=1")
        self.scan(a)
        self.assertEqual(self.row("IMG_1.JPG")["shot"], 1)
