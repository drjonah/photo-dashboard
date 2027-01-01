import json
import os
import shutil
import subprocess
import tempfile
import time
import unittest
from pathlib import Path
from unittest import mock

from photocleanup import browse, clipsearch, indexer, places, search, smartsearch, vision
from photocleanup.server import App

ROOT = Path(__file__).resolve().parent.parent
MEDIA = ROOT / "photocleanup" / "sample_media"


class Places(unittest.TestCase):
    def test_san_diego_and_japan(self):
        sd = places.lookup(32.7157, -117.1647)
        self.assertEqual(sd["city"], "San Diego")
        self.assertEqual(sd["region"], "California")
        self.assertEqual(sd["country"], "United States")
        tokyo = places.lookup(35.6895, 139.69171)
        self.assertEqual(tokyo["city"], "Tokyo")
        self.assertEqual(tokyo["country"], "Japan")
        shibuya = places.lookup(35.6595, 139.7005)
        self.assertEqual(shibuya["country"], "Japan")
        self.assertEqual(shibuya["city"], "Tokyo")
        self.assertEqual(places.lookup(37.8021, -122.4488)["city"], "San Francisco")
        self.assertEqual(places.lookup(48.8606, 2.3376)["city"], "Paris")
        paris = places.lookup(48.8606, 2.3376)
        self.assertEqual(paris["city"], "Paris")
        self.assertEqual(paris["country"], "France")

    def test_missing_or_ocean_is_empty(self):
        self.assertIsNone(places.lookup(None, None))
        self.assertIsNone(places.lookup(0.0, -160.0))


class SmartIndex(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp()).resolve()
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.app = App(self.tmp / "home")
        self.db = self.app.db
        self.drive = self.tmp / "Drive"
        self.drive.mkdir()

    def add_photo(self, name, data=b"not-a-real-jpeg"):
        path = self.drive / name
        path.write_bytes(data)
        os.utime(path, (1_600_000_000, 1_600_000_000))
        return path

    def scan(self):
        sid = self.app.add_drive(str(self.drive))["id"]
        self.app.scan(sid)
        while sid in self.app.scanner.jobs:
            time.sleep(0.01)
        self.assertIsNone(self.app.scanner.last_error.get(sid))
        return sid

    def test_labels_ocr_fts_and_search_merge(self):
        self.add_photo("ticket.jpg")
        self.add_photo("dog.jpg")
        self.scan()
        ticket = self.db.one("SELECT * FROM files WHERE name='ticket.jpg'")
        dog = self.db.one("SELECT * FROM files WHERE name='dog.jpg'")
        self.db.run("UPDATE files SET camera=?, lat=?, lon=?, taken=? WHERE id=?",
                    ("iPhone 13 Pro", 32.7157, -117.1647, "2024-05-24T08:15:00", ticket["id"]))
        with self.db:
            self.db.con.execute(
                "INSERT INTO vision(file,quick,labels,ocr,at) VALUES(?,?,?,?,?)",
                (ticket["id"], ticket["quick"], json.dumps([{"name": "document", "confidence": 0.9}]),
                 "BOARDING PASS SAN DIEGO", "now"))
            self.db.con.execute(
                "INSERT INTO vision(file,quick,labels,ocr,at) VALUES(?,?,?,?,?)",
                (dog["id"], dog["quick"], json.dumps([{"name": "dog", "confidence": 0.92}]),
                 "", "now"))
            self.db.con.execute(
                "INSERT INTO places(file,city,region,country,cc) VALUES(?,?,?,?,?)",
                (ticket["id"], "San Diego", "California", "United States", "US"))
        self.db.run("UPDATE files SET city=?, region=?, country=?, labels=?, ocr=? WHERE id=?",
                    ("San Diego", "California", "United States", "document",
                     "BOARDING PASS SAN DIEGO", ticket["id"]))
        self.db.run("UPDATE files SET labels=?, ocr=? WHERE id=?", ("dog", "", dog["id"]))
        indexer.refresh_fts(self.db, ticket["id"])
        indexer.refresh_fts(self.db, dog["id"])

        text = smartsearch.search(self.db, "boarding pass")
        self.assertEqual(text["items"][0]["name"], "ticket.jpg")
        self.assertTrue(any(w.startswith("text:") for w in text["items"][0]["why"]))

        labels = smartsearch.search(self.db, "dog")
        self.assertEqual(labels["items"][0]["name"], "dog.jpg")
        self.assertTrue(any("label: dog" in w for w in labels["items"][0]["why"]))

        city = smartsearch.search(self.db, "San Diego")
        self.assertTrue(any(i["name"] == "ticket.jpg" for i in city["items"]))
        self.assertTrue(any(w.startswith("place:") for i in city["items"] for w in i["why"]))

        country = smartsearch.search(self.db, "Japan")
        self.assertEqual(country["total"], 0)

        name = smartsearch.search(self.db, "ticket")
        self.assertTrue(any(w.startswith("filename:") for w in name["items"][0]["why"]))

        fts = self.db.all("SELECT rowid FROM smart_fts WHERE smart_fts MATCH ?", ('"boarding"',))
        self.assertEqual([r["rowid"] for r in fts], [ticket["id"]])

        lib_text = browse.items(self.db, {"q": "boarding pass"})
        self.assertEqual(lib_text["items"][0]["name"], "ticket.jpg")
        lib_city = browse.items(self.db, {"q": "San Diego"})
        self.assertTrue(any(i["name"] == "ticket.jpg" for i in lib_city["items"]))
        w, _a = search.clause("retriever")
        self.assertIn("labels", w)

    def test_clip_path_is_mocked_and_ranked(self):
        self.add_photo("a.jpg")
        self.add_photo("b.jpg")
        self.scan()
        a = self.db.one("SELECT * FROM files WHERE name='a.jpg'")
        b = self.db.one("SELECT * FROM files WHERE name='b.jpg'")
        self.db.run("INSERT INTO clip(file,quick,dim,embedding) VALUES(?,?,?,?)",
                    (a["id"], a["quick"], 2, clipsearch.pack([1.0, 0.0])))
        self.db.run("INSERT INTO clip(file,quick,dim,embedding) VALUES(?,?,?,?)",
                    (b["id"], b["quick"], 2, clipsearch.pack([0.0, 1.0])))
        with mock.patch.object(clipsearch, "ready", return_value=True), \
             mock.patch.object(clipsearch, "embed_text", return_value=[0.9, 0.1]):
            r = smartsearch.search(self.db, "kid on a beach at sunset", clip_on=True)
        self.assertEqual(r["items"][0]["name"], "a.jpg")
        self.assertTrue(any(w.startswith("looks like") for w in r["items"][0]["why"]))
        with mock.patch.object(clipsearch, "ready", return_value=True), \
             mock.patch.object(clipsearch, "embed_text", return_value=[0.9, 0.1]):
            off = smartsearch.search(self.db, "kid on a beach at sunset", clip_on=False)
        self.assertFalse(any(any(w.startswith("looks like") for w in i["why"]) for i in off["items"]))
        with mock.patch.object(clipsearch, "ready", return_value=True), \
             mock.patch.object(clipsearch, "embed_text", return_value=[0.9, 0.1]):
            as_text = smartsearch.search(self.db, "kid on a beach at sunset", "200", clip_on=True)
        self.assertEqual(as_text["items"][0]["name"], "a.jpg")
        self.assertNotIn("clip_error", as_text)
        self.db.set_setting("clip_enabled", "1")
        with mock.patch.object(clipsearch, "ready", return_value=True), \
             mock.patch.object(clipsearch, "embed_text", return_value=[0.9, 0.1]):
            lib = browse.items(self.db, {"q": "kid on a beach at sunset"})
        self.assertEqual(lib["items"][0]["name"], "a.jpg")
        self.assertTrue(any(w.startswith("looks like") for w in lib["items"][0].get("why") or []))

    def test_unchanged_files_are_skipped(self):
        self.add_photo("x.jpg")
        self.scan()
        row = self.db.one("SELECT * FROM files WHERE name='x.jpg'")
        self.db.run("INSERT INTO vision(file,quick,labels,ocr,at) VALUES(?,?,?,?,?)",
                    (row["id"], row["quick"], "[]", "already", "now"))
        todo = self.app.indexer._todo_vision()
        self.assertEqual(todo, [])
        self.db.run("UPDATE files SET quick=? WHERE id=?", ("changed", row["id"]))
        self.assertEqual(len(self.app.indexer._todo_vision()), 1)


