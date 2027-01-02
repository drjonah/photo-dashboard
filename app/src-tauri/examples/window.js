(async () => {
  const test = (window.__test = { lines: [], done: false });
  const say = (ok, what, more) => test.lines.push(`${ok ? "ok  " : "FAIL"} ${what}${more === undefined ? "" : `: ${typeof more === "string" ? more : JSON.stringify(more)}`}`);
  addEventListener("securitypolicyviolation", (e) => say(false, "blocked by the content policy", `${e.violatedDirective} ${e.blockedURI}`));
  addEventListener("error", (e) => say(false, "script error", e.message || "a file didn't load"));
  addEventListener("unhandledrejection", (e) => say(false, "unhandled", String(e.reason)));
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const until = async (f, ms = 15000) => {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(100)) {
      const v = await f();
      if (v) return v;
    }
    return f();
  };
  const all = (s) => [...document.querySelectorAll(s)];
  const one = (s) => document.querySelector(s);
  const button = (t, within = "") => all(`${within} button`).find((b) => b.textContent.trim().startsWith(t));
  const press = (key) => document.body.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
  // A click that counts as the person's own. Without one, macOS starts no video in Low Power Mode.
  const tap = (el) => new Promise((r) => (test.tap = () => ((test.tap = undefined), el?.click(), r())));
  const open = async (page) => ((location.hash = `#/${page}`), await sleep(900));
  // With the screen off or locked the window is hidden, and macOS stops its animations and videos.
  const frames = window.requestAnimationFrame.bind(window);
  window.requestAnimationFrame = (f) => (document.hidden ? setTimeout(() => f(performance.now()), 16) : frames(f));
  const ask = (cmd, args) => window.__TAURI_INTERNALS__.invoke(cmd, args);
  const painted = (s) => all(s).filter((i) => i.complete && i.naturalWidth > 0).length;
  try {
    say(await until(() => one(".side"), 60000), "the library opens");
    for (const end = Date.now() + 90000; Date.now() < end; await sleep(500)) {
      const p = await ask("pulse");
      if (!(await ask("state")).analysis_left && !p.index.running) break;
    }
    const s = await ask("state");
    say(s.drives.length === 3, "three drives are read", s.drives.map((d) => d.name).join(", "));

    await open("library");
    say(await until(() => painted(".tile img") > 5), "library pictures load", painted(".tile img"));
    const g = await ask("grid", { pile: "library", filter: {}, sort: "new" });
    say(g.ids.length > 200, "photos in the library", g.ids.length);

    one(".tile-open").click();
    say(await until(() => painted(".zoom img") >= 2), "a photo opens in full");
    press("ArrowRight");
    say(await until(() => one(".viewer-at")?.textContent.startsWith("2 of")), "the arrow key goes to the next one");
    press("Escape");
    say(await until(() => !one(".viewer")), "Esc closes it");

    one(".tile-open").click();
    say(await until(() => one(".viewer.quiet"), 8000), "the controls get out of the way");
    press("Escape");
    say(await until(() => !one(".viewer") && !one(".shroud")), "nothing is left over the page");
    one(".tile-pick").click();
    say(await until(() => one(".picked")?.textContent.includes("1 selected")), "selecting a photo shows what can be done with it");
    press("Escape");
    say(await until(() => !one(".picked")), "Esc clears the selection");

    for (const [name, filter] of [["a video", "video"], ["a live photo", "live"]]) {
      let id;
      for (const i of g.ids) {
        const it = await ask("item", { id: i });
        if ((filter === "video" ? it.kind === "video" : it.live) && it.original) { id = [i, it]; break; }
      }
      if (!id) { say(false, `${name} exists`); continue; }
      const at = g.ids.indexOf(id[0]);
      one(".tile-open").click();
      await until(() => one(".viewer"));
      const now = () => parseInt(one(".viewer-at").textContent.replace(/,/g, ""));
      for (let n = 0; n < 400 && now() !== at + 1; n++) (press(now() < at + 1 ? "ArrowRight" : "ArrowLeft"), await sleep(15));
      const start = await until(() => one(".play:not(:disabled)"));
      await tap(start);
      const v = await until(() => one("video"));
      if (v && document.hidden) {
        // macOS won't play it now, but it can still be asked for a later frame.
        await until(() => v.readyState > 1);
        let got = false;
        v.onseeked = () => (got = true);
        v.currentTime = Math.min(1, v.duration / 2);
        say(await until(() => got && v.readyState > 1), `${name} opens and can be read (not played: the screen is off)`, `${v.videoWidth} x ${v.videoHeight}, ${v.duration.toFixed(1)} s`);
      } else {
        const plays = await until(() => v?.currentTime > 0.3, 10000);
        const why = plays || !v ? undefined : { paused: v.paused, ready: v.readyState, at: v.currentTime, error: v.error?.message, play: await Promise.race([v.play().then(() => "ok", (e) => String(e)), sleep(3000).then(() => "no answer")]) };
        say(plays, `${name} plays`, why);
      }
      say(!one(".cant"), `${name} isn't refused`);
      press("Escape");
      await until(() => !one(".viewer"));
    }

    for (const [page, what] of [["trips", ".cover img"], ["outings", "main"], ["albums", "main"], ["cleanup", ".pile img"], ["day", "main"], ["dup", "main img"], ["sim", "main img"], ["shot", ".tile img"], ["live", ".tile img"], ["ideas", "main"], ["people", "main"], ["rest", "main img"], ["drives", ".drive"], ["phone", ".tile img"], ["log", "main"], ["settings", ".row"]]) {
      await open(page);
      say(await until(() => (what.endsWith("img") ? painted(what) > 0 : one(what))), `${page} shows`, one("main h1, main header")?.textContent.slice(0, 60));
    }
    await open("sim");
    (await until(() => all(".alike-group").find((g) => g.querySelector(".shut"))))?.querySelector("[aria-pressed]").click();
    say(await until(() => painted(".face img") === 9 && all(".face span").length === 3), "faces are compared, and closed eyes pointed out", { faces: painted(".face img"), closed: all(".face span").length });
    const auto = () => one('[aria-label="Play videos when they open"]');
    await open("settings");
    (await until(auto))?.click();
    await open("library");
    await until(() => painted(".tile img") > 5);
    const film = g.ids[(await Promise.all(g.ids.map((id) => ask("item", { id })))).findIndex((i) => i.kind === "video" && i.original)];
    one(".tile-open").click();
    await until(() => one(".viewer"));
    const at = () => parseInt(one(".viewer-at").textContent.replace(/,/g, "")) - 1;
    const near = g.ids.indexOf(film) - 1;
    for (let n = 0; n < 400 && at() !== near; n++) (press(at() < near ? "ArrowRight" : "ArrowLeft"), await sleep(40));
    await sleep(500);
    await tap(one(".turn.right"));
    say(await until(() => one("video")?.currentTime > 0.3, 10000), "a video plays when it opens, if that is set", at() === near + 1 ? undefined : "another photo was open");
    press("Escape");
    await open("settings");
    (await until(auto))?.click();
    await open("map");
    say(await until(() => one("canvas")?.width > 0 && painted(".pin img") + all(".pin").length > 0), "the map draws, with photos", { pins: all(".pin").length, canvas: one("canvas")?.width, gl: !!document.createElement("canvas").getContext("webgl2"), seen: document.visibilityState });

    // Decide, move, put back, delete.
    await open("dup");
    const before = await ask("state");
    (await until(() => button("Stage all", "main")))?.click();
    await sleep(1000);
    const marked = (await ask("state")).piles.marked.count;
    say(marked === before.piles.dup.count, "every extra copy is staged", marked);
    const waiting = async () => { const t = await ask("staging"); return t.copies.count + t.last.count; };
    const confirm = async () => {
      (await until(() => button("Delete ", "main .top")))?.click();
      (await until(() => one("main .confirm .danger")))?.click(); // too soon, as in a double click
      await sleep(900);
      return one("main .confirm .danger");
    };
    await open("staging");
    say(await until(() => painted(".tile img") > 0), "staged photos are shown");
    (await until(() => button("Take all back", "main")))?.click();
    say(await until(async () => !(await waiting()), 10000), "they can be taken back");
    await open("dup");
    (await until(() => button("Stage all", "main")))?.click();
    await sleep(1000);
    await open("staging");
    const sure = await confirm();
    say(!!sure && (await waiting()) === marked, "a double click doesn't delete", sure?.textContent);
    sure?.click();
    say(await until(async () => !(await waiting()), 60000), "one button deletes everything staged");
    await sleep(1000);
    const after = await ask("state");
    say(after.library === before.library && after.piles.dup.count === 0, "one of each photo is left", after.library);
  } catch (e) {
    say(false, "the test itself", String(e?.stack || e?.message || e));
  }
  test.done = true;
})();
