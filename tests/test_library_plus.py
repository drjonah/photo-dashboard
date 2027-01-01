import os
import shutil
import tempfile
import time
import unittest
from datetime import date, datetime
from pathlib import Path

from photocleanup import albums, browse, events, library, search
from photocleanup.sample import _exif
from photocleanup.server import App


def photo(**kw):
    when = kw.pop("when")
    taken = when if isinstance(when, str) else when.strftime("%Y-%m-%dT%H:%M:%S")
    row = {"id": kw.pop("id", 1), "taken": taken, "when": events.parse_taken(taken),
           "city": None, "region": None, "country": None, "lat": None, "lon": None,
           "kind": "photo", "name": "x.jpg"}
    row.update(kw)
    return row


class Grouping(unittest.TestCase):
    def home_and_trip(self):
        photos = []
        n = 1
        for i in range(10):
            photos.append(photo(id=n, when=datetime(2021, 3, 1 + i, 11), city="Portland",
                                region="Oregon", country="United States", lat=45.52, lon=-122.67))
            n += 1
        for d in range(3):
            for h in range(4):
                photos.append(photo(id=n, when=datetime(2022, 11, 10 + d, 9 + h * 2), city="San Diego",
                                    region="California", country="United States", lat=32.72, lon=-117.16))
                n += 1
        for i in range(6):
            photos.append(photo(id=n, when=datetime(2022, 10, 8, 18, 5 + i * 8), city="Portland",
                                region="Oregon", country="United States", lat=45.52, lon=-122.67))
            n += 1
        return photos

    def test_home_is_the_most_common_city(self):
        home = events.home_of(self.home_and_trip())
        self.assertEqual(home["city"], "Portland")
        self.assertEqual(home["region"], "Oregon")

    def test_time_gap_splits_events(self):
        photos = [
            photo(id=1, when=datetime(2022, 5, 1, 10, 0), city="Portland"),
            photo(id=2, when=datetime(2022, 5, 1, 11, 0), city="Portland"),
            photo(id=3, when=datetime(2022, 5, 1, 18, 0), city="Portland"),
            photo(id=4, when=datetime(2022, 5, 1, 18, 30), city="Portland"),
        ]
        groups = events.cluster_events(photos)
        self.assertEqual(len(groups), 2)
        self.assertEqual([p["id"] for p in groups[0]], [1, 2])
        self.assertEqual([p["id"] for p in groups[1]], [3, 4])

    def test_place_change_splits_events(self):
        photos = [
            photo(id=1, when=datetime(2022, 5, 1, 10, 0), city="Portland"),
            photo(id=2, when=datetime(2022, 5, 1, 10, 20), city="Portland"),
            photo(id=3, when=datetime(2022, 5, 1, 10, 40), city="Seattle"),
            photo(id=4, when=datetime(2022, 5, 1, 11, 0), city="Seattle"),
        ]
        groups = events.cluster_events(photos)
        self.assertEqual(len(groups), 2)
        self.assertEqual(groups[0][0]["city"], "Portland")
        self.assertEqual(groups[1][0]["city"], "Seattle")

    def test_trip_is_away_from_home_and_named_from_place_and_date(self):
        built = events.group(self.home_and_trip())
        self.assertEqual(built["home"]["city"], "Portland")
        self.assertEqual(len(built["trips"]), 1)
        trip = built["trips"][0]
        self.assertEqual(trip["kind"], "trip")
        self.assertEqual(trip["place"], "San Diego")
        self.assertEqual(trip["name"], "San Diego, Nov 2022")
        self.assertEqual(trip["count"], 12)
        party = [e for e in built["events"] if e["start"].startswith("2022-10-08")]
        self.assertEqual(len(party), 1)
        self.assertEqual(party[0]["name"], "Portland, Oct 8, 2022")
        self.assertGreaterEqual(party[0]["count"], 6)

    def test_short_away_burst_is_an_event_not_a_trip(self):
        photos = [photo(id=i, when=datetime(2021, 1, i, 12), city="Portland", lat=45.5, lon=-122.6)
                  for i in range(1, 8)]
        photos += [photo(id=20 + i, when=datetime(2022, 6, 1, 14, i * 10), city="Seattle",
                         lat=47.6, lon=-122.3) for i in range(2)]
        built = events.group(photos)
        self.assertEqual(built["trips"], [])
        self.assertTrue(any(e["place"] == "Seattle" for e in built["events"]))

    def test_name_for_ranges(self):
        self.assertEqual(events.name_for("San Diego", datetime(2022, 7, 12), datetime(2022, 7, 12)),
                         "San Diego, Jul 12, 2022")
        self.assertEqual(events.name_for("San Diego", datetime(2022, 7, 12), datetime(2022, 7, 18)),
                         "San Diego, Jul 2022")
        self.assertEqual(events.name_for(None, datetime(2022, 7, 12), datetime(2022, 7, 12)),
                         "Jul 12, 2022")


