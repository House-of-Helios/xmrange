async (page) => {
  const ROOT = typeof process === "undefined" ? "." : process.env.XMRANGE_ROOT || process.cwd();
  const browser = page.context().browser();
  for (const [scale, preview] of [[1, false], [2, false], [2, true]]) {
    const name = preview ? "preview.png" : `background${scale === 2 ? "@2x" : ""}.png`;
    const ctx = await browser.newContext({ viewport: { width: 660, height: 400 }, deviceScaleFactor: scale });
    const pg = await ctx.newPage();
    await pg.goto("http://127.0.0.1:3600/assets/dmg/background.html"); await pg.waitForLoadState("networkidle");
    if (preview) await pg.evaluate(() => document.getElementById("c").classList.add("p"));
    await pg.evaluate(() => document.fonts.ready); await pg.waitForTimeout(300);
    await pg.screenshot({ path: `${ROOT}/assets/dmg/${name}` }); await ctx.close();
  }
}
