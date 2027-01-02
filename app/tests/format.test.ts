import assert from "node:assert/strict";
import { test } from "node:test";
import { day, month, when, within } from "../src/format.ts";

test("a guessed date says so and shows no more than is known", () => {
  const at = "2019-07-04T15:30:00";
  assert.equal(when({ taken: at, dated: null }), "Jul 4, 2019");
  assert.match(when({ taken: at, dated: null }, true), /^Jul 4, 2019, 3:30/);
  for (const dated of ["name", "name-day", "folder-day", "file"]) assert.equal(when({ taken: at, dated }, true), "About Jul 4, 2019");
  assert.equal(when({ taken: "2019-07-01T00:00:00", dated: "folder-month" }), "Sometime in July 2019");
  assert.equal(when({ taken: "2019-01-01T00:00:00", dated: "folder-year" }), "Sometime in 2019");
  assert.equal(when({ taken: null, dated: null }), "No date");
  assert.equal(day("2019"), "Sometime in 2019");
  assert.equal(month("2019-07-04"), "July 2019");
});

test("looking for the same time covers all of it", () => {
  assert.deepEqual(within({ taken: "2019-07-04T15:30:00", dated: null }), { from: "2019-07-04", to: "2019-07-04" });
  assert.deepEqual(within({ taken: "2020-02-01T00:00:00", dated: "folder-month" }), { from: "2020-02-01", to: "2020-02-29" });
  assert.deepEqual(within({ taken: "2019-01-01T00:00:00", dated: "folder-year" }), { from: "2019-01-01", to: "2019-12-31" });
});
