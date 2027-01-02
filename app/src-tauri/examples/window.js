(async () => {
  const test = (window.__test = { lines: [], done: false });
  const say = (ok, what, more) => test.lines.push(`${ok ? "ok  " : "FAIL"} ${what}${more === undefined ? "" : `: ${typeof more === "string" ? more : JSON.stringify(more)}`}`);
  addEventListener("securitypolicyviolation", (e) => say(false, "blocked by the content policy", `${e.violatedDirective} ${e.blockedURI}`));
  addEventListener("error", (e) => say(false, "script error", e.message || "a file didn't load"));
  addEventListener("unhandledrejection", (e) => say(false, "unhandled", String(e.reason)));
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const until = async (f, ms = 15000) => {
    for (const end = Date.now() + ms; Date.now() < end; await sleep(100)) {
      const v = f();
      if (v) return v;
    }
    return f();
  };
  const all = (s) => [...document.querySelectorAll(s)];
  const one = (s) => document.querySelector(s);
  const button = (t, within = "") => all(`${within} button`).find((b) => b.textContent.trim().startsWith(t));
  const press = (key) => document.body.dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }));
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
      (await until(() => one(".play:not(:disabled)")))?.click();
      const v = await until(() => one("video"));
      if (v && document.hidden) {
        // macOS won't play it now, but it can still be asked for a later frame.
        await until(() => v.readyState > 1);
        let got = false;
        v.onseeked = () => (got = true);
        v.currentTime = Math.min(1, v.duration / 2);
        say(await until(() => got && v.readyState > 1), `${name} opens and can be read (not played: the screen is off)`, `${v.videoWidth} x ${v.videoHeight}, ${v.duration.toFixed(1)} s`);
      } else {
        say(await until(() => v?.currentTime > 0.3, 10000), `${name} plays`);
      }
      say(!one(".cant"), `${name} isn't refused`);
      press("Escape");
      await until(() => !one(".viewer"));
    }

    for (const [page, what] of [["trips", ".card img, main img"], ["day", "main"], ["dup", "main img"], ["sim", "main img"], ["shot", ".tile img"], ["ideas", "main"], ["rest", ".tile img"], ["drives", ".drive"], ["phone", ".tile img"], ["log", "main"], ["settings", ".row"]]) {
      await open(page);
      say(await until(() => (what.endsWith("img") ? painted(what) > 0 : one(what))), `${page} shows`, one("main h1, main header")?.textContent.slice(0, 60));
    }
    await open("map");
    say(await until(() => one("canvas")?.width > 0 && painted(".pin img") + all(".pin").length > 0), "the map draws, with photos", { pins: all(".pin").length, canvas: one("canvas")?.width, gl: !!document.createElement("canvas").getContext("webgl2"), seen: document.visibilityState });

    // Decide, move, put back, delete.
    await open("dup");
    const before = await ask("state");
    (await until(() => button("Mark all extras", "main")))?.click();
    await sleep(700);
    const yes = all("main .btn.danger, main .confirm .btn").find((b) => /mark/i.test(b.textContent) && b !== button("Mark all extras", "main"));
    yes?.click();
    await sleep(1000);
    const marked = (await ask("state")).piles.marked.count;
    say(marked === before.piles.dup.count, "every extra copy is marked", marked);
    await open("trash");
    (await until(() => button("Move", "main")))?.click();
    say(await until(() => button(`See the ${marked}`) || /moved/.test(document.body.textContent), 30000), "they move to To Delete");
    await open("trash");
    all("main button").find((b) => b.textContent.startsWith("In the folder")).click();
    await sleep(800);
    (await until(() => all("main button:not(:disabled)").find((b) => b.textContent === "Put all back"), 30000))?.click();
    for (const end = Date.now() + 30000; Date.now() < end && (await ask("trash")).all.count; ) await sleep(300);
    say((await ask("review")) && (await ask("trash")).all.count === 0, "they can be put back");
    const after = await ask("state");
    const kept = await Promise.all((await ask("grid", { pile: "library", filter: { sources: after.drives.map((d) => d.id) }, sort: "new" })).ids.map((id) => ask("item", { id })));
    say(after.piles.marked.count === 0 && kept.filter((i) => i.decision === "keep").length === marked, "and count as kept", kept.filter((i) => i.decision === "keep").length);
  } catch (e) {
    say(false, "the test itself", String(e?.stack || e?.message || e));
  }
  test.done = true;
})();
