// Real-browser end-to-end check for the turbo-tui web client (#97).
//
// Usage:
//   node browser.mjs <access-url> <initial-expected.json> <result.json> <temp-dir>
//
// The Rust test (tests/web_browser.rs) starts a host, records the terminal
// buffer as the expected cell grid and runs this script against the access URL.
// The script loads the page in headless Chromium, reads every canvas pixel,
// compares per-cell dominant colours and checks that adjacent cells leave no
// seam pixel (both blank cells of the same background and box/block glyph
// cells that share a background). It then exercises real mouse input
// (click-to-front, a title-bar drag and opening a menu dropdown) through the
// browser's pointer events. After every state it takes a screenshot and
// compares the canvas against a fresh expected grid that the Rust side writes
// for that revision. It always writes result.json, even on failure.

import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";

const require = createRequire(import.meta.url);
const playwrightDir = process.env.TURBO_TUI_PLAYWRIGHT_DIR ||
  "/tmp/opencode/pw";
const { chromium } = require(join(playwrightDir, "node_modules", "playwright"));

const [, , accessUrl, expectedPath, resultPath, tempDir] = process.argv;

function writeResult(result) {
  if (resultPath) {
    writeFileSync(resultPath, `${JSON.stringify(result, null, 2)}\n`);
  }
  console.log(JSON.stringify(result));
}

function fail(result, message) {
  result.ok = false;
  result.failures.push(message);
}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

function readRev() {
  if (!tempDir) return null;
  try {
    const value = Number.parseInt(
      readFileSync(join(tempDir, "expected-rev"), "utf8").trim(),
      10,
    );
    return Number.isInteger(value) ? value : null;
  } catch {
    return null;
  }
}

// Waits until `expected-rev` stops changing, then returns the settled number.
// Used to take the baseline right before an input, so the snapshot that
// follows is guaranteed to belong to that input and not to an earlier one
// (a resize or a burst of pointer events also triggers a re-record).
async function awaitStableRev(settleMs = 120, timeoutMs = 6000) {
  const deadline = Date.now() + timeoutMs;
  let last = readRev();
  let since = Date.now();
  while (Date.now() < deadline) {
    await sleep(50);
    const current = readRev();
    if (current !== last) {
      last = current;
      since = Date.now();
    } else if (Number.isInteger(last) && Date.now() - since >= settleMs) {
      return last;
    }
  }
  return last;
}

let lastRev = null;

// Waits for the Rust side to publish a snapshot newer than the last one this
// script consumed, lets the revision settle, then reads and parses it. The
// Rust side writes the JSON atomically (tmp + rename) before bumping the
// revision number, so once the number moves the file is complete.
async function awaitSnapshot() {
  if (!tempDir) return null;
  const deadline = Date.now() + 6000;
  let rev = null;
  while (Date.now() < deadline) {
    await sleep(50);
    const current = readRev();
    if (!Number.isInteger(current)) continue;
    if (lastRev === null || current !== lastRev) {
      rev = current;
      lastRev = current;
      let since = Date.now();
      while (Date.now() < deadline) {
        await sleep(50);
        const next = readRev();
        if (next !== lastRev) {
          lastRev = next;
          rev = next;
          since = Date.now();
        } else if (Date.now() - since >= 120) {
          break;
        }
      }
      break;
    }
  }
  if (!Number.isInteger(rev)) return null;
  const path = join(tempDir, `expected-${rev}.json`);
  for (let i = 0; i < 40 && !existsSync(path); i++) {
    await sleep(25);
  }
  if (!existsSync(path)) return null;
  return JSON.parse(readFileSync(path, "utf8"));
}

async function screenshot(page, step) {
  if (!tempDir) return null;
  const path = join(tempDir, `shot-${step}.png`);
  await page.screenshot({ path });
  return path;
}

async function cellToPage(page, cx, cy) {
  return await page.evaluate(({ cx, cy }) => {
    const rect = document.querySelector("#screen").getBoundingClientRect();
    const lay = globalThis.turboTuiProbe.layout();
    return {
      x: rect.left + (lay.originX + (cx + 0.5) * lay.cellW) / lay.sx,
      y: rect.top + (lay.originY + (cy + 0.5) * lay.cellH) / lay.sy,
    };
  }, { cx, cy });
}

async function readWm(page) {
  return await page.evaluate(() => globalThis.turboTuiProbe.wm());
}

