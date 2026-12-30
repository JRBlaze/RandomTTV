// Exercises the compiled frontend without credentials or requests to Twitch.
import { chromium } from "playwright-core";
import test from "node:test";
import assert from "node:assert/strict";
import { join } from "node:path";

test("controls remain accessible and outside the video at different scales", async () => {
  const browser = await chromium.launch({
    channel: process.env.BROWSER_CHANNEL || "msedge",
    headless: true,
  });
  try {
    const problems = [];
    for (const [width, height, scale, colorScheme] of [
      [1220, 780, 1, "dark"],
      [1280, 720, 1.25, "light"],
      [680, 590, 1, "light"],
      [895, 640, 1.5, "dark"],
    ]) {
      const page = await browser.newPage({
        viewport: { width, height },
        deviceScaleFactor: scale,
        colorScheme,
        reducedMotion: "reduce",
      });
      const prefs = {
        maximum: 50,
        language: "",
        theme: "system",
        volume: 40,
        muted: false,
        categories: Array.from({ length: 24 }, (_, i) => ({
          id: String(i),
          name:
            i === 0 ? "Long category title for small windows" : "Category " + i,
          enabled: i < 3,
        })),
      };
      const channel = {
        user_login: "example",
        user_name: "LongChannelNameForTesting",
        title: "Stream title ".repeat(20),
        game_name: "Art",
        viewer_count: 7,
      };
      const responses = {
        load: prefs,
        restore: { login: "viewer", persistent: true },
        playerSession: { active: false, login: null, open: false },
        pick: channel,
      };
      await page.route("**/*", (route) => {
        const url = new URL(route.request().url());
        if (url.hostname !== "127.0.0.1") return route.abort();
        if (url.port === "49002")
          return route.fulfill({
            contentType: "text/html",
            body: '<html lang="en"><title>Player fixture</title><body>Video</body></html>',
          });
        if (url.pathname === "/api")
          return route.fulfill({
            json: responses[route.request().postDataJSON().action] ?? null,
          });
        return route.fulfill({
          path: join(
            "dist",
            url.pathname === "/" ? "index.html" : url.pathname,
          ),
        });
      });
      await page.addInitScript(() => {
        if (window === window.top)
          window.desktop = {
            platform: "windows",
            player: "http://127.0.0.1:49002",
            token: "fixture",
            version: "1.0.0",
          };
      });
      await page.goto("http://127.0.0.1:49001/");
      await page.getByText("Ready to shuffle").waitFor();
      await page.addScriptTag({ path: "node_modules/axe-core/axe.min.js" });
      const audit = async (view) => {
        const issues = await page.evaluate(async () =>
          (
            await window.axe.run({
              runOnly: {
                type: "tag",
                values: ["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"],
              },
            })
          ).violations.map(({ id, nodes }) => [
            id,
            nodes[0].target,
            nodes[0].failureSummary,
          ]),
        );
        if (issues.length) problems.push([width, view, ...issues]);
      };
      await audit("filters");
      await page.getByLabel("Stream language").selectOption("ja");
      assert.equal(await page.getByLabel("Stream language").inputValue(), "ja");
      if (width >= 900) {
        assert.ok(
          await page
            .locator(".controls")
            .evaluate(
              (controls) =>
                controls.getBoundingClientRect().bottom <= innerHeight,
            ),
          "The player sign-in notice must leave the playback controls in view",
        );
      }
      assert.ok(
        await page
          .getByRole("button", { name: "Sign in to player" })
          .isVisible(),
      );
      await page.getByRole("button", { name: "Shuffle" }).click();
      await page.getByText("Open on Twitch").waitFor();
      await page.getByRole("button", { name: "Settings" }).click();
      await audit("settings");
      await page.keyboard.press("Escape");
      await page.evaluate(() => scrollTo(0, 0));
      const bounds = await page.locator("iframe").evaluate((frame) => {
        const r = frame.getBoundingClientRect();
        return {
          width: r.width,
          height: r.height,
          overflow: document.body.scrollWidth > innerWidth,
          uncovered: [r.x + 1, r.right - 1].every((x) =>
            [r.y + 1, r.bottom - 1].every(
              (y) => document.elementFromPoint(x, y) === frame,
            ),
          ),
        };
      });
      assert.ok(
        bounds.width >= 400 &&
          bounds.height >= 300 &&
          Number.isInteger(bounds.width) &&
          Number.isInteger(bounds.height) &&
          bounds.uncovered &&
          !bounds.overflow,
        JSON.stringify({ width, height, bounds }),
      );
      await page.close();
    }
    assert.deepEqual(problems, []);
  } finally {
    await browser.close();
  }
});