@unittest.skipUnless(vision.available(), "Apple Vision helper needs swiftc")
class VisionHelper(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.home = Path(tempfile.mkdtemp())
        vision.ensure_helper(cls.home)

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.home, True)

    def test_ocr_reads_boarding_pass(self):
        got = vision.analyze(self.home, MEDIA / "boarding_pass.jpg")
        text = got["ocr"].upper()
        self.assertIn("BOARDING PASS", text)
        self.assertTrue("SAN DIEGO" in text or "TOKYO" in text)

    def test_labels_distinguish_subjects(self):
        dog = {x["name"] for x in vision.analyze(self.home, MEDIA / "golden_dog.jpg")["labels"]}
        beach = {x["name"] for x in vision.analyze(self.home, MEDIA / "beach_sunset_child.jpg")["labels"]}
        apple = {x["name"] for x in vision.analyze(self.home, MEDIA / "red_apple.jpg")["labels"]}
        self.assertTrue({"dog", "canine", "animal"} & dog)
        self.assertTrue({"beach", "ocean", "sunset_sunrise"} & beach)
        self.assertTrue({"apple", "fruit", "food"} & apple)

    def test_video_keyframe_is_read_only(self):
        clip = self.home / "clip.mp4"
        subprocess.run(["ffmpeg", "-v", "error", "-y", "-loop", "1", "-i", str(MEDIA / "golden_dog.jpg"),
                        "-t", "2", "-pix_fmt", "yuv420p", str(clip)], check=True)
        before = clip.read_bytes()
        frame = self.home / "frame.jpg"
        self.assertTrue(vision.keyframe(clip, frame))
        got = vision.analyze(self.home, frame)
        names = {x["name"] for x in got["labels"]}
        self.assertTrue({"dog", "canine", "animal"} & names)
        self.assertEqual(clip.read_bytes(), before)


class ClipMath(unittest.TestCase):
    def test_cosine_and_pack(self):
        v = [0.0, 3.0, 4.0]
        self.assertEqual(clipsearch.unpack(clipsearch.pack(v)), v)
        self.assertAlmostEqual(clipsearch.cosine([1, 0], [1, 0]), 1.0)
        self.assertAlmostEqual(clipsearch.cosine([1, 0], [0, 1]), 0.0)
        self.assertIn("MB", clipsearch.size_label())


if __name__ == "__main__":
    unittest.main()
