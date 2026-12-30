import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
test("desktop, release and lockfile versions agree", () => {
  const version = JSON.parse(
    readFileSync("src-tauri/tauri.conf.json", "utf8"),
  ).version;
  const lock = JSON.parse(readFileSync("package-lock.json", "utf8"));
  assert.equal(
    JSON.parse(readFileSync("package.json", "utf8")).version,
    version,
  );
  assert.equal(lock.version, version);
  assert.equal(lock.packages[""].version, version);
  for (const file of ["Cargo.toml", "Cargo.lock"]) {
    assert.ok(
      readFileSync("src-tauri/" + file, "utf8")
        .replaceAll("\r\n", "\n")
        .includes('name = "randomttv"\nversion = "' + version + '"'),
    );
  }
});
test("player stays at least 400 by 300 with whole CSS pixel dimensions", () => {
  const css = readFileSync("src/style.css", "utf8");
  assert.match(
    css,
    /\.stage iframe\s*\{[^}]*min-height: 300px;[^}]*min-width: 400px;/,
  );
  assert.match(
    css,
    /\.stage iframe\s*\{\s*width: round\(down, 100%, 4px\);\s*height: round\(down, 100%, 4px\);/,
  );
});
test("standby assets are packaged locally", () => {
  assert.match(readFileSync("public/logo.svg", "utf8"), /<svg.*viewBox/);
  assert.equal(readFileSync("public/standby.png").readUInt32BE(0), 0x89504e47);
});