// Reads the canvas once: per-cell dominant colour, foreground ink presence and
// (for the load state) seam pixels between adjacent cells. Returns plain data
// so the Node side can compare it against any expected grid.
async function analyzeCanvas(page, layout, expected, checkSeams) {
  const cols = expected.cols;
  const rows = expected.rows;
  const expectedCells = expected.cells ?? [];
  return await page.evaluate((params) => {
    const {
      originX,
      originY,
      cellW,
      cellH,
      cols,
      rows,
      expectedCells,
      checkSeams,
    } = params;
    const canvas = document.querySelector("#screen");
    const ctx = canvas.getContext("2d");
    const image = ctx.getImageData(0, 0, canvas.width, canvas.height);
    const data = image.data;
    const width = canvas.width;
    const height = canvas.height;

    const toHex = (r, g, b) =>
      `#${((r << 16) | (g << 8) | b).toString(16).padStart(6, "0")}`;
    const rgbOf = (value) => {
      const n = Number.parseInt(value.slice(1), 16);
      return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
    };
    const pixelAt = (px, py) => {
      const index = (py * width + px) * 4;
      return [data[index], data[index + 1], data[index + 2]];
    };
    const sameRgb = (pixel, rgb) =>
      pixel[0] === rgb[0] && pixel[1] === rgb[1] && pixel[2] === rgb[2];
    const isBoxOrBlock = (ch) => {
      if (typeof ch !== "string" || ch.length === 0) return false;
      const cp = ch.codePointAt(0);
      return cp >= 0x2500 && cp <= 0x259f;
    };

    const dominants = new Array(cols * rows);
    const inkPresent = new Array(cols * rows).fill(true);
    for (let y = 0; y < rows; y++) {
      for (let x = 0; x < cols; x++) {
        const px0 = originX + x * cellW;
        const py0 = originY + y * cellH;
        const cellIndex = y * cols + x;
        const inkCell = expectedCells[cellIndex];
        let needInk = false;
        let bgRgb = null;
        let fgRgb = null;
        if (
          inkCell && inkCell.ink === true && inkCell.bg && inkCell.fg &&
          inkCell.bg !== inkCell.fg
        ) {
          needInk = true;
          bgRgb = rgbOf(inkCell.bg);
          fgRgb = rgbOf(inkCell.fg);
          inkPresent[cellIndex] = false;
        }
        const counts = new Map();
        for (let py = py0; py < py0 + cellH; py++) {
          let index = (py * width + px0) * 4;
          for (let px = px0; px < px0 + cellW; px++) {
            const r = data[index];
            const g = data[index + 1];
            const b = data[index + 2];
            const key = (r << 16) | (g << 8) | b;
            counts.set(key, (counts.get(key) ?? 0) + 1);
            if (needInk && !inkPresent[cellIndex]) {
              const dbg = (r - bgRgb[0]) ** 2 + (g - bgRgb[1]) ** 2 +
                (b - bgRgb[2]) ** 2;
              const dfg = (r - fgRgb[0]) ** 2 + (g - fgRgb[1]) ** 2 +
                (b - fgRgb[2]) ** 2;
              if (dfg < dbg) inkPresent[cellIndex] = true;
            }
            index += 4;
          }
        }
        let bestCount = -1;
        let bestKey = 0;
        for (const [key, count] of counts) {
          if (count > bestCount) {
            bestCount = count;
            bestKey = key;
          }
        }
        dominants[cellIndex] = toHex(
          (bestKey >> 16) & 255,
          (bestKey >> 8) & 255,
          bestKey & 255,
        );
      }
    }

    const seamFailures = [];
    let seamsChecked = 0;
    if (checkSeams) {
      const sameBlank = (a, b) =>
        a && b && a.ch === " " && b.ch === " " &&
        typeof a.bg === "string" && a.bg === b.bg;
      const checkPixel = (px, py, expectedHex, label) => {
        const index = (py * width + px) * 4;
        const got = [data[index], data[index + 1], data[index + 2]];
        const want = rgbOf(expectedHex);
        if (
          got[0] !== want[0] || got[1] !== want[1] || got[2] !== want[2]
        ) {
          if (seamFailures.length < 10) {
            seamFailures.push(
              `${label} at (${px},${py}) ${
                toHex(got[0], got[1], got[2])
              } != ${expectedHex}`,
            );
          }
          return false;
        }
        return true;
      };

      // Blank cells of the same background must not leave a seam pixel.
      for (let y = 0; y < rows; y++) {
        for (let x = 0; x + 1 < cols; x++) {
          const a = expectedCells[y * cols + x];
          const b = expectedCells[y * cols + x + 1];
          if (!sameBlank(a, b)) continue;
          seamsChecked++;
          const px = originX + (x + 1) * cellW;
          const label = `blank seam (${x},${y})|(${x + 1},${y})`;
          for (
            let py = originY + y * cellH;
            py < originY + (y + 1) * cellH;
            py++
          ) {
            if (!checkPixel(px, py, a.bg, label)) break;
          }
        }
      }
      for (let y = 0; y + 1 < rows; y++) {
        for (let x = 0; x < cols; x++) {
          const a = expectedCells[y * cols + x];
          const b = expectedCells[(y + 1) * cols + x];
          if (!sameBlank(a, b)) continue;
          seamsChecked++;
          const py = originY + (y + 1) * cellH;
          const label = `blank seam (${x},${y})|(${x},${y + 1})`;
          for (
            let px = originX + x * cellW;
            px < originX + (x + 1) * cellW;
            px++
          ) {
            if (!checkPixel(px, py, a.bg, label)) break;
          }
        }
      }

      // Box/block glyphs that share a background must join without a gap:
      // if ink sits on both sides of a cell boundary the boundary pixel itself
      // may not fall back to the background.
      const sameBoxPair = (a, b) =>
        a && b && isBoxOrBlock(a.ch) && isBoxOrBlock(b.ch) &&
        typeof a.bg === "string" && a.bg === b.bg;
      for (let y = 0; y < rows; y++) {
        for (let x = 0; x + 1 < cols; x++) {
          const a = expectedCells[y * cols + x];
          const b = expectedCells[y * cols + x + 1];
          if (!sameBoxPair(a, b)) continue;
          seamsChecked++;
          const px = originX + (x + 1) * cellW;
          const bgRgb = rgbOf(a.bg);
          const label = `block seam (${x},${y})|(${x + 1},${y})`;
          for (
            let py = originY + y * cellH;
            py < originY + (y + 1) * cellH;
            py++
          ) {
            if (px - 1 < 0 || px + 1 >= width) continue;
            const left = pixelAt(px - 1, py);
            const mid = pixelAt(px, py);
            const right = pixelAt(px + 1, py);
            if (
              !sameRgb(left, bgRgb) && !sameRgb(right, bgRgb) &&
              sameRgb(mid, bgRgb)
            ) {
              if (seamFailures.length < 10) {
                seamFailures.push(
                  `${label} gap at (${px},${py}) ${
                    toHex(mid[0], mid[1], mid[2])
                  } == bg ${a.bg}`,
                );
              }
              break;
            }
          }
        }
      }
      for (let y = 0; y + 1 < rows; y++) {
        for (let x = 0; x < cols; x++) {
          const a = expectedCells[y * cols + x];
          const b = expectedCells[(y + 1) * cols + x];
          if (!sameBoxPair(a, b)) continue;
          seamsChecked++;
          const py = originY + (y + 1) * cellH;
          const bgRgb = rgbOf(a.bg);
          const label = `block seam (${x},${y})|(${x},${y + 1})`;
          for (
            let px = originX + x * cellW;
            px < originX + (x + 1) * cellW;
            px++
          ) {
            if (py - 1 < 0 || py + 1 >= height) continue;
            const up = pixelAt(px, py - 1);
            const mid = pixelAt(px, py);
            const down = pixelAt(px, py + 1);
            if (
              !sameRgb(up, bgRgb) && !sameRgb(down, bgRgb) &&
              sameRgb(mid, bgRgb)
            ) {
              if (seamFailures.length < 10) {
                seamFailures.push(
                  `${label} gap at (${px},${py}) ${
                    toHex(mid[0], mid[1], mid[2])
                  } == bg ${a.bg}`,
                );
              }
              break;
            }
          }
        }
      }
    }

    return { dominants, inkPresent, seamFailures, seamsChecked };
  }, {
    originX: layout.originX,
    originY: layout.originY,
    cellW: layout.cellW,
    cellH: layout.cellH,
    cols,
    rows,
    expectedCells,
    checkSeams,
  });
}