class OnThisDay(unittest.TestCase):
    def test_keys_include_leap_day_on_feb_28_of_common_year(self):
        self.assertEqual(browse.on_this_day_keys(date(2024, 2, 29)), [(2, 29)])
        self.assertEqual(browse.on_this_day_keys(date(2023, 2, 28)), [(2, 28), (2, 29)])
        self.assertEqual(browse.on_this_day_keys(date(2024, 2, 28)), [(2, 28)])
        self.assertEqual(browse.on_this_day_keys(date(2023, 3, 1)), [(3, 1)])
        self.assertEqual(browse.on_this_day_keys(date(2026, 12, 31)), [(12, 31)])

    def test_leap_year_helper(self):
        self.assertTrue(browse.leap(2024))
        self.assertFalse(browse.leap(2023))
        self.assertFalse(browse.leap(1900))
        self.assertTrue(browse.leap(2000))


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

    def jpeg(self, path, when, lat, lon, camera="iPhone 13"):
        body = b"\xff\xd8" + _exif(camera, when, lat, lon) + b"\xff\xd9" + os.urandom(8)
        return self.put(path, body, when.timestamp())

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


class Persistence(Base):
    def test_favorite_and_album_survive_rescan(self):
        self.jpeg(self.a / "keep.jpg", datetime(2022, 7, 4, 11), 45.52, -122.67)
        a, = self.add(self.a)
        fid = self.row("keep.jpg")["id"]
        albums.set_fav(self.db, [fid], True)
        album = albums.create_album(self.db, "Weekend")
        albums.add_to_album(self.db, album["id"], [fid])
        self.scan(a)
        row = self.row("keep.jpg")
        self.assertTrue(albums.is_fav(self.db, row))
        self.assertEqual(albums.album_names(self.db, row), ["Weekend"])
        self.assertEqual(browse.items(self.db, {"fav": "yes"})["total"], 1)
        self.assertEqual(browse.items(self.db, {"q": "fav"})["total"], 1)
        self.assertEqual(browse.items(self.db, {"q": "album:Weekend"})["total"], 1)
        self.assertEqual(browse.items(self.db, {"q": "Weekend"})["total"], 1)

    def test_favorite_survives_user_move_and_rescan(self):
        self.jpeg(self.a / "old/pic.jpg", datetime(2022, 7, 4, 11), 45.52, -122.67)
        a, = self.add(self.a)
        albums.set_fav(self.db, [self.row("pic.jpg")["id"]], True)
        album = albums.create_album(self.db, "Moved")
        albums.add_to_album(self.db, album["id"], [self.row("pic.jpg")["id"]])
        (self.a / "new").mkdir()
        (self.a / "old/pic.jpg").rename(self.a / "new/pic.jpg")
        self.scan(a)
        row = self.row("pic.jpg")
        self.assertEqual(row["dir"], "new")
        self.assertTrue(albums.is_fav(self.db, row))
        self.assertEqual(browse.items(self.db, {"album": album["id"]})["total"], 1)

    def test_favorite_survives_move_to_trash_and_restore(self):
        data_when = datetime(2022, 8, 1, 9)
        self.jpeg(self.a / "keep/x.jpg", data_when, 45.52, -122.67)
        shutil.copy2(self.a / "keep/x.jpg", self.b / "x.jpg")
        sa, sb = self.add(self.a, self.b)
        extra = self.row("x.jpg", sb)
        albums.set_fav(self.db, [extra["id"]], True)
        album = albums.create_album(self.db, "Trash")
        albums.add_to_album(self.db, album["id"], [extra["id"]])
        library.decide(self.db, [extra["id"]], "delete")
        self.app.mover.move(1, True, False)
        self.wait()
        self.app.mover.restore()
        self.wait()
        row = self.row("x.jpg", sb)
        self.assertEqual(row["state"], "ok")
        albums.sync(self.db)
        self.assertTrue(albums.is_fav(self.db, row))
        self.assertEqual(albums.album_names(self.db, row), ["Trash"])


