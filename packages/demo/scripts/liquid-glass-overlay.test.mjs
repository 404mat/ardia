import assert from "node:assert/strict";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { chromium } from "playwright";
import { createServer } from "vite";

const CHANGED_CHANNEL_SUM = 30;

test("a menu opened over liquid glass leaves no ghost of itself in the glass once it closes", { timeout: 60_000 }, async (t) => {
  const cacheDir = await mkdtemp(join(tmpdir(), "ardia-liquid-glass-overlay-"));
  t.after(() => rm(cacheDir, { recursive: true, force: true }));
  const server = await createServer({
    cacheDir,
    root: fileURLToPath(new URL("../", import.meta.url)),
    configFile: fileURLToPath(new URL("../vite.config.ts", import.meta.url)),
    server: { host: "127.0.0.1", port: 0 },
  });
  t.after(() => server.close());
  await server.listen();
  const browser = await chromium.launch();
  t.after(() => browser.close());
  const page = await browser.newPage({ viewport: { width: 640, height: 400 }, deviceScaleFactor: 1 });
  await page.goto(`${server.resolvedUrls.local[0]}tests/liquid-glass-overlay.html`);
  await page.waitForSelector("[data-ardia-liquid-glass='ready']");
  const field = await page.locator("#field").boundingBox();
  const fieldShot = () => page.screenshot({ clip: field });
  const changedPixels = (before, after) =>
    page.evaluate(async ([a, b, limit]) => {
      const pixels = async (png) => {
        const image = await createImageBitmap(await (await fetch(`data:image/png;base64,${png}`)).blob());
        const context = new OffscreenCanvas(image.width, image.height).getContext("2d");
        context.drawImage(image, 0, 0);
        return context.getImageData(0, 0, image.width, image.height).data;
      };
      const [x, y] = [await pixels(a), await pixels(b)];
      let changed = 0;
      for (let i = 0; i < x.length; i += 4) if (Math.abs(x[i] - y[i]) + Math.abs(x[i + 1] - y[i + 1]) + Math.abs(x[i + 2] - y[i + 2]) > limit) changed++;
      return changed;
    }, [before.toString("base64"), after.toString("base64"), CHANGED_CHANNEL_SUM]);

  await page.mouse.move(600, 380);
  await page.waitForTimeout(300);
  const before = await fieldShot();

  await page.mouse.click(60, 60, { button: "right" });
  const menu = await page.locator(".ardia-menu").boundingBox();
  assert.ok(menu && menu.y < field.y + field.height && menu.y + menu.height > field.y && menu.x < field.x + field.width, "the menu opens over the glass");
  const fade = await page.locator("#fade").boundingBox();
  const faded = page.evaluate(() => new Promise((done) => document.getElementById("fade").addEventListener("transitionend", () => done(), { once: true })));
  await page.mouse.move(fade.x + fade.width / 2, fade.y + fade.height / 2, { steps: 6 });
  await faded;
  await page.evaluate(() => new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done))));
  await page.keyboard.press("Escape");
  await page.waitForTimeout(400);
  assert.equal(await page.locator(".ardia-menu").count(), 0, "the menu closed");

  const changed = await changedPixels(before, await fieldShot());
  t.diagnostic(`field pixels changed by the closed menu: ${changed} of ${Math.round(field.width * field.height)}`);
  assert.equal(changed, 0, "the glass shows what it showed before the menu opened");
});