// Per-cell dominant-colour / foreground-ink comparison against one expected
// grid. Returns how many cells were compared. Failures are prefixed with the
// state name so an aggregated list still says which screen was wrong.
function compareGrid(result, step, expected, analysis) {
  const cols = expected.cols;
  const expectedCells = expected.cells ?? [];
  let compared = 0;
  let cellFailures = 0;
  let inkFailures = 0;
  for (let i = 0; i < expectedCells.length; i++) {
    const cell = expectedCells[i];
    const x = i % cols;
    const y = Math.floor(i / cols);
    const dominant = analysis.dominants[i];
    compared++;
    let message = null;
    if (cell.ch === " " && cell.bg) {
      if (dominant !== cell.bg.toLowerCase()) {
        message =
          `(${x},${y}) dominant ${dominant}, expected bg ${cell.bg} / fg ${cell.fg} / ch ' '`;
      }
    } else if (cell.bg && cell.fg) {
      const bg = cell.bg.toLowerCase();
      const fg = cell.fg.toLowerCase();
      if (dominant !== bg && dominant !== fg) {
        message =
          `(${x},${y}) dominant ${dominant}, expected bg ${cell.bg} / fg ${cell.fg} / ch '${cell.ch}'`;
      }
    }
    if (message && cellFailures < 25) {
      cellFailures++;
      fail(result, `${step}: ${message}`);
    }
    if (
      cell.ink === true && cell.bg && cell.fg && cell.bg !== cell.fg &&
      analysis.inkPresent[i] === false && inkFailures < 25
    ) {
      inkFailures++;
      fail(
        result,
        `${step}: (${x},${y}) no foreground ink for ch '${cell.ch}' (bg ${cell.bg} / fg ${cell.fg})`,
      );
    }
  }
  return compared;
}