class SearchAndDays(Base):
    def test_search_fav_and_album_tokens(self):
        self.assertIn("fav=1", search.clause("fav")[0])
        w, a = search.clause("album:Beach")
        self.assertIn("albums", w)
        self.assertEqual(a, ["Beach"])
        w, a = search.clause("Beach")
        self.assertIn("albums", w)

    def test_on_this_day_groups_past_years_and_leap_day(self):
        self.jpeg(self.a / "a.jpg", datetime(2022, 12, 31, 21), 45.52, -122.67)
        self.jpeg(self.a / "b.jpg", datetime(2024, 12, 31, 18), 45.52, -122.67)
        self.jpeg(self.a / "c.jpg", datetime(2026, 12, 31, 12), 45.52, -122.67)
        self.jpeg(self.a / "leap.jpg", datetime(2024, 2, 29, 12), 45.52, -122.67)
        self.jpeg(self.a / "leap_old.jpg", datetime(2020, 2, 29, 12), 45.52, -122.67)
        self.jpeg(self.a / "feb.jpg", datetime(2023, 2, 28, 12), 45.52, -122.67)
        self.add(self.a)
        nye = browse.on_this_day(self.db, date(2026, 12, 31))
        self.assertEqual(nye["total"], 2)
        self.assertEqual([y["year"] for y in nye["years"]], ["2024", "2022"])
        leap = browse.on_this_day(self.db, date(2025, 2, 28))
        names = {i["name"] for y in leap["years"] for i in y["items"]}
        self.assertEqual(names, {"leap.jpg", "leap_old.jpg", "feb.jpg"})
        only_leap = browse.on_this_day(self.db, date(2024, 2, 29))
        self.assertEqual({i["name"] for y in only_leap["years"] for i in y["items"]}, {"leap_old.jpg"})

    def test_events_recompute_after_scan_across_places(self):
        for i in range(8):
            self.jpeg(self.a / f"home{i}.jpg", datetime(2021, 4, 1 + i, 10), 45.5231, -122.6765)
        for d in range(3):
            for h in range(3):
                self.jpeg(self.a / f"sd{d}{h}.jpg", datetime(2022, 11, 10 + d, 10 + h * 2), 32.7157, -117.1611)
        for i in range(5):
            self.jpeg(self.a / f"party{i}.jpg", datetime(2022, 10, 8, 18, i * 10), 45.5231, -122.6765)
        self.add(self.a)
        for r in self.db.all("SELECT id, lat, lon FROM files"):
            if r["lat"] and abs(r["lat"] - 32.7) < 0.1:
                self.db.run("UPDATE files SET city=?, region=?, country=? WHERE id=?",
                            ("San Diego", "California", "United States", r["id"]))
            elif r["lat"]:
                self.db.run("UPDATE files SET city=?, region=?, country=? WHERE id=?",
                            ("Portland", "Oregon", "United States", r["id"]))
        events.recompute(self.db, force=True)
        trips = events.listing(self.db, "trip")
        evs = events.listing(self.db, "event")
        self.assertTrue(any(t["place"] == "San Diego" and "Nov 2022" in t["name"] for t in trips))
        self.assertTrue(any(e["start"].startswith("2022-10-08") for e in evs))
        trip = next(t for t in trips if t["place"] == "San Diego")
        opened = browse.items(self.db, {"event": trip["id"]})
        self.assertEqual(opened["total"], trip["count"])
        self.assertGreaterEqual(opened["total"], 9)


if __name__ == "__main__":
    unittest.main()
