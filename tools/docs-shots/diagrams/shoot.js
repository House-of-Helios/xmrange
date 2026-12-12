async (page) => {
  const ROOT = "REPO_ROOT";
  const names = ["trial-math", "trial-flow", "privacy-map"];
  const browser = page.context().browser();
  for (const n of names) {
    const ctx = await browser.newContext({ deviceScaleFactor: 2, viewport: { width: 1200, height: 700 } });
    const p = await ctx.newPage();
    await p.goto(`file://${ROOT}/tools/docs-shots/diagrams/${n}.html`);
    const b = await p.evaluate(() => ({ w: document.body.offsetWidth, h: document.body.offsetHeight }));
    await p.screenshot({ path: `${ROOT}/docs/site/img/${n}.png`, clip: { x: 0, y: 0, width: b.w, height: b.h } });
    await ctx.close();
  }
}