// Takes a screenshot, waits for the next expected snapshot, then compares the
// canvas against it. Returns the number of cells compared (0 if no snapshot).
async function snapshotStep(page, layout, result, step) {
  await screenshot(page, step);
  const expected = await awaitSnapshot();
  if (!expected) {
    fail(result, `${step}: no expected-<rev>.json snapshot arrived`);
    return 0;
  }
  if (expected.cols !== layout.cols || expected.rows !== layout.rows) {
    // cols/rows come from the grid itself; nothing to compare against a
    // different geometry.
    fail(
      result,
      `${step}: snapshot grid ${expected.cols}x${expected.rows} does not match ${layout.cols}x${layout.rows}`,
    );
    return 0;
  }
  const analysis = await analyzeCanvas(page, layout, expected, false);
  return compareGrid(result, step, expected, analysis);
}

async function main() {
  const expected = JSON.parse(readFileSync(expectedPath, "utf8"));
  const result = {
    ok: true,
    failures: [],
    titles: [],
    cellsChecked: 0,
    seamsChecked: 0,
    snapshots: { load: 0, click: 0, drag: 0, dropdown: 0 },
  };

  const browser = await chromium.launch({ headless: true });
  try {
    const page = await browser.newPage({
      viewport: { width: 1280, height: 800 },
      deviceScaleFactor: 1.25,
    });
    await page.goto(accessUrl);
    await page.waitForFunction(
      () =>
        globalThis.turboTuiProbe &&
        globalThis.turboTuiProbe.status() === "connected",
      null,
      { timeout: 20_000 },
    );
    await page.waitForTimeout(900);

    const layout = await page.evaluate(() => globalThis.turboTuiProbe.layout());
    result.titles = await page.evaluate(() =>
      globalThis.turboTuiProbe.titles()
    );
    const wm = await readWm(page);
    layout.cols = expected.cols;
    layout.rows = expected.rows;
    result.layout = layout;
    result.wm = wm;

    // ── Load ──────────────────────────────────────────────────────────────
    const loaded = await analyzeCanvas(page, layout, expected, true);
    result.seamsChecked = loaded.seamsChecked;
    for (const seam of loaded.seamFailures) fail(result, `load: ${seam}`);
    result.cellsChecked = compareGrid(result, "load", expected, loaded);
    result.snapshots.load = result.cellsChecked;
    await screenshot(page, "load");

    // ── Click-to-front ────────────────────────────────────────────────────
    const windows = Array.isArray(wm.windows) ? wm.windows : [];
    if (windows.length === 0) {
      fail(result, "no windows in wm snapshot");
    } else {
      const lowest = windows.reduce((a, b) => (b.z < a.z ? b : a));
      const point = await cellToPage(
        page,
        lowest.bounds.x + 5,
        lowest.bounds.y,
      );
      lastRev = await awaitStableRev();
      await page.mouse.move(point.x, point.y);
      await page.mouse.down();
      await page.mouse.up();
      await page.waitForTimeout(500);
      const afterClick = await readWm(page);
      const clicked = (afterClick.windows ?? []).find((w) =>
        w.id === lowest.id
      );
      const maxZ = Math.max(
        ...(afterClick.windows ?? []).map((w) => w.z),
      );
      const clickOk = Boolean(clicked) && clicked.focused === true &&
        clicked.z === maxZ;
      result.click = {
        ok: clickOk,
        id: lowest.id,
        z: clicked ? clicked.z : -1,
        maxZ,
        focused: Boolean(clicked) && clicked.focused === true,
      };
      if (!clickOk) {
        fail(
          result,
          `click-to-front failed for window ${lowest.id}: ${
            JSON.stringify(result.click)
          }`,
        );
      }
      result.snapshots.click = await snapshotStep(
        page,
        layout,
        result,
        "click",
      );

      // ── Title drag ────────────────────────────────────────────────────
      const afterClickWindows = afterClick.windows ?? [];
      const dragCandidates = afterClickWindows.filter((w) => !w.focused);
      const draggable = dragCandidates.length > 0
        ? dragCandidates.reduce((a, b) => (b.z < a.z ? b : a))
        : null;
      if (!draggable) {
        fail(result, "no non-focused window to drag");
      } else {
        const before = {
          x: draggable.bounds.x,
          y: draggable.bounds.y,
          width: draggable.bounds.width,
          height: draggable.bounds.height,
        };
        const start = await cellToPage(page, before.x + 5, before.y);
        lastRev = await awaitStableRev();
        await page.mouse.move(start.x, start.y);
        await page.mouse.down();
        const steps = 4;
        for (let step = 1; step <= steps; step++) {
          const dx = (2 * step) / steps;
          const dy = (1 * step) / steps;
          const dragPoint = await cellToPage(
            page,
            before.x + 5 + dx,
            before.y + dy,
          );
          await page.mouse.move(dragPoint.x, dragPoint.y);
          await page.waitForTimeout(40);
        }
        await page.mouse.up();
        await page.waitForTimeout(500);
        const afterDrag = await readWm(page);
        const moved = (afterDrag.windows ?? []).find((w) =>
          w.id === draggable.id
        );
        const expectedBounds = {
          x: before.x + 2,
          y: before.y + 1,
          width: before.width,
          height: before.height,
        };
        const afterBounds = moved
          ? {
            x: moved.bounds.x,
            y: moved.bounds.y,
            width: moved.bounds.width,
            height: moved.bounds.height,
          }
          : null;
        const dragOk = Boolean(afterBounds) &&
          afterBounds.x === expectedBounds.x &&
          afterBounds.y === expectedBounds.y &&
          afterBounds.width === expectedBounds.width &&
          afterBounds.height === expectedBounds.height;
        result.drag = {
          ok: dragOk,
          id: draggable.id,
          before,
          after: afterBounds,
          expected: expectedBounds,
        };
        if (!dragOk) {
          fail(
            result,
            `title drag failed for window ${draggable.id}: ${
              JSON.stringify(result.drag)
            }`,
          );
        }
        result.snapshots.drag = await snapshotStep(
          page,
          layout,
          result,
          "drag",
        );
      }
    }

    // ── Dropdown open ─────────────────────────────────────────────────────
    const fileMenu = await cellToPage(page, 2, 0);
    lastRev = await awaitStableRev();
    await page.mouse.move(fileMenu.x, fileMenu.y);
    await page.mouse.down();
    await page.mouse.up();
    await page.waitForTimeout(500);
    result.snapshots.dropdown = await snapshotStep(
      page,
      layout,
      result,
      "dropdown",
    );
    await page.keyboard.press("Escape");
    await page.waitForTimeout(300);
  } finally {
    await browser.close();
  }

  return result;
}

let result;
try {
  result = await main();
} catch (error) {
  const message = error instanceof Error ? error.message : String(error);
  writeResult({
    ok: false,
    failures: [message],
    titles: [],
    cellsChecked: 0,
    seamsChecked: 0,
    snapshots: { load: 0, click: 0, drag: 0, dropdown: 0 },
  });
  process.exit(1);
}
writeResult(result);
if (!result.ok) process.exit(1);
