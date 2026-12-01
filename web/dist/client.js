// turbo-tui browser client — protocol v1 (see docs/ADR-dual-ui.md).
//
// One classic script: WebSocket transport, a Canvas 2D renderer for the
// semantic display list and normalized input back to the host. No framework,
// no modules, no external requests, so the host can serve it with a strict
// `default-src 'self'` policy.
"use strict";

(function main() {
  // ── Protocol constants ──────────────────────────────────────────────────
  const PROTOCOL = 1;
  const TOKEN_KEY = "turbo-tui.token";
  const PING_MS = 2000;
  const BLINK_MS = 530;
  const BACKOFF_MIN = 250;
  const BACKOFF_MAX = 8000;
  const FONT_STACK =
    'ui-monospace, SFMono-Regular, Menlo, Consolas, "DejaVu Sans Mono", monospace';

  // Classic VGA palette: close to the colours Turbo Vision was designed for.
  const NAMED_COLORS = {
    black: "#000000",
    red: "#aa0000",
    green: "#00aa00",
    yellow: "#aa5500",
    blue: "#0000aa",
    magenta: "#aa00aa",
    cyan: "#00aaaa",
    gray: "#aaaaaa",
    dark_gray: "#555555",
    light_red: "#ff5555",
    light_green: "#55ff55",
    light_yellow: "#ffff55",
    light_blue: "#5555ff",
    light_magenta: "#ff55ff",
    light_cyan: "#55ffff",
    white: "#ffffff",
  };

  // Named colours accepted by the theme JSON (`Color` names in Rust).
  const SKIN_NAMED = {
    black: "#000000",
    blue: "#0000aa",
    green: "#00aa00",
    cyan: "#00aaaa",
    red: "#aa0000",
    magenta: "#aa00aa",
    yellow: "#aaaa00",
    gray: "#aaaaaa",
    grey: "#aaaaaa",
    lightgray: "#aaaaaa",
    lightgrey: "#aaaaaa",
    darkgray: "#555555",
    darkgrey: "#555555",
    lightblue: "#5555ff",
    lightgreen: "#55ff55",
    lightcyan: "#55ffff",
    lightred: "#ff5555",
    lightmagenta: "#ff55ff",
    lightyellow: "#ffff55",
    white: "#ffffff",
  };

  const SERIES_COLORS = [
    "#55ff55",
    "#55ffff",
    "#ff55ff",
    "#ffff55",
    "#ffaa55",
    "#aaaaff",
    "#ffffff",
    "#aaaaaa",
  ];
  const DEFAULT_SERIES_COLORS = SERIES_COLORS.slice();

  const NAMED_KEY_CODES = {
    Enter: "enter",
    Tab: "tab",
    Backspace: "backspace",
    Escape: "esc",
    Delete: "delete",
    Insert: "insert",
    Home: "home",
    End: "end",
    PageUp: "page_up",
    PageDown: "page_down",
    ArrowUp: "up",
    ArrowDown: "down",
    ArrowLeft: "left",
    ArrowRight: "right",
  };

  // Shortcuts the page cannot intercept (or must leave to the browser).
  // Ctrl+V and Meta+V are listed because the paste event covers them.
  const RESERVED_CTRL = new Set([
    "r",
    "w",
    "t",
    "n",
    "l",
    "q",
    "s",
    "o",
    "p",
    "h",
    "j",
    "g",
    "u",
    "i",
    "f",
    "d",
    "v",
    "+",
    "-",
    "=",
    "0",
    "1",
    "2",
    "3",
    "4",
    "5",
    "6",
    "7",
    "8",
    "9",
    "Tab",
  ]);

  const STATUS_LABELS = {
    idle: "offline",
    connecting: "connecting",
    connected: "connected",
    reconnecting: "reconnecting",
    offline: "offline",
    error: "error",
  };

  const GADGET_GLYPHS = {
    close: "×",
    zoom: "□",
    depth: "_",
    size: "◢",
    arrow: "▲",
  };

  // ── Theme (defensive defaults, overlaid from the optional skin) ─────────
  function defaultTheme() {
    return {
      desktopBg: "#181818",
      textFg: "#aaaaaa",
      textBg: "#000000",
      frameActiveBg: "#0000aa",
      frameInactiveBg: "#555555",
      frameActiveFg: "#ffffff",
      frameInactiveFg: "#aaaaaa",
      titleActiveFg: "#ffffff",
      titleActiveBg: "#0000aa",
      titleInactiveFg: "#aaaaaa",
      titleInactiveBg: "#000055",
      titleDraggingFg: "#ffff55",
      titleDraggingBg: "#0000aa",
      gadgetFg: "#55ff55",
      gadgetInactiveFg: "#aaaaaa",
      gadgetHoverFg: "#000000",
      gadgetHoverBg: "#ffffff",
      gadgetPressedFg: "#ffffff",
      gadgetPressedBg: "#000000",
      gadgetClose: "[■]",
      gadgetZoom: "□",
      gadgetDepth: "_",
      gadgetSize: "◢",
      scrollTrack: "#3a3a3a",
      scrollArrow: "#cccccc",
      scrollArrowInactive: "#888888",
      scrollThumb: "#aaaaaa",
      scrollThumbHover: "#ffffff",
      scrollThumbInactive: "#777777",
      chartBg: "#0e1116",
      chartGrid: "#2c3440",
      chartAxis: "#6d7888",
      chartLabel: "#c8d0dc",
      gaugeTrack: "#2c3440",
      warning: "#ffaa00",
      critical: "#ff4444",
      ok: "#55cc88",
      cursor: "#ffffff",
      focusRing: "#6688bb",
      bevelFace: "#aaaaaa",
      bevelLight: "#ffffff",
      bevelDark: "#555555",
    };
  }

  const theme = defaultTheme();

  // ── DOM ─────────────────────────────────────────────────────────────────
  const els = {
    form: document.getElementById("connect-form"),
    token: document.getElementById("token"),
    connect: document.getElementById("connect"),
    disconnect: document.getElementById("disconnect"),
    status: document.getElementById("status"),
    role: document.getElementById("role"),
    peer: document.getElementById("peer"),
    stats: document.getElementById("stats"),
    banner: document.getElementById("banner"),
    stage: document.getElementById("stage"),
    screen: document.getElementById("screen"),
    scene: document.createElement("canvas"),
    readonly: document.getElementById("readonly"),
    wmstrip: document.getElementById("wmstrip"),
  };

  const ctx = els.screen.getContext("2d");
  const sceneCtx = els.scene.getContext("2d");
  if (!ctx || !sceneCtx) {
    els.banner.textContent = "Canvas 2D is not available in this browser.";
    els.banner.hidden = false;
    return;
  }

  // ── Client state ────────────────────────────────────────────────────────
  const state = {
    socket: null,
    token: "",
    status: "idle",
    role: "viewer",
    myId: null,
    holder: null,
    readOnly: false,
    fatal: false,
    manualStop: false,
    hasSession: false,
    session: "",
    renderer: "cell",
    schemaVersion: 0,
    capabilities: [],
    base: { width: 8, height: 16 },
    desktop: { cols: 0, rows: 0 },
    wm: { windows: [], focus: null, controller: null },
    layers: new Map(),
    skin: undefined,
    cursor: null,
    lastSeq: -1,
    snapshotApplied: false,
    clientSeq: 0,
    interaction: null,
    linkHits: [],
    titleRuns: [],
    paintErrors: [],
    keyFocused: true,
    rtt: null,
    bytes: 0,
    messages: 0,
    pingTimer: 0,
    reconnectTimer: 0,
    reconnectAttempts: 0,
    viewportKey: "",
  };

  // First-connection phases, logged once per socket. Never contains the token
  // or any session state; it exists to make a slow first paint measurable.
  const timing = { connectingFrom: 0 };
  let timingLogged = false;

  // Everything below is measured in **device pixels** (canvas backing store),
  // never in CSS pixels: cell edges are integers there, which is the only way
  // two adjacent cells can never leave an anti-aliased seam between them.
  const layout = {
    cssW: 1,
    cssH: 1,
    // CSS -> device factors (the canvas backing store may round the size).
    sx: 1,
    sy: 1,
    dpr: 1,
    // Representative base-pixel -> device-pixel factor (min of the two axes).
    k: 1,
    scaleX: 1,
    scaleY: 1,
    cellW: 8,
    cellH: 16,
    originX: 0,
    originY: 0,
    fontPx: 13,
    bw: 1,
    bh: 1,
  };

  const encoder = new TextEncoder();
  const segmenter = typeof Intl !== "undefined" &&
      typeof Intl.Segmenter === "function"
    ? new Intl.Segmenter("en", { granularity: "grapheme" })
    : null;

  let blinkOn = true;
  let paintQueued = false;
  let moveQueued = false;
  let pendingMove = null;
  let pressed = null;
  let suppressClick = false;
  let wheelAccum = 0;

  // ── Colour handling ─────────────────────────────────────────────────────
  function clampByte(value) {
    const n = Number.isFinite(value) ? Math.round(value) : 0;
    return Math.max(0, Math.min(255, n));
  }

  function rgbHex(r, g, b) {
    return `#${((1 << 24) | (r << 16) | (g << 8) | b).toString(16).slice(1)}`;
  }

  function buildPalette256() {
    const base = [
      "#000000",
      "#aa0000",
      "#00aa00",
      "#aa5500",
      "#0000aa",
      "#aa00aa",
      "#00aaaa",
      "#aaaaaa",
      "#555555",
      "#ff5555",
      "#55ff55",
      "#ffff55",
      "#5555ff",
      "#ff55ff",
      "#55ffff",
      "#ffffff",
    ];
    const steps = [0, 95, 135, 175, 215, 255];
    for (let r = 0; r < 6; r++) {
      for (let g = 0; g < 6; g++) {
        for (let b = 0; b < 6; b++) {
          base.push(rgbHex(steps[r], steps[g], steps[b]));
        }
      }
    }
    for (let i = 0; i < 24; i++) {
      const v = 8 + i * 10;
      base.push(rgbHex(v, v, v));
    }
    return base;
  }

  const PALETTE_256 = buildPalette256();

  function parseHex(value) {
    if (typeof value !== "string") return null;
    const text = value.trim();
    const match = /^#?([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(text);
    if (match) {
      const hex = match[1];
      if (hex.length === 3) {
        return `#${hex[0]}${hex[0]}${hex[1]}${hex[1]}${hex[2]}${hex[2]}`
          .toLowerCase();
      }
      return `#${hex}`.toLowerCase();
    }
    return SKIN_NAMED[text.toLowerCase()] ?? null;
  }

  function shade(hex, amount) {
    if (typeof hex !== "string" || !/^#[0-9a-f]{6}$/i.test(hex)) {
      return "#888888";
    }
    const n = Number.parseInt(hex.slice(1), 16);
    const r = (n >> 16) & 255;
    const g = (n >> 8) & 255;
    const b = n & 255;
    const f = (v) => {
      const out = amount >= 0 ? v + (255 - v) * amount : v * (1 + amount);
      return clampByte(out);
    };
    return rgbHex(f(r), f(g), f(b));
  }

  function wireColor(color, fallback) {
    if (!color || typeof color !== "object") return fallback;
    if (color.kind === "reset") return fallback;
    if (color.kind === "named") return NAMED_COLORS[color.name] ?? fallback;
    if (color.kind === "rgb") {
      return rgbHex(clampByte(color.r), clampByte(color.g), clampByte(color.b));
    }
    if (color.kind === "indexed") {
      return PALETTE_256[clampByte(color.index)] ?? fallback;
    }
    return fallback;
  }

  // ── Skin overlay (all keys optional) ────────────────────────────────────
  function bgOf(node) {
    return node && typeof node === "object" ? parseHex(node.bg) : null;
  }

  function fgOf(node) {
    return node && typeof node === "object" ? parseHex(node.fg) : null;
  }

  function applySkin(skin) {
    Object.assign(theme, defaultTheme());
    if (!skin || typeof skin !== "object") return;

    const desktop = skin.desktop;
    if (desktop && typeof desktop === "object") {
      theme.desktopBg = parseHex(desktop.bg) ?? theme.desktopBg;
    }

    const win = skin.window;
    if (win && typeof win === "object") {
      theme.frameActiveBg = bgOf(win.frame_active) ?? theme.frameActiveBg;
      theme.frameInactiveBg = bgOf(win.frame_inactive) ??
        theme.frameInactiveBg;
      theme.frameActiveFg = fgOf(win.frame_active) ?? theme.frameActiveFg;
      theme.frameInactiveFg = fgOf(win.frame_inactive) ??
        theme.frameInactiveFg;
      theme.titleActiveFg = fgOf(win.title_active) ?? theme.titleActiveFg;
      theme.titleActiveBg = bgOf(win.title_active) ?? theme.titleActiveBg;
      theme.titleInactiveFg = fgOf(win.title_inactive) ??
        theme.titleInactiveFg;
      theme.titleInactiveBg = bgOf(win.title_inactive) ??
        theme.titleInactiveBg;
      theme.titleDraggingFg = fgOf(win.frame_dragging) ?? theme.titleDraggingFg;
      theme.titleDraggingBg = bgOf(win.frame_dragging) ?? theme.titleDraggingBg;
      theme.textFg = fgOf(win.interior) ?? theme.textFg;
      theme.textBg = bgOf(win.interior) ?? theme.textBg;
      theme.gadgetFg = fgOf(win.close_button) ?? theme.gadgetFg;
      theme.gadgetInactiveFg = fgOf(win.close_button_inactive) ??
        theme.gadgetInactiveFg;
      theme.gadgetHoverFg = fgOf(win.close_button_hover) ?? theme.gadgetHoverFg;
      theme.gadgetHoverBg = bgOf(win.close_button_hover) ?? theme.gadgetHoverBg;
      if (typeof win.close_button_text === "string") {
        theme.gadgetClose = win.close_button_text;
      }
      if (typeof win.minimize_button_text === "string") {
        theme.gadgetDepth = win.minimize_button_text;
      }
      if (typeof win.maximize_button_text === "string") {
        theme.gadgetZoom = win.maximize_button_text;
      }
      if (typeof win.resize_grip_char === "string") {
        theme.gadgetSize = win.resize_grip_char;
      }
      // Charts are data ops, not rasterised cells, so their background is the
      // window interior they sit on.
      theme.chartBg = bgOf(win.interior) ?? theme.chartBg;
    }

    const chart = skin.chart;
    if (chart && typeof chart === "object") {
      theme.chartGrid = fgOf(chart.grid) ?? theme.chartGrid;
      theme.chartLabel = fgOf(chart.label) ?? theme.chartLabel;
      const series = Array.isArray(chart.series)
        ? chart.series.map((style) => fgOf(style)).filter(Boolean)
        : [];
      SERIES_COLORS.splice(
        0,
        SERIES_COLORS.length,
        ...(series.length > 0 ? series : DEFAULT_SERIES_COLORS),
      );
    }

    const scroll = skin.scrollbar;
    if (scroll && typeof scroll === "object") {
      theme.scrollTrack = bgOf(scroll.track) ?? theme.scrollTrack;
      theme.scrollThumb = bgOf(scroll.thumb) ?? theme.scrollThumb;
      theme.scrollArrow = bgOf(scroll.arrows) ?? theme.scrollArrow;
      theme.scrollThumbHover = bgOf(scroll.thumb_hover) ??
        theme.scrollThumbHover;
      theme.scrollThumbInactive = bgOf(scroll.thumb_inactive) ??
        theme.scrollThumbInactive;
      theme.scrollArrowInactive = bgOf(scroll.arrows_inactive) ??
        theme.scrollArrowInactive;
    }
  }

  // ── Small helpers ───────────────────────────────────────────────────────
  function num(value) {
    return Number.isFinite(value) ? value : 0;
  }

  function clamp(value, lo, hi) {
    return Math.max(lo, Math.min(hi, value));
  }

  function clampInt(value, lo, hi) {
    const n = Number.isFinite(value) ? Math.round(value) : lo;
    return Math.max(lo, Math.min(hi, n));
  }

  function truncate(text, max) {
    return text.length <= max
      ? text
      : `${text.slice(0, Math.max(0, max - 1))}…`;
  }

  function messageOf(error) {
    return error instanceof Error ? error.message : String(error);
  }

  // Per-connection phase durations, rounded to a tenth of a millisecond.
  function sinceMs(start) {
    return Math.round((performance.now() - start) * 10) / 10;
  }

  function randomId() {
    const bytes = new Uint8Array(6);
    if (globalThis.crypto && globalThis.crypto.getRandomValues) {
      globalThis.crypto.getRandomValues(bytes);
    } else {
      for (let i = 0; i < bytes.length; i++) {
        bytes[i] = Math.floor(Math.random() * 256);
      }
    }
    return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
  }

  // ── Layout and canvas sizing ────────────────────────────────────────────
  function layoutNow() {
    const rect = els.screen.getBoundingClientRect();
    const dpr = Math.max(0.5, globalThis.devicePixelRatio || 1);
    const cssW = Math.max(1, rect.width);
    const cssH = Math.max(1, rect.height);
    const bw = Math.max(1, Math.round(cssW * dpr));
    const bh = Math.max(1, Math.round(cssH * dpr));

    if (els.screen.width !== bw) els.screen.width = bw;
    if (els.screen.height !== bh) els.screen.height = bh;
    if (els.scene.width !== bw) els.scene.width = bw;
    if (els.scene.height !== bh) els.scene.height = bh;

    layout.cssW = cssW;
    layout.cssH = cssH;
    layout.dpr = dpr;
    layout.bw = bw;
    layout.bh = bh;
    // The backing store may be rounded; these factors are what the pointer
    // mapping uses so a click is measured on the same grid as the paint.
    layout.sx = bw / cssW;
    layout.sy = bh / cssH;

    computeFit();
    updatePeerLine();

    const key = viewportKey();
    if (state.hasSession && key !== state.viewportKey) {
      state.viewportKey = key;
      sendResize();
    }
    schedulePaint();
  }

  function computeFit() {
    if (
      !state.hasSession || state.desktop.cols <= 0 || state.desktop.rows <= 0
    ) {
      layout.k = 1;
      layout.scaleX = 1;
      layout.scaleY = 1;
      layout.cellW = state.base.width;
      layout.cellH = state.base.height;
      layout.originX = 0;
      layout.originY = 0;
      layout.fontPx = 13;
      return;
    }
    const bm = state.base;
    const cols = state.desktop.cols;
    const rows = state.desktop.rows;
    // Letterbox the desktop inside the viewport, measured in device pixels.
    const fit = Math.min(
      layout.bw / (cols * bm.width),
      layout.bh / (rows * bm.height),
    );
    // Integer cell metrics are the seam guarantee: every cell edge is a whole
    // device pixel, so two cells painted next to each other cannot leave a
    // gap, and text can be snapped to the same grid.
    layout.cellW = Math.max(1, Math.floor(bm.width * fit));
    layout.cellH = Math.max(1, Math.floor(bm.height * fit));
    layout.originX = Math.floor((layout.bw - cols * layout.cellW) / 2);
    layout.originY = Math.floor((layout.bh - rows * layout.cellH) / 2);
    layout.scaleX = layout.cellW / bm.width;
    layout.scaleY = layout.cellH / bm.height;
    layout.k = Math.max(0.001, Math.min(layout.scaleX, layout.scaleY));
    layout.fontPx = Math.max(2, Math.round(layout.cellH * 0.82));
  }

  function viewportCells() {
    if (state.desktop.cols <= 0 || state.desktop.rows <= 0) {
      return { cols: 0, rows: 0 };
    }
    const cols = clampInt(
      Math.floor(layout.bw / Math.max(1, layout.cellW)),
      1,
      state.desktop.cols,
    );
    const rows = clampInt(
      Math.floor(layout.bh / Math.max(1, layout.cellH)),
      1,
      state.desktop.rows,
    );
    return { cols, rows };
  }

  function viewportKey() {
    const v = viewportCells();
    return `${v.cols}x${v.rows}`;
  }

  // ── Geometry: session base pixels -> device pixels ──────────────────────
  // Despite the historical names, both helpers return canvas backing-store
  // pixels (no CSS transform is applied when painting).
  function cssX(basePx) {
    return layout.originX + basePx * layout.scaleX;
  }

  function cssY(basePx) {
    return layout.originY + basePx * layout.scaleY;
  }

  function layerBase(layer) {
    const origin = layer && layer.origin ? layer.origin : {};
    const cell = origin.cell || {};
    const offset = origin.offset || {};
    return {
      x: num(cell.x) * state.base.width + num(offset.x),
      y: num(cell.y) * state.base.height + num(offset.y),
    };
  }

  function rectFromBase(base, rect) {
    const r = rect && typeof rect === "object" ? rect : {};
    const x0 = Math.round(cssX(base.x + num(r.x)));
    const y0 = Math.round(cssY(base.y + num(r.y)));
    const x1 = Math.round(cssX(base.x + num(r.x) + num(r.width)));
    const y1 = Math.round(cssY(base.y + num(r.y) + num(r.height)));
    return {
      x0,
      y0,
      x1,
      y1,
      w: Math.max(0, x1 - x0),
      h: Math.max(0, y1 - y0),
    };
  }

  function paintRect(c, rect, color) {
    if (rect.w <= 0 || rect.h <= 0 || !color) return;
    c.fillStyle = color;
    c.fillRect(rect.x0, rect.y0, rect.w, rect.h);
  }

  function fontSpec(bold, italic, size) {
    return `${italic ? "italic " : ""}${
      bold ? "700 " : ""
    }${size}px ${FONT_STACK}`;
  }

  // ── Text metrics ────────────────────────────────────────────────────────
  function cellWidth(glyph) {
    const cp = glyph.codePointAt(0) ?? 32;
    if (cp < 32) return 1;
    if (glyph.length > 1) return 1;
    const wide = cp >= 0x1100 && (
      cp <= 0x115f ||
      cp === 0x2329 ||
      cp === 0x232a ||
      (cp >= 0x2e80 && cp <= 0xa4cf && cp !== 0x303f) ||
      (cp >= 0xac00 && cp <= 0xd7a3) ||
      (cp >= 0xf900 && cp <= 0xfaff) ||
      (cp >= 0xfe10 && cp <= 0xfe19) ||
      (cp >= 0xfe30 && cp <= 0xfe6f) ||
      (cp >= 0xff00 && cp <= 0xff60) ||
      (cp >= 0xffe0 && cp <= 0xffe6) ||
      (cp >= 0x1f300 && cp <= 0x1f64f) ||
      (cp >= 0x1f900 && cp <= 0x1f9ff) ||
      cp >= 0x20000
    );
    return wide ? 2 : 1;
  }

  function splitCells(text) {
    const clusters = segmenter
      ? Array.from(segmenter.segment(text), (part) => part.segment)
      : Array.from(text);
    const out = [];
    for (const glyph of clusters) {
      const w = cellWidth(glyph);
      if (w === 0 && out.length > 0) {
        out[out.length - 1].g += glyph;
      } else {
        out.push({ g: glyph, w: Math.max(1, w) });
      }
    }
    return out;
  }

  // ── Ops ─────────────────────────────────────────────────────────────────
  // ── Cell-aligned glyph geometry ─────────────────────────────────────────
  // Block and box-drawing characters must cover their whole cell: a font's
  // ink box is smaller than the cell and its advance width is not the cell
  // width, so drawing them with fillText leaves a visible seam between two
  // adjacent cells. These are painted as rectangles snapped to the same
  // integer grid the cells use.
  const BOX_SEGMENTS = {
    "─": [1, 1, 0, 0],
    "━": [2, 2, 0, 0],
    "│": [0, 0, 1, 1],
    "┃": [0, 0, 2, 2],
    "┄": [1, 1, 0, 0],
    "┅": [2, 2, 0, 0],
    "┆": [0, 0, 1, 1],
    "┇": [0, 0, 2, 2],
    "┈": [1, 1, 0, 0],
    "┉": [2, 2, 0, 0],
    "┊": [0, 0, 1, 1],
    "┋": [0, 0, 2, 2],
    "┌": [0, 1, 0, 1],
    "┍": [0, 1, 0, 2],
    "┎": [0, 2, 0, 1],
    "┏": [0, 2, 0, 2],
    "┐": [1, 0, 0, 1],
    "┑": [1, 0, 0, 2],
    "┒": [2, 0, 0, 1],
    "┓": [2, 0, 0, 2],
    "└": [0, 1, 1, 0],
    "┕": [0, 1, 2, 0],
    "┖": [0, 2, 1, 0],
    "┗": [0, 2, 2, 0],
    "┘": [1, 0, 1, 0],
    "┙": [1, 0, 2, 0],
    "┚": [2, 0, 1, 0],
    "┛": [2, 0, 2, 0],
    "├": [0, 1, 1, 1],
    "┝": [0, 2, 1, 1],
    "┞": [0, 1, 2, 1],
    "┟": [0, 1, 1, 2],
    "┠": [0, 1, 2, 2],
    "┡": [0, 2, 1, 2],
    "┢": [0, 2, 2, 1],
    "┣": [0, 2, 2, 2],
    "┤": [1, 0, 1, 1],
    "┥": [2, 0, 1, 1],
    "┦": [1, 0, 2, 1],
    "┧": [1, 0, 1, 2],
    "┨": [1, 0, 2, 2],
    "┩": [2, 0, 1, 2],
    "┪": [2, 0, 2, 1],
    "┫": [2, 0, 2, 2],
    "┬": [1, 1, 0, 1],
    "┭": [2, 1, 0, 1],
    "┮": [1, 2, 0, 1],
    "┯": [1, 1, 0, 2],
    "┰": [2, 2, 0, 1],
    "┱": [2, 1, 0, 2],
    "┲": [1, 2, 0, 2],
    "┳": [2, 2, 0, 2],
    "┴": [1, 1, 1, 0],
    "┵": [2, 1, 1, 0],
    "┶": [1, 2, 1, 0],
    "┷": [1, 1, 2, 0],
    "┸": [2, 2, 1, 0],
    "┹": [2, 1, 2, 0],
    "┺": [1, 2, 2, 0],
    "┻": [2, 2, 2, 0],
    "┼": [1, 1, 1, 1],
    "┽": [2, 1, 1, 1],
    "┾": [1, 2, 1, 1],
    "┿": [1, 1, 2, 1],
    "╀": [1, 1, 1, 2],
    "╁": [2, 2, 1, 1],
    "╂": [1, 1, 2, 2],
    "╃": [2, 1, 1, 2],
    "╄": [1, 2, 1, 2],
    "╅": [2, 1, 2, 1],
    "╆": [1, 2, 2, 1],
    "╇": [2, 2, 1, 2],
    "╈": [2, 2, 2, 1],
    "╉": [1, 2, 2, 2],
    "╊": [2, 1, 2, 2],
    "╋": [2, 2, 2, 2],
    "═": [2, 2, 0, 0],
    "║": [0, 0, 2, 2],
    "╒": [0, 2, 0, 1],
    "╓": [0, 1, 0, 2],
    "╔": [0, 2, 0, 2],
    "╕": [2, 0, 0, 1],
    "╖": [1, 0, 0, 2],
    "╗": [2, 0, 0, 2],
    "╘": [0, 2, 1, 0],
    "╙": [0, 1, 2, 0],
    "╚": [0, 2, 2, 0],
    "╛": [2, 0, 1, 0],
    "╜": [1, 0, 2, 0],
    "╝": [2, 0, 2, 0],
    "╞": [0, 2, 1, 1],
    "╟": [0, 1, 2, 2],
    "╠": [0, 2, 2, 2],
    "╡": [2, 0, 1, 1],
    "╢": [1, 0, 2, 2],
    "╣": [2, 0, 2, 2],
    "╤": [1, 1, 0, 2],
    "╥": [2, 2, 0, 1],
    "╦": [2, 2, 0, 2],
    "╧": [1, 1, 2, 0],
    "╨": [2, 2, 1, 0],
    "╩": [2, 2, 2, 0],
    "╪": [2, 2, 0, 1],
    "╫": [1, 1, 2, 2],
    "╬": [2, 2, 2, 2],
    "╭": [0, 1, 0, 1],
    "╮": [1, 0, 0, 1],
    "╯": [1, 0, 1, 0],
    "╰": [0, 1, 1, 0],
    "╴": [1, 0, 0, 0],
    "╵": [0, 0, 1, 0],
    "╶": [0, 1, 0, 0],
    "╷": [0, 0, 0, 1],
    "╸": [2, 0, 0, 0],
    "╹": [0, 0, 2, 0],
    "╺": [0, 2, 0, 0],
    "╻": [0, 0, 0, 2],
    "╼": [1, 2, 0, 0],
    "╽": [0, 0, 1, 2],
    "╾": [2, 1, 0, 0],
    "╿": [0, 0, 2, 1],
  };

  function paintBlockGlyph(c, glyph, x0, y0, x1, y1, fg) {
    const w = x1 - x0;
    const h = y1 - y0;
    if (w <= 0 || h <= 0) return false;
    const px = (fraction) => x0 + Math.round(w * fraction);
    const py = (fraction) => y0 + Math.round(h * fraction);
    const fill = (ax0, ay0, ax1, ay1) => {
      if (ax1 > ax0 && ay1 > ay0) c.fillRect(ax0, ay0, ax1 - ax0, ay1 - ay0);
    };
    const cp = glyph.codePointAt(0);
    c.fillStyle = fg;
    if (cp === 0x2588) { // █
      fill(x0, y0, x1, y1);
      return true;
    }
    if (cp === 0x2580) { // ▀
      fill(x0, y0, x1, py(0.5));
      return true;
    }
    if (cp === 0x2584) { // ▄
      fill(x0, py(0.5), x1, y1);
      return true;
    }
    if (cp >= 0x2581 && cp <= 0x2587) { // ▁..▇ lower eighths
      fill(x0, py((0x2588 - cp) / 8), x1, y1);
      return true;
    }
    if (cp >= 0x2589 && cp <= 0x258f) { // ▉..▏ left eighths
      fill(x0, y0, px((0x258f - cp + 1) / 8), y1);
      return true;
    }
    if (cp === 0x2590) { // ▐
      fill(px(0.5), y0, x1, y1);
      return true;
    }
    if (cp === 0x2594) { // ▔
      fill(x0, y0, x1, py(0.125));
      return true;
    }
    if (cp === 0x2595) { // ▕
      fill(px(0.875), y0, x1, y1);
      return true;
    }
    // Quadrants, least significant bit per corner: UL=1, UR=2, LL=4, LR=8.
    const quads = {
      0x2596: 4, // ▖
      0x2597: 8, // ▗
      0x2598: 1, // ▘
      0x2599: 13, // ▙
      0x259a: 9, // ▚
      0x259b: 7, // ▛
      0x259c: 11, // ▜
      0x259d: 2, // ▝
      0x259e: 6, // ▞
      0x259f: 14, // ▟
    };
    if (cp in quads) {
      const mask = quads[cp];
      if (mask & 1) fill(x0, y0, px(0.5), py(0.5));
      if (mask & 2) fill(px(0.5), y0, x1, py(0.5));
      if (mask & 4) fill(x0, py(0.5), px(0.5), y1);
      if (mask & 8) fill(px(0.5), py(0.5), x1, y1);
      return true;
    }
    const shade = cp === 0x2591
      ? 0.25
      : cp === 0x2592
      ? 0.5
      : cp === 0x2593
      ? 0.75
      : 0;
    if (shade > 0) {
      c.save();
      c.globalAlpha *= shade;
      c.fillStyle = fg;
      c.fillRect(x0, y0, w, h);
      c.restore();
      return true;
    }
    return false;
  }

  function paintBoxGlyph(c, glyph, x0, y0, x1, y1, fg) {
    const seg = BOX_SEGMENTS[glyph];
    if (!seg) return false;
    const t = Math.max(1, Math.round(layout.k));
    const off = t + 1;
    const cx = Math.round((x0 + x1) / 2);
    const cy = Math.round((y0 + y1) / 2);
    c.fillStyle = fg;
    const hline = (xa, xb, y, thick) => {
      if (xb <= xa) return;
      c.fillRect(xa, Math.round(y - thick / 2), xb - xa, thick);
    };
    const vline = (ya, yb, x, thick) => {
      if (yb <= ya) return;
      c.fillRect(Math.round(x - thick / 2), ya, thick, yb - ya);
    };
    const armH = (xa, xb, weight) => {
      const lo = Math.min(xa, xb);
      const hi = Math.max(xa, xb);
      if (weight === 2) {
        hline(lo, hi, cy - off, t);
        hline(lo, hi, cy + off, t);
      } else {
        hline(lo, hi, cy, t);
      }
    };
    const armV = (ya, yb, weight) => {
      const lo = Math.min(ya, yb);
      const hi = Math.max(ya, yb);
      if (weight === 2) {
        vline(lo, hi, cx - off, t);
        vline(lo, hi, cx + off, t);
      } else {
        vline(lo, hi, cx, t);
      }
    };
    const [left, right, up, down] = seg;
    const inner = (weight) => (weight === 2 ? off : 0);
    if (left) armH(x0, cx + inner(left), left);
    if (right) armH(cx - inner(right), x1, right);
    if (up) armV(y0, cy + inner(up), up);
    if (down) armV(cy - inner(down), y1, down);
    return true;
  }

  function paintGlyphGeometry(c, glyph, x0, y0, x1, y1, fg) {
    if (!glyph) return false;
    if (paintBlockGlyph(c, glyph, x0, y0, x1, y1, fg)) return true;
    if (paintBoxGlyph(c, glyph, x0, y0, x1, y1, fg)) return true;
    return false;
  }

  // ── Ops ─────────────────────────────────────────────────────────────────
  function drawOp(c, op, base) {
    // One op must never leak canvas state (a clip or a transform) into the
    // ops that follow it: a throwing handler used to hide every later layer.
    c.save();
    try {
      // A geometric op may carry the server-side clip rectangle. Painting past
      // it is what made partly off-area windows (and their charts) bleed into
      // neighbouring layers, so every op is clipped before it draws anything.
      if (op.clip) {
        const clip = rectFromBase(base, op.clip);
        if (clip.w <= 0 || clip.h <= 0) return;
        c.beginPath();
        c.rect(clip.x0, clip.y0, clip.w, clip.h);
        c.clip();
      }
      switch (op.op) {
        case "text":
          drawTextOp(c, op, base, false);
          break;
        case "link":
          drawTextOp(c, op, base, true);
          break;
        case "fill":
          drawFillOp(c, op, base);
          break;
        case "style":
          drawStyleOp(c, op, base);
          break;
        case "bevel":
          drawBevelOp(c, op, base);
          break;
        case "frame":
          drawFrameOp(c, op, base);
          break;
        case "gadget":
          drawGadgetOp(c, op, base);
          break;
        case "scrollbar":
          drawScrollbarOp(c, op, base);
          break;
        case "chart":
          drawChartOp(c, op, base);
          break;
        case "gauge":
          drawGaugeOp(c, op, base);
          break;
        default:
          // Unknown ops are ignored so a newer host cannot break this client.
          break;
      }
    } finally {
      c.restore();
    }
  }

  function drawTextOp(c, op, base, isLink) {
    const cell = op.cell && typeof op.cell === "object" ? op.cell : {};
    const style = op.style && typeof op.style === "object" ? op.style : {};
    const attrs = Array.isArray(style.attrs) ? style.attrs : [];
    const segments = splitCells(typeof op.text === "string" ? op.text : "");
    if (segments.length === 0) return;

    const bmW = state.base.width;
    const bmH = state.base.height;
    const cells = segments.reduce((n, part) => n + part.w, 0);
    const cellX = num(cell.x);
    const cellY = num(cell.y);
    const x0 = Math.round(cssX(base.x + cellX * bmW));
    const y0 = Math.round(cssY(base.y + cellY * bmH));
    const x1 = Math.round(cssX(base.x + (cellX + cells) * bmW));
    const y1 = Math.round(cssY(base.y + (cellY + 1) * bmH));
    if (x1 <= x0 || y1 <= y0) return;

    const reversed = attrs.includes("reversed");
    const hidden = attrs.includes("hidden");
    let fg = style.fg ? wireColor(style.fg, theme.textFg) : theme.textFg;
    let bg = style.bg ? wireColor(style.bg, theme.textBg) : null;
    if (reversed) {
      const swap = bg ?? theme.textBg;
      bg = fg;
      fg = swap;
    }
    const bold = attrs.includes("bold");
    const italic = attrs.includes("italic");
    const dim = attrs.includes("dim");

    c.save();
    c.beginPath();
    c.rect(x0, y0, x1 - x0, y1 - y0);
    c.clip();
    c.font = fontSpec(bold, italic, layout.fontPx);
    c.textBaseline = "middle";
    c.textAlign = "left";
    if (dim) c.globalAlpha = 0.65;

    let cursor = 0;
    for (const part of segments) {
      const left = Math.round(cssX(base.x + (cellX + cursor) * bmW));
      const right = Math.round(
        cssX(base.x + (cellX + cursor + part.w) * bmW),
      );
      const width = Math.max(1, right - left);
      if (bg) {
        c.fillStyle = bg;
        c.fillRect(left, y0, width, y1 - y0);
      }
      if (!hidden) {
        c.fillStyle = fg;
        if (!paintGlyphGeometry(c, part.g, left, y0, right, y1, fg)) {
          c.fillText(part.g, left, Math.round((y0 + y1) / 2));
        }
        const thickness = Math.max(1, Math.round((y1 - y0) * 0.07));
        if (isLink || attrs.includes("underlined")) {
          c.fillRect(left, y1 - thickness, width, thickness);
        }
        if (attrs.includes("crossed_out")) {
          c.fillRect(
            left,
            Math.round((y0 + y1) / 2),
            width,
            thickness,
          );
        }
      }
      cursor += part.w;
    }
    c.restore();

    if (isLink && typeof op.target === "string" && op.target) {
      state.linkHits.push({ x0, y0, x1, y1, target: op.target });
    }
  }

  function drawFillOp(c, op, base) {
    const rectIn = op.rect && typeof op.rect === "object" ? op.rect : {};
    const rect = rectFromBase(base, rectIn);
    if (rect.w <= 0 || rect.h <= 0) return;
    const style = op.style && typeof op.style === "object" ? op.style : {};
    const bg = style.bg ? wireColor(style.bg, null) : null;
    const fg = style.fg ? wireColor(style.fg, theme.textFg) : theme.textFg;
    paintRect(c, rect, bg);

    const ch = typeof op.ch === "string" ? op.ch : " ";
    if (ch === " " || ch === "" || ch === "\u00a0") return;

    const bmW = Math.max(1, state.base.width);
    const bmH = Math.max(1, state.base.height);
    const cols = Math.max(1, Math.ceil(num(rectIn.width) / bmW));
    const rows = Math.max(1, Math.ceil(num(rectIn.height) / bmH));
    if (cols * rows > 20000) return; // guard against a pathological op

    c.save();
    c.beginPath();
    c.rect(rect.x0, rect.y0, rect.w, rect.h);
    c.clip();
    c.fillStyle = fg;
    c.font = fontSpec(false, false, layout.fontPx);
    c.textBaseline = "middle";
    c.textAlign = "left";
    for (let row = 0; row < rows; row++) {
      const gy0 = Math.round(cssY(base.y + num(rectIn.y) + row * bmH));
      const gy1 = Math.round(cssY(base.y + num(rectIn.y) + (row + 1) * bmH));
      const gy = Math.round((gy0 + gy1) / 2);
      for (let col = 0; col < cols; col++) {
        const gx = Math.round(cssX(base.x + num(rectIn.x) + col * bmW));
        if (gx >= rect.x1) continue;
        const gx1 = Math.round(
          cssX(base.x + num(rectIn.x) + (col + 1) * bmW),
        );
        if (!paintGlyphGeometry(c, ch, gx, gy0, gx1, gy1, fg)) {
          c.fillText(ch, gx, gy);
        }
      }
    }
    c.restore();
  }

  function drawStyleOp(c, op, base) {
    const rect = rectFromBase(base, op.rect);
    if (rect.w <= 0 || rect.h <= 0) return;
    const style = op.style && typeof op.style === "object" ? op.style : {};
    const bg = style.bg ? wireColor(style.bg, null) : null;
    const fg = style.fg ? wireColor(style.fg, null) : null;
    const color = bg ?? fg;
    if (!color) return;
    // Canvas 2D cannot recolour already painted glyphs, so a style patch is
    // approximated by compositing a translucent background over the range.
    c.save();
    c.globalAlpha = bg ? 0.38 : 0.18;
    c.fillStyle = color;
    c.fillRect(rect.x0, rect.y0, rect.w, rect.h);
    c.restore();
  }

  function paintBevel(c, rect, edge, light, dark, kind) {
    const raised = kind !== "recessed";
    const topLeft = raised ? light : dark;
    const bottomRight = raised ? dark : light;
    const e = Math.max(
      1,
      Math.min(
        edge,
        Math.floor(Math.min(rect.w, rect.h) / 2) || 1,
      ),
    );
    c.fillStyle = topLeft;
    c.fillRect(rect.x0, rect.y0, rect.w, e);
    c.fillRect(rect.x0, rect.y0, e, rect.h);
    c.fillStyle = bottomRight;
    c.fillRect(rect.x0, rect.y0 + rect.h - e, rect.w, e);
    c.fillRect(rect.x0 + rect.w - e, rect.y0, e, rect.h);
  }

  function drawBevelOp(c, op, base) {
    const rect = rectFromBase(base, op.rect);
    if (rect.w <= 0 || rect.h <= 0) return;
    const edge = Math.max(1, Math.round(2 * layout.k));
    const raised = op.bevel !== "recessed";
    const face = theme.bevelFace;
    paintBevel(
      c,
      rect,
      edge,
      shade(face, 0.65),
      shade(face, -0.55),
      raised ? "raised" : "recessed",
    );
  }

  function drawGlyphCentered(c, rect, glyph, fg) {
    if (!glyph) return;
    c.fillStyle = fg;
    c.font = fontSpec(false, false, layout.fontPx);
    c.textBaseline = "middle";
    c.textAlign = "left";
    const width = c.measureText(glyph).width;
    const gx = Math.round(rect.x0 + (rect.w - width) / 2);
    const gy = Math.round((rect.y0 + rect.y1) / 2);
    c.fillText(glyph, gx, gy);
  }

  function paintGadget(c, rect, glyph, stateName, normalFg, normalBg) {
    const hover = stateName === "hover";
    const isPressed = stateName === "pressed";
    let bg = normalBg;
    let fg = normalFg;
    if (hover) {
      bg = theme.gadgetHoverBg;
      fg = theme.gadgetHoverFg;
    }
    if (isPressed) {
      bg = theme.gadgetPressedBg;
      fg = theme.gadgetPressedFg;
    }
    paintRect(c, rect, bg);
    if (hover || isPressed) {
      const edge = Math.max(1, Math.round(layout.k));
      paintBevel(
        c,
        rect,
        edge,
        shade(bg, 0.5),
        shade(bg, -0.5),
        isPressed ? "recessed" : "raised",
      );
    }
    drawGlyphCentered(c, rect, glyph, fg);
  }

  // Frame gadgets carry a text label, not one centred glyph: the terminal
  // renders the close button as `[■]` across three cells. Drawing one
  // character per cell keeps glyph presence and the cell grid aligned.
  function paintGadgetText(c, rect, text, stateName, normalFg, normalBg) {
    const chars = Array.from(typeof text === "string" ? text : "");
    const hover = stateName === "hover";
    const isPressed = stateName === "pressed";
    let bg = normalBg;
    let fg = normalFg;
    if (hover) {
      bg = theme.gadgetHoverBg;
      fg = theme.gadgetHoverFg;
    }
    if (isPressed) {
      bg = theme.gadgetPressedBg;
      fg = theme.gadgetPressedFg;
    }
    paintRect(c, rect, bg);
    if (chars.length === 0) return;
    if (hover || isPressed) {
      const edge = Math.max(1, Math.round(layout.k));
      paintBevel(
        c,
        rect,
        edge,
        shade(bg, 0.5),
        shade(bg, -0.5),
        isPressed ? "recessed" : "raised",
      );
    }
    const cells = Math.max(
      1,
      Math.round(rect.w / Math.max(1, layout.cellW)),
    );
    c.save();
    c.beginPath();
    c.rect(rect.x0, rect.y0, rect.w, rect.h);
    c.clip();
    c.fillStyle = fg;
    c.font = fontSpec(false, false, layout.fontPx);
    c.textBaseline = "middle";
    const midY = Math.round((rect.y0 + rect.y1) / 2);
    if (chars.length === cells) {
      c.textAlign = "left";
      const step = rect.w / cells;
      for (let i = 0; i < chars.length; i++) {
        c.fillText(chars[i], Math.round(rect.x0 + i * step), midY);
      }
    } else {
      c.textAlign = "center";
      c.fillText(chars.join(""), Math.round((rect.x0 + rect.x1) / 2), midY);
    }
    c.restore();
  }

  function gadgetLabel(kind) {
    const labels = {
      close: theme.gadgetClose,
      zoom: theme.gadgetZoom,
      depth: theme.gadgetDepth,
      size: theme.gadgetSize,
      arrow: GADGET_GLYPHS.arrow,
    };
    return typeof labels[kind] === "string" ? labels[kind] : "";
  }

  function gadgetState(spec, kind) {
    const map = {
      close: spec.close,
      depth: spec.minimize,
      zoom: spec.maximize,
      size: spec.resize_grip,
    };
    const value = map[kind];
    return value === "hover" || value === "pressed" ? value : "normal";
  }

  function drawFrameOp(c, op, base) {
    const spec = op.spec && typeof op.spec === "object" ? op.spec : {};
    const lay = op.layout && typeof op.layout === "object" ? op.layout : {};
    const outer = rectFromBase(base, lay.outer ?? op.rect);
    if (outer.w <= 0 || outer.h <= 0) return;

    const active = spec.active === true;
    const dragging = spec.dragging === true;
    const frameBg = active ? theme.frameActiveBg : theme.frameInactiveBg;
    let titleFg = active ? theme.titleActiveFg : theme.titleInactiveFg;
    let titleBg = active ? theme.titleActiveBg : theme.titleInactiveBg;
    if (dragging) {
      titleFg = theme.titleDraggingFg;
      titleBg = theme.titleDraggingBg;
    }

    paintRect(c, outer, frameBg);
    const titleBar = lay.title_bar ? rectFromBase(base, lay.title_bar) : null;
    if (titleBar && titleBar.w > 0 && titleBar.h > 0) {
      paintRect(c, titleBar, titleBg);
    }

    // The frame is a cell-aligned double-line box, not a multi-pixel bevel:
    // its ink stays centred inside each border cell, so the shared edge of two
    // neighbouring cells never carries a seam. It is painted after the title
    // and gadgets, skipping the cells they own.
    const bmW = Math.max(1, state.base.width);
    const bmH = Math.max(1, state.base.height);
    const frameFg = active ? theme.frameActiveFg : theme.frameInactiveFg;
    const outerCells = Math.max(
      1,
      Math.round(num(lay.outer && lay.outer.width) / bmW),
    );
    const outerRows = Math.max(
      1,
      Math.round(num(lay.outer && lay.outer.height) / bmH),
    );
    const outerBaseX = num(lay.outer && lay.outer.x);
    const outerBaseY = num(lay.outer && lay.outer.y);
    let titleRunStart = -1;
    let titleRunEnd = -1;
    const gadgetRects = [];
    let resizeRect = null;

    // Title: centred over the whole outer width, clipped to title_text.
    if (titleBar && typeof spec.title === "string" && spec.title.length > 0) {
      const titleText = lay.title_text
        ? rectFromBase(base, lay.title_text)
        : titleBar;
      const available = Math.max(
        0,
        Math.floor(num(lay.title_text && lay.title_text.width) / bmW),
      );
      const full = Array.from(` ${spec.title} `);
      const titleTextCell = Math.round(
        (num(lay.title_text && lay.title_text.x) -
          num(lay.outer && lay.outer.x)) / bmW,
      );
      if (available >= 2 && titleText.w > 0 && full.length > 0) {
        const ideal = Math.floor((outerCells - full.length) / 2);
        const start = Math.max(0, ideal, titleTextCell);
        // Clamp the run to the title area AND to the remaining characters.
        // Indexing past `full` yields `undefined`, which fillText paints as
        // the literal word "undefined" — once per remaining cell.
        // `start` is a cell offset and `full` is zero-based, so the run length
        // is bounded by `full.length`: indexing `full[start + i]` used to run
        // off the array, and fillText then painted "undefined" per cell.
        const visible = Math.max(
          0,
          Math.min(full.length, titleTextCell + available - start),
        );
        const truncated = start + full.length > titleTextCell + available;
        titleRunStart = start;
        titleRunEnd = start + visible - 1;
        c.save();
        c.beginPath();
        c.rect(titleText.x0, titleText.y0, titleText.w, titleText.h);
        c.clip();
        c.font = fontSpec(true, false, layout.fontPx);
        c.textBaseline = "middle";
        c.textAlign = "left";
        let painted = "";
        for (let i = 0; i < visible; i++) {
          const cellPosition = outerBaseX + (start + i) * bmW;
          const gx = Math.round(cssX(base.x + cellPosition));
          const gx1 = Math.round(cssX(base.x + cellPosition + bmW));
          // Clear the border ink under the title run (including its spaces),
          // then draw the glyph. A glyph can never overhang into a neighbour
          // because that neighbour is cleared before its own glyph is drawn.
          c.fillStyle = titleBg;
          c.fillRect(
            gx,
            titleText.y0,
            Math.max(1, gx1 - gx),
            titleText.h,
          );
          const glyph = truncated && i === visible - 1 ? "…" : full[i];
          painted += glyph;
          c.fillStyle = titleFg;
          c.fillText(glyph, gx, Math.round(titleText.y0 + titleText.h / 2));
        }
        if (painted && state.titleRuns.length < 256) {
          state.titleRuns.push({ title: String(spec.title), text: painted });
        }
        c.restore();
      }
    }

    const gadgets = Array.isArray(lay.gadgets) ? lay.gadgets : [];
    const gadgetFg = active ? theme.gadgetFg : theme.gadgetInactiveFg;
    for (const gadget of gadgets) {
      if (!gadget || typeof gadget !== "object") continue;
      const rect = rectFromBase(base, gadget.rect);
      if (rect.w <= 0 || rect.h <= 0) continue;
      gadgetRects.push(rect);
      paintGadgetText(
        c,
        rect,
        gadgetLabel(gadget.gadget),
        gadgetState(spec, gadget.gadget),
        gadgetFg,
        titleBg,
      );
    }

    if (lay.resize_grip) {
      const rect = rectFromBase(base, lay.resize_grip);
      if (rect.w > 0 && rect.h > 0) {
        resizeRect = rect;
        paintGadgetText(
          c,
          rect,
          gadgetLabel("size"),
          gadgetState(spec, "size"),
          gadgetFg,
          frameBg,
        );
      }
    }

    // Troughs only: the scrollbar op itself paints track, arrows and thumb.
    for (const rectIn of [lay.scrollbar_vertical, lay.scrollbar_horizontal]) {
      if (!rectIn) continue;
      const rect = rectFromBase(base, rectIn);
      if (rect.w <= 0 || rect.h <= 0) continue;
      paintRect(c, rect, theme.scrollTrack);
      paintBevel(
        c,
        rect,
        Math.max(1, Math.round(layout.k)),
        theme.scrollArrow,
        shade(theme.scrollTrack, -0.5),
        "recessed",
      );
    }

    // The outline is painted last, on every border cell the title run and the
    // gadgets do not own: the line stays continuous without drawing over a
    // title glyph or filling a title space that must stay background.
    const overlaps = (rect, x0, y0, x1, y1) =>
      rect.x0 < x1 && rect.x1 > x0 && rect.y0 < y1 && rect.y1 > y0;
    for (let cy = 0; cy < outerRows; cy++) {
      for (let cx = 0; cx < outerCells; cx++) {
        let glyph = null;
        if (cy === 0 && cx === 0) glyph = "╔";
        else if (cy === 0 && cx === outerCells - 1) glyph = "╗";
        else if (cy === outerRows - 1 && cx === 0) glyph = "╚";
        else if (cy === outerRows - 1 && cx === outerCells - 1) glyph = "╝";
        else if (cy === 0 || cy === outerRows - 1) glyph = "═";
        else if (cx === 0 || cx === outerCells - 1) glyph = "║";
        if (!glyph) continue;
        if (cy === 0 && cx >= titleRunStart && cx <= titleRunEnd) continue;
        const gx0 = Math.round(cssX(base.x + outerBaseX + cx * bmW));
        const gy0 = Math.round(cssY(base.y + outerBaseY + cy * bmH));
        const gx1 = Math.round(
          cssX(base.x + outerBaseX + (cx + 1) * bmW),
        );
        const gy1 = Math.round(
          cssY(base.y + outerBaseY + (cy + 1) * bmH),
        );
        if (gadgetRects.some((rect) => overlaps(rect, gx0, gy0, gx1, gy1))) {
          continue;
        }
        if (resizeRect && overlaps(resizeRect, gx0, gy0, gx1, gy1)) continue;
        paintBoxGlyph(c, glyph, gx0, gy0, gx1, gy1, frameFg);
      }
    }
  }

  function drawGadgetOp(c, op, base) {
    const rect = rectFromBase(base, op.rect);
    if (rect.w <= 0 || rect.h <= 0) return;
    paintGadget(
      c,
      rect,
      GADGET_GLYPHS[op.gadget] ?? "?",
      op.state === "hover" || op.state === "pressed" ? op.state : "normal",
      "#000000",
      theme.bevelFace,
    );
  }

  function drawTriangle(c, x0, y0, x1, y1, direction, color) {
    const midX = Math.round((x0 + x1) / 2);
    const midY = Math.round((y0 + y1) / 2);
    c.fillStyle = color;
    c.beginPath();
    if (direction === "up") {
      c.moveTo(midX, y0 + 1);
      c.lineTo(x1 - 1, y1 - 1);
      c.lineTo(x0 + 1, y1 - 1);
    } else if (direction === "down") {
      c.moveTo(midX, y1 - 1);
      c.lineTo(x0 + 1, y0 + 1);
      c.lineTo(x1 - 1, y0 + 1);
    } else if (direction === "left") {
      c.moveTo(x0 + 1, midY);
      c.lineTo(x1 - 1, y0 + 1);
      c.lineTo(x1 - 1, y1 - 1);
    } else {
      c.moveTo(x1 - 1, midY);
      c.lineTo(x0 + 1, y0 + 1);
      c.lineTo(x0 + 1, y1 - 1);
    }
    c.closePath();
    c.fill();
  }

  function drawScrollbarOp(c, op, base) {
    const rect = rectFromBase(base, op.rect);
    if (rect.w <= 0 || rect.h <= 0) return;
    const vertical = op.orientation !== "horizontal";
    const spec = op.spec && typeof op.spec === "object" ? op.spec : {};
    const total = num(spec.total);
    const visible = Math.max(0, num(spec.visible));
    const position = num(spec.position);

    paintRect(c, rect, theme.scrollTrack);
    paintBevel(
      c,
      rect,
      Math.max(1, Math.round(layout.k)),
      theme.scrollArrow,
      shade(theme.scrollTrack, -0.5),
      "recessed",
    );

    const length = vertical ? rect.h : rect.w;
    const arrow = Math.min(
      Math.max(2, Math.round(vertical ? layout.cellH : layout.cellW)),
      Math.max(2, Math.floor(length / 3)),
    );
    const trackStart = (vertical ? rect.y0 : rect.x0) + arrow;
    const trackLength = Math.max(1, length - 2 * arrow);

    const minThumb = Math.max(
      2,
      Math.round(vertical ? 2 * layout.cellH : 2 * layout.cellW),
    );
    let thumb = total > 0
      ? Math.round(trackLength * (visible / total))
      : trackLength;
    if (total <= visible) thumb = trackLength;
    thumb = Math.max(
      Math.min(minThumb, trackLength),
      Math.min(trackLength, thumb),
    );
    const maxPos = Math.max(0, total - visible);
    const fraction = maxPos > 0 ? clamp(position / maxPos, 0, 1) : 0;
    const thumbStart = trackStart +
      Math.round((trackLength - thumb) * fraction);

    const active = spec.active === true;
    const dragging = spec.dragging === true;
    const hover = spec.hover;
    let thumbColor = active ? theme.scrollThumb : theme.scrollThumbInactive;
    if (dragging || hover === "thumb") thumbColor = theme.scrollThumbHover;
    const thumbRect = vertical
      ? {
        x0: rect.x0,
        y0: thumbStart,
        x1: rect.x1,
        y1: thumbStart + thumb,
        w: rect.w,
        h: thumb,
      }
      : {
        x0: thumbStart,
        y0: rect.y0,
        x1: thumbStart + thumb,
        y1: rect.y1,
        w: thumb,
        h: rect.h,
      };
    paintRect(c, thumbRect, thumbColor);
    paintBevel(
      c,
      thumbRect,
      Math.max(1, Math.round(layout.k)),
      shade(thumbColor, 0.5),
      shade(thumbColor, -0.5),
      "raised",
    );

    const arrowColor = hover === "start" || hover === "end"
      ? theme.scrollThumbHover
      : active
      ? theme.scrollArrow
      : theme.scrollArrowInactive;
    const w = Math.max(1, Math.round(layout.cellW * 0.25));
    if (vertical) {
      const mid = Math.round((rect.x0 + rect.x1) / 2);
      drawTriangle(
        c,
        mid - w,
        rect.y0 + 1,
        mid + w,
        rect.y0 + arrow - 1,
        "up",
        arrowColor,
      );
      drawTriangle(
        c,
        mid - w,
        rect.y1 - arrow + 1,
        mid + w,
        rect.y1 - 1,
        "down",
        arrowColor,
      );
    } else {
      const mid = Math.round((rect.y0 + rect.y1) / 2);
      const h = Math.max(1, Math.round(layout.cellH * 0.25));
      drawTriangle(
        c,
        rect.x0 + 1,
        mid - h,
        rect.x0 + arrow - 1,
        mid + h,
        "left",
        arrowColor,
      );
      drawTriangle(
        c,
        rect.x1 - arrow + 1,
        mid - h,
        rect.x1 - 1,
        mid + h,
        "right",
        arrowColor,
      );
    }
  }

  // ── Charts (vectorised from the semantic data) ──────────────────────────
  function chartRanges(spec) {
    let xMin = Infinity;
    let xMax = -Infinity;
    let yMin = Infinity;
    let yMax = -Infinity;
    const series = Array.isArray(spec.series) ? spec.series : [];
    for (const s of series) {
      for (const p of Array.isArray(s.points) ? s.points : []) {
        const x = num(p.x);
        const y = num(p.y);
        if (x < xMin) xMin = x;
        if (x > xMax) xMax = x;
        if (y < yMin) yMin = y;
        if (y > yMax) yMax = y;
      }
    }
    const xr = spec.x_range;
    if (xr && Number.isFinite(num(xr.min)) && Number.isFinite(num(xr.max))) {
      xMin = Math.min(num(xr.min), num(xr.max));
      xMax = Math.max(num(xr.min), num(xr.max));
    }
    const yr = spec.y_range;
    const explicitY = yr && Number.isFinite(num(yr.min)) &&
      Number.isFinite(num(yr.max));
    if (explicitY) {
      yMin = Math.min(num(yr.min), num(yr.max));
      yMax = Math.max(num(yr.min), num(yr.max));
    } else {
      for (const t of Array.isArray(spec.thresholds) ? spec.thresholds : []) {
        const v = num(t.value);
        if (v < yMin) yMin = v;
        if (v > yMax) yMax = v;
      }
    }
    if (!Number.isFinite(xMin) || !Number.isFinite(xMax)) {
      xMin = 0;
      xMax = 1;
    }
    if (xMax <= xMin) {
      const pad = Math.abs(xMin) * 0.1 || 1;
      xMin -= pad;
      xMax += pad;
    }
    if (!Number.isFinite(yMin) || !Number.isFinite(yMax)) {
      yMin = 0;
      yMax = 1;
    }
    if (yMax <= yMin) {
      const pad = Math.abs(yMin) * 0.1 || 1;
      yMin -= pad;
      yMax += pad;
    } else if (!explicitY) {
      const pad = (yMax - yMin) * 0.05;
      yMin -= pad;
      yMax += pad;
    }
    return { xMin, xMax, yMin, yMax };
  }

  function chartX(plot, ranges, value) {
    return plot.x0 +
      ((value - ranges.xMin) / (ranges.xMax - ranges.xMin)) *
        (plot.x1 - plot.x0);
  }

  function chartY(plot, ranges, value) {
    return plot.y1 -
      ((value - ranges.yMin) / (ranges.yMax - ranges.yMin)) *
        (plot.y1 - plot.y0);
  }

  function formatValue(value, unit) {
    const abs = Math.abs(value);
    let text;
    if (abs >= 1000) text = value.toFixed(0);
    else if (abs >= 10) text = value.toFixed(1);
    else if (abs >= 1) text = value.toFixed(2);
    else text = value.toPrecision(2);
    text = text.replace(/(\.\d*?)0+$/, "$1").replace(/\.$/, "");
    return unit ? `${text}${unit}` : text;
  }

  function drawChartGrid(c, plot, ranges, yUnit, xUnit, size) {
    c.font = fontSpec(false, false, size);
    c.textBaseline = "middle";
    c.strokeStyle = theme.chartGrid;
    c.lineWidth = 1;
    const steps = 4;
    for (let i = 0; i <= steps; i++) {
      const fraction = i / steps;
      const y = Math.round(
        plot.y1 - fraction * (plot.y1 - plot.y0),
      ) + 0.5;
      c.beginPath();
      c.moveTo(plot.x0, y);
      c.lineTo(plot.x1, y);
      c.stroke();
      c.fillStyle = theme.chartLabel;
      c.textAlign = "right";
      c.fillText(
        formatValue(
          ranges.yMin + fraction * (ranges.yMax - ranges.yMin),
          yUnit,
        ),
        plot.x0 - 3,
        Math.round(y),
      );
    }
    c.fillStyle = theme.chartLabel;
    c.textAlign = "left";
    c.fillText(
      formatValue(ranges.xMin, xUnit),
      plot.x0,
      Math.round(plot.y1 + size),
    );
    c.textAlign = "right";
    c.fillText(
      formatValue(ranges.xMax, xUnit),
      plot.x1,
      Math.round(plot.y1 + size),
    );
  }

  function drawChartOp(c, op, base) {
    const rect = rectFromBase(base, op.rect);
    if (rect.w <= 2 || rect.h <= 2) return;
    const spec = op.spec && typeof op.spec === "object" ? op.spec : {};
    const series = Array.isArray(spec.series) ? spec.series : [];

    c.save();
    c.beginPath();
    c.rect(rect.x0, rect.y0, rect.w, rect.h);
    c.clip();
    c.fillStyle = theme.chartBg;
    c.fillRect(rect.x0, rect.y0, rect.w, rect.h);

    const axes = spec.show_axes === true;
    const title = typeof spec.title === "string" ? spec.title : "";
    const labelSize = Math.max(4, Math.round(layout.cellH * 0.62));
    const titleHeight = title
      ? Math.max(10, Math.round(layout.cellH * 1.3))
      : 0;
    if (title) {
      c.fillStyle = theme.chartLabel;
      c.font = fontSpec(true, false, labelSize);
      c.textBaseline = "middle";
      c.textAlign = "left";
      c.fillText(
        title,
        Math.round(rect.x0 + 4),
        Math.round(rect.y0 + titleHeight / 2),
      );
    }

    // Without axes the plot is the full op rectangle: the cell renderer maps
    // one point per cell column, so an extra device-pixel inset would shift
    // the bars off the cell grid and bleed into the neighbouring cell.
    const plot = {
      x0: rect.x0 + (axes ? Math.max(2, Math.round(layout.cellW * 6)) : 0),
      y0: rect.y0 + titleHeight + (axes ? 3 : 0),
      x1: rect.x1 - (axes ? Math.max(2, Math.round(layout.cellW * 2)) : 0),
      y1: rect.y1 - (axes ? Math.max(2, Math.round(layout.cellH * 1.1)) : 0),
    };
    if (plot.x1 - plot.x0 < 4 || plot.y1 - plot.y0 < 4) {
      c.restore();
      return;
    }
    const ranges = chartRanges(spec);
    if (axes) {
      drawChartGrid(
        c,
        plot,
        ranges,
        typeof spec.unit === "string" ? spec.unit : "",
        typeof spec.x_unit === "string" ? spec.x_unit : "",
        labelSize,
      );
    }

    const thresholds = Array.isArray(spec.thresholds) ? spec.thresholds : [];
    for (const threshold of thresholds) {
      const y = chartY(plot, ranges, num(threshold.value));
      if (y < plot.y0 || y > plot.y1) continue;
      const color = threshold.severity === "critical"
        ? theme.critical
        : theme.warning;
      c.save();
      c.strokeStyle = color;
      c.lineWidth = 1;
      c.setLineDash([4, 3]);
      c.beginPath();
      c.moveTo(plot.x0, Math.round(y) + 0.5);
      c.lineTo(plot.x1, Math.round(y) + 0.5);
      c.stroke();
      c.restore();
    }

    const bars = spec.kind === "bars" ||
      (spec.kind === "sparkline" && spec.spark_style === "bars");
    let maxPoints = 0;
    for (const s of series) {
      maxPoints = Math.max(
        maxPoints,
        Array.isArray(s.points) ? s.points.length : 0,
      );
    }
    for (let si = 0; si < series.length; si++) {
      const s = series[si];
      const points = Array.isArray(s.points) ? s.points : [];
      if (points.length === 0) continue;
      const color = SERIES_COLORS[num(s.palette) % SERIES_COLORS.length] ??
        SERIES_COLORS[0];
      c.strokeStyle = color;
      c.fillStyle = color;
      if (bars) {
        const groupWidth = (plot.x1 - plot.x0) / Math.max(1, maxPoints);
        const lanes = Math.max(1, series.length);
        for (let i = 0; i < points.length; i++) {
          const columnX0 = Math.round(plot.x0 + i * groupWidth);
          const columnX1 = Math.round(plot.x0 + (i + 1) * groupWidth);
          const sub = (columnX1 - columnX0) / lanes;
          const x0 = Math.round(columnX0 + si * sub);
          const x1 = Math.round(columnX0 + (si + 1) * sub);
          const py = chartY(plot, ranges, num(points[i].y));
          const bottom = Math.round(plot.y1);
          const top = Math.round(clamp(py, plot.y0, plot.y1));
          if (top >= bottom) continue;
          c.fillRect(x0, top, Math.max(1, x1 - x0), bottom - top);
        }
      } else {
        c.lineWidth = 1.5;
        c.beginPath();
        for (let i = 0; i < points.length; i++) {
          const px = chartX(plot, ranges, num(points[i].x));
          const py = chartY(plot, ranges, num(points[i].y));
          if (i === 0) c.moveTo(px, py);
          else c.lineTo(px, py);
        }
        c.stroke();
      }
    }

    if (spec.show_legend === true && series.length > 0 && rect.w > 150) {
      let lx = rect.x0 + 4;
      const ly = Math.round(rect.y0 + titleHeight / 2);
      c.font = fontSpec(false, false, labelSize);
      if (title) lx += c.measureText(title).width + 16;
      c.textBaseline = "middle";
      c.textAlign = "left";
      for (let si = 0; si < series.length; si++) {
        const s = series[si];
        const label = typeof s.label === "string" ? s.label : "";
        if (!label) continue;
        const color = SERIES_COLORS[num(s.palette) % SERIES_COLORS.length] ??
          SERIES_COLORS[0];
        c.fillStyle = color;
        c.fillRect(
          lx,
          ly - Math.max(1, labelSize / 3),
          8,
          Math.max(2, labelSize / 2),
        );
        lx += 11;
        c.fillStyle = theme.chartLabel;
        c.fillText(label, lx, ly);
        lx += c.measureText(label).width + 14;
        if (lx > rect.x1 - 20) break;
      }
    }

    c.restore();
  }

  // ── Gauges ──────────────────────────────────────────────────────────────
  function gaugeColor(spec) {
    const value = num(spec.value);
    let best = -Infinity;
    let color = theme.ok;
    for (const t of Array.isArray(spec.thresholds) ? spec.thresholds : []) {
      const v = num(t.value);
      if (value >= v && v >= best) {
        best = v;
        color = t.severity === "critical" ? theme.critical : theme.warning;
      }
    }
    return color;
  }

  function drawGaugeOp(c, op, base) {
    const rect = rectFromBase(base, op.rect);
    if (rect.w <= 2 || rect.h <= 2) return;
    const spec = op.spec && typeof op.spec === "object" ? op.spec : {};
    const min = num(spec.min);
    const max = num(spec.max);
    const span = max - min;
    const value = num(spec.value);
    const ratio = span > 0 ? clamp((value - min) / span, 0, 1) : 0;

    c.save();
    c.beginPath();
    c.rect(rect.x0, rect.y0, rect.w, rect.h);
    c.clip();
    c.fillStyle = theme.chartBg;
    c.fillRect(rect.x0, rect.y0, rect.w, rect.h);

    const pad = Math.max(3, Math.round(layout.cellH * 0.35));
    const size = Math.max(4, Math.round(layout.cellH * 0.62));
    const label = typeof spec.label === "string" ? spec.label : "";
    const unit = typeof spec.unit === "string" ? spec.unit : "";
    const detail = typeof spec.detail === "string" ? spec.detail : "";
    const hasTextRow = rect.h > size * 2.4;
    const barHeight = Math.max(
      3,
      Math.min(
        Math.round(rect.h * 0.4),
        rect.h - (hasTextRow ? size + pad : 2 * pad),
      ),
    );
    const barY = hasTextRow
      ? Math.round(rect.y0 + size + pad)
      : Math.round(rect.y0 + (rect.h - barHeight) / 2);
    const barX = rect.x0 + pad;
    const barWidth = Math.max(1, rect.w - 2 * pad);

    if (hasTextRow) {
      c.font = fontSpec(true, false, size);
      c.textBaseline = "middle";
      c.textAlign = "left";
      c.fillStyle = theme.chartLabel;
      c.fillText(
        label,
        Math.round(rect.x0 + pad),
        Math.round(rect.y0 + size / 2),
      );
      c.textAlign = "right";
      c.fillStyle = gaugeColor(spec);
      c.fillText(
        `${formatValue(value, unit)}${detail ? ` · ${detail}` : ""}`,
        Math.round(rect.x1 - pad),
        Math.round(rect.y0 + size / 2),
      );
    }

    paintRect(
      c,
      {
        x0: barX,
        y0: barY,
        x1: barX + barWidth,
        y1: barY + barHeight,
        w: barWidth,
        h: barHeight,
      },
      theme.gaugeTrack,
    );
    const fillWidth = Math.round(barWidth * ratio);
    if (fillWidth > 0) {
      paintRect(
        c,
        {
          x0: barX,
          y0: barY,
          x1: barX + fillWidth,
          y1: barY + barHeight,
          w: fillWidth,
          h: barHeight,
        },
        gaugeColor(spec),
      );
    }

    if (span > 0) {
      for (const t of Array.isArray(spec.thresholds) ? spec.thresholds : []) {
        const fraction = clamp((num(t.value) - min) / span, 0, 1);
        const tickX = Math.round(barX + barWidth * fraction);
        c.fillStyle = t.severity === "critical"
          ? theme.critical
          : theme.warning;
        c.fillRect(
          tickX,
          barY - 2,
          Math.max(1, Math.round(layout.k)),
          barHeight + 4,
        );
      }
    }

    if (!hasTextRow) {
      c.font = fontSpec(true, false, Math.max(4, Math.round(barHeight * 0.7)));
      c.textBaseline = "middle";
      c.textAlign = "left";
      c.fillStyle = "#ffffff";
      const caption = `${label ? `${label} ` : ""}${formatValue(value, unit)}`;
      c.fillText(
        caption,
        Math.round(barX + 2),
        Math.round(barY + barHeight / 2),
      );
    }

    c.restore();
  }

  // ── Cursor, placeholder, scene and composition ──────────────────────────
  function drawCursor(c) {
    const cursor = state.cursor;
    if (!cursor || cursor.visible !== true || !blinkOn) return;
    const pos = cursor.pos || { x: 0, y: 0 };
    const x = Math.round(cssX(num(pos.x)));
    const y = Math.round(cssY(num(pos.y)));
    const cellW = Math.max(1, Math.round(layout.cellW));
    const cellH = Math.max(1, Math.round(layout.cellH));
    const shape = typeof cursor.shape === "string" ? cursor.shape : "block";

    if (shape === "bar") {
      c.fillStyle = theme.cursor;
      c.fillRect(x, y, Math.max(1, Math.round(2 * layout.k)), cellH);
    } else if (shape === "underline") {
      const height = Math.max(1, Math.round(2 * layout.k));
      c.fillStyle = theme.cursor;
      c.fillRect(x, y + cellH - height, cellW, height);
    } else {
      // Block cursor: difference blending keeps the glyph readable.
      c.save();
      c.globalCompositeOperation = "difference";
      c.fillStyle = "#ffffff";
      c.fillRect(x, y, cellW, cellH);
      c.restore();
    }
  }

  function drawPlaceholder(c) {
    const text =
      state.status === "connecting" || state.status === "reconnecting"
        ? "turbo-tui · connecting…"
        : "turbo-tui · not connected";
    c.fillStyle = theme.chartLabel;
    c.font = fontSpec(false, false, 13);
    c.textAlign = "center";
    c.textBaseline = "middle";
    c.fillText(text, Math.round(layout.bw / 2), Math.round(layout.bh / 2));
    c.textAlign = "left";
  }

  function paintScene() {
    const c = sceneCtx;
    // Device pixels, identity transform: every cell edge is a whole device
    // pixel, which is what keeps adjacent cells seam-free.
    c.setTransform(1, 0, 0, 1, 0, 0);
    c.clearRect(0, 0, layout.bw, layout.bh);
    state.linkHits = [];
    state.titleRuns = [];

    if (
      !state.hasSession || state.desktop.cols <= 0 || state.desktop.rows <= 0
    ) {
      drawPlaceholder(c);
      return;
    }

    const left = Math.round(layout.originX);
    const top = Math.round(layout.originY);
    const right = Math.round(
      layout.originX + state.desktop.cols * layout.cellW,
    );
    const bottom = Math.round(
      layout.originY + state.desktop.rows * layout.cellH,
    );
    c.fillStyle = theme.desktopBg;
    c.fillRect(left, top, Math.max(1, right - left), Math.max(1, bottom - top));

    for (const layer of orderedLayers()) {
      if (!layer || !Array.isArray(layer.ops)) continue;
      const base = layerBase(layer);
      for (const op of layer.ops) {
        if (!op || typeof op.op !== "string") continue;
        try {
          drawOp(c, op, base);
        } catch (err) {
          // One malformed op must not blank the rest of the frame.
          if (state.paintErrors.length < 20) {
            state.paintErrors.push(`${layer.id}/${op.op}: ${messageOf(err)}`);
          }
        }
      }
    }
  }

  // Layers arrive in snapshot order, but windows are raised at runtime and
  // their layer ids never change. Re-order the window layers by the
  // authoritative WM `z` so a window dragged to the front is also painted in
  // front; desktop, bars and overlays keep their original slots.
  function orderedLayers() {
    const list = Array.from(state.layers.values());
    const zOf = new Map();
    if (state.wm && Array.isArray(state.wm.windows)) {
      for (const window of state.wm.windows) zOf.set(window.id, num(window.z));
    }
    if (zOf.size === 0) return list;
    const windows = list.filter((layer) => zOf.has(layer.id));
    if (windows.length < 2) return list;
    windows.sort((a, b) => zOf.get(a.id) - zOf.get(b.id));
    let next = 0;
    return list.map((layer) => (zOf.has(layer.id) ? windows[next++] : layer));
  }
  function compose() {
    const c = ctx;
    c.setTransform(1, 0, 0, 1, 0, 0);
    c.clearRect(0, 0, els.screen.width, els.screen.height);
    c.drawImage(els.scene, 0, 0);

    drawCursor(c);

    if (state.keyFocused && state.status === "connected") {
      c.save();
      c.globalAlpha = 0.55;
      c.strokeStyle = theme.focusRing;
      c.lineWidth = 2;
      c.strokeRect(
        1,
        1,
        Math.max(1, layout.bw - 2),
        Math.max(1, layout.bh - 2),
      );
      c.restore();
    }
  }

  function schedulePaint() {
    if (paintQueued) return;
    paintQueued = true;
    requestAnimationFrame(() => {
      paintQueued = false;
      paintScene();
      compose();
      if (
        timing.snapshotMs !== undefined && timing.firstPaintMs === undefined
      ) {
        timing.firstPaintMs = sinceMs(timing.connectingFrom);
        if (!timingLogged) {
          timingLogged = true;
          console.info("[web] connect timing", {
            wsUpgradeMs: timing.wsUpgradeMs,
            welcomeMs: timing.welcomeMs,
            snapshotMs: timing.snapshotMs,
            firstPaintMs: timing.firstPaintMs,
          });
        }
      }
    });
  }

  // ── Header, badges and stats ────────────────────────────────────────────
  function updatePeerLine() {
    if (!state.hasSession) {
      els.peer.textContent = "no session";
      els.peer.title = "";
      return;
    }
    const session = state.session ? state.session.slice(0, 8) : "?";
    els.peer.textContent =
      `${state.desktop.cols}×${state.desktop.rows} cells · ${state.renderer} · dpr ${
        layout.dpr.toFixed(1)
      } · session ${session}`;
    els.peer.title =
      `base cell ${state.base.width}×${state.base.height} · schema ${state.schemaVersion} · capabilities ${
        state.capabilities.join(", ") || "none"
      }`;
  }

  function formatBytes(bytes) {
    if (bytes < 1024) return `${bytes} B`;
    if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
    return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
  }

  function updateStats() {
    const rtt = state.rtt === null ? "–" : `${Math.round(state.rtt)} ms`;
    els.stats.textContent = `RTT ${rtt} · ${
      formatBytes(state.bytes)
    } in · ${state.messages} msgs`;
  }

  function updateWmStrip() {
    const wm = state.wm || { windows: [] };
    const windows = Array.isArray(wm.windows) ? wm.windows.slice() : [];
    windows.sort((a, b) => num(a.z) - num(b.z));
    const parts = [];
    if (!state.hasSession) {
      parts.push("no session");
    } else if (windows.length === 0) {
      parts.push("no windows");
    } else {
      parts.push(
        windows.map((w) => {
          const flags = [];
          if (w.focused) flags.push("focus");
          if (w.modal) flags.push("modal");
          if (w.state && w.state !== "normal") flags.push(w.state);
          const suffix = flags.length > 0 ? ` [${flags.join(",")}]` : "";
          return `#${w.id} ${truncate(String(w.title ?? ""), 24)}${suffix}`;
        }).join(" · "),
      );
    }
    if (wm.controller !== null && wm.controller !== undefined) {
      parts.push(`controller #${wm.controller}`);
    }
    els.wmstrip.textContent = parts.join("  |  ");
    els.wmstrip.title = windows
      .map((w) => `z${w.z} #${w.id} ${w.title ?? ""}`)
      .join("\n");
  }

  function showBanner(text, kind) {
    els.banner.textContent = text;
    els.banner.dataset.kind = kind === "error" ? "error" : "info";
    els.banner.hidden = false;
  }

  function hideBanner() {
    els.banner.hidden = true;
    els.banner.textContent = "";
  }

  function updateRoleUi() {
    const control = canControl() && !state.readOnly;
    els.role.textContent = control ? "CONTROLLER" : "VIEWER";
    els.role.dataset.role = control ? "controller" : "viewer";

    const holder = state.holder;
    const otherHolds = holder !== null && holder !== state.myId;
    const selfHolds = holder !== null && holder === state.myId;
    let readonlyText = "";
    let readonlyVisible = false;
    if (state.status === "connected") {
      if (otherHolds) {
        readonlyText = `read-only · controlled by #${holder}`;
        readonlyVisible = true;
      } else if (selfHolds) {
        readonlyText = "controller (you)";
        readonlyVisible = true;
      } else if (!control) {
        readonlyText = "read-only";
        readonlyVisible = true;
      }
    }
    els.readonly.textContent = readonlyText;
    els.readonly.hidden = !readonlyVisible;
  }

  function setStatus(next, detail) {
    state.status = next;
    els.status.textContent = STATUS_LABELS[next] ?? next;
    els.status.dataset.state = next;
    els.disconnect.hidden = !(
      next === "connected" ||
      next === "reconnecting" ||
      next === "connecting"
    );
    if (next === "connected") {
      hideBanner();
    } else if (next === "reconnecting" || next === "connecting") {
      showBanner(detail ?? "Connecting…", "info");
    } else if (detail) {
      showBanner(detail, next === "error" ? "error" : "info");
    }
    updateRoleUi();
    schedulePaint();
  }

  // ── Connection ──────────────────────────────────────────────────────────
  // Reads `#token=…` (the access URL written by the host), then removes the
  // fragment with `replaceState` so the token never stays in the URL or the
  // browser history. The fragment is never part of an HTTP request.
  function takeTokenFromLocation() {
    const match = /(?:^#|&)token=([^&]+)/.exec(location.hash || "");
    if (!match) return "";
    let token = "";
    try {
      token = decodeURIComponent(match[1]);
    } catch (_err) {
      return "";
    }
    try {
      history.replaceState(null, "", location.pathname + location.search);
    } catch (_err) {
      // Some privacy modes refuse replaceState; the fragment still never
      // reaches the server, only the address bar.
    }
    return token;
  }

  function readToken() {
    try {
      return sessionStorage.getItem(TOKEN_KEY) ?? "";
    } catch (_err) {
      return "";
    }
  }

  function storeToken(token) {
    try {
      sessionStorage.setItem(TOKEN_KEY, token);
    } catch (_err) {
      // Private mode: the token simply is not remembered.
    }
  }

  function send(kind) {
    const socket = state.socket;
    if (!socket || socket.readyState !== 1) return;
    const message = Object.assign(
      { protocol: PROTOCOL, seq: ++state.clientSeq },
      kind,
    );
    try {
      socket.send(JSON.stringify(message));
    } catch (_err) {
      // The close event handles the retry.
    }
  }

  function sendResize() {
    if (!state.hasSession) return;
    send({ type: "resize", viewport: viewportCells() });
  }

  function connect() {
    const token = els.token.value.trim();
    if (!token) {
      showBanner("Enter the access token printed by turbo-tui.", "error");
      els.token.focus();
      return;
    }
    storeToken(token);
    state.token = token;
    const active = document.activeElement;
    if (active instanceof HTMLElement) active.blur();
    state.fatal = false;
    state.manualStop = false;
    state.reconnectAttempts = 0;
    if (state.socket) closeSocket();
    openSocket();
  }

  function closeSocket() {
    const socket = state.socket;
    state.socket = null;
    state.interaction = null;
    pressed = null;
    pendingMove = null;
    stopPing();
    if (socket) {
      try {
        socket.close();
      } catch (_err) {
        // Already closed.
      }
    }
  }

  function openSocket() {
    clearReconnectTimer();
    if (state.fatal || state.manualStop) return;
    if (!state.token) {
      setStatus("idle");
      return;
    }
    const connectStart = performance.now();
    timing.connectingFrom = connectStart;
    timing.wsUpgradeMs = undefined;
    timing.welcomeMs = undefined;
    timing.snapshotMs = undefined;
    timing.firstPaintMs = undefined;
    timingLogged = false;
    const scheme = location.protocol === "https:" ? "wss" : "ws";
    const url = `${scheme}://${location.host}/ws`;
    setStatus(
      state.reconnectAttempts > 0 ? "reconnecting" : "connecting",
      state.reconnectAttempts > 0
        ? `Reconnecting… (attempt ${state.reconnectAttempts + 1})`
        : "Connecting…",
    );

    let socket;
    try {
      socket = new WebSocket(url, ["turbo-tui.v1", `token.${state.token}`]);
    } catch (error) {
      state.fatal = true;
      setStatus("error", `Cannot open WebSocket: ${messageOf(error)}`);
      return;
    }
    state.socket = socket;

    socket.addEventListener("open", () => {
      if (state.socket !== socket) return;
      timing.wsUpgradeMs = sinceMs(connectStart);
      const since = state.lastSeq;
      state.lastSeq = -1;
      state.snapshotApplied = false;
      setStatus("connected");
      if (since >= 0) {
        send({ type: "resync_request", since_seq: since });
      }
      startPing();
    });

    // Bind the captured socket: a message from a superseded connection must
    // never touch state once a newer socket owns the session.
    socket.addEventListener("message", (event) => onMessage(event, socket));

    socket.addEventListener("close", (event) => {
      if (state.socket !== socket) return;
      state.socket = null;
      state.interaction = null;
      pressed = null;
      pendingMove = null;
      stopPing();
      if (state.fatal) {
        setStatus("error");
        return;
      }
      if (state.manualStop) {
        setStatus("offline");
        return;
      }
      scheduleReconnect(event && event.reason ? event.reason : "");
    });

    socket.addEventListener("error", () => {
      if (state.socket !== socket) return;
      // The close event that follows carries the retry decision.
    });
  }

  function scheduleReconnect(reason) {
    if (state.fatal || state.manualStop) return;
    const attempt = state.reconnectAttempts;
    const base = Math.min(
      BACKOFF_MAX,
      BACKOFF_MIN * 2 ** Math.min(attempt, 6),
    );
    const delay = Math.min(
      BACKOFF_MAX,
      Math.max(
        BACKOFF_MIN,
        Math.round(base * (0.75 + Math.random() * 0.5)),
      ),
    );
    state.reconnectAttempts = attempt + 1;
    const suffix = reason ? ` — ${reason}` : "";
    setStatus(
      "reconnecting",
      `Reconnecting in ${
        (delay / 1000).toFixed(1)
      } s (attempt ${state.reconnectAttempts})${suffix}`,
    );
    state.reconnectTimer = setTimeout(() => {
      state.reconnectTimer = 0;
      openSocket();
    }, delay);
  }

  function clearReconnectTimer() {
    if (state.reconnectTimer) {
      clearTimeout(state.reconnectTimer);
      state.reconnectTimer = 0;
    }
  }

  function startPing() {
    stopPing();
    state.pingTimer = setInterval(() => {
      if (!state.socket || state.socket.readyState !== 1) return;
      send({ type: "ping", t: Math.round(performance.now()) });
    }, PING_MS);
  }

  function stopPing() {
    if (state.pingTimer) {
      clearInterval(state.pingTimer);
      state.pingTimer = 0;
    }
  }

  // ── Server -> client messages ───────────────────────────────────────────
  function isLayer(layer) {
    return !!layer && typeof layer === "object" &&
      typeof layer.id === "number" && Array.isArray(layer.ops);
  }

  function normalizeWm(wm, fallback) {
    if (!wm || typeof wm !== "object") {
      return fallback ?? { windows: [], focus: null, controller: null };
    }
    return {
      windows: Array.isArray(wm.windows) ? wm.windows : [],
      focus: wm.focus === null || wm.focus === undefined ? null : wm.focus,
      controller: wm.controller === null || wm.controller === undefined
        ? null
        : wm.controller,
    };
  }

  function normalizeCursor(cursor) {
    if (!cursor || typeof cursor !== "object") return null;
    const pos = cursor.pos && typeof cursor.pos === "object" ? cursor.pos : {};
    return {
      pos: { x: num(pos.x), y: num(pos.y) },
      shape: typeof cursor.shape === "string" ? cursor.shape : "block",
      visible: cursor.visible === true,
    };
  }

  // Adopts an optional server-authoritative desktop size (`welcome.desktop`,
  // `wm.desktop`, `snapshot.desktop`). Returns true when the size changed so
  // the caller can re-layout before the next paint. A missing `desktop` field
  // is valid: only `welcome` guarantees one.
  function adoptDesktop(candidate) {
    if (!candidate || typeof candidate !== "object") return false;
    const cols = Math.max(0, Math.round(num(candidate.cols)));
    const rows = Math.max(0, Math.round(num(candidate.rows)));
    if (cols === state.desktop.cols && rows === state.desktop.rows) {
      return false;
    }
    state.desktop = { cols, rows };
    return true;
  }

  function onMessage(event, socket) {
    if (state.socket !== socket) return; // stale socket from a reconnect
    if (typeof event.data !== "string") return; // v1 is JSON text only
    state.bytes += encoder.encode(event.data).length;
    state.messages += 1;

    let message;
    try {
      message = JSON.parse(event.data);
    } catch (_err) {
      return;
    }
    if (!message || typeof message !== "object") return;
    if (message.protocol !== PROTOCOL) return;

    const seq = Number(message.seq);
    const isSnapshot = message.type === "snapshot";
    if (Number.isFinite(seq)) {
      // The first snapshot of a connection is exempt: a reconnect starts a new
      // sequence space while the previous lastSeq is still stored.
      if (
        seq <= state.lastSeq && !(isSnapshot && !state.snapshotApplied)
      ) {
        return;
      }
      state.lastSeq = Math.max(state.lastSeq, seq);
    }
    handleMessage(message);
  }

  function handleMessage(message) {
    switch (message.type) {
      case "welcome": {
        timing.welcomeMs = sinceMs(timing.connectingFrom);
        state.hasSession = true;
        state.role = message.role === "controller" ? "controller" : "viewer";
        state.readOnly = false;
        state.session = typeof message.session === "string"
          ? message.session
          : "";
        state.renderer = message.renderer === "pixel" ? "pixel" : "cell";
        state.schemaVersion = Number(message.schema_version) || 0;
        state.capabilities = Array.isArray(message.capabilities)
          ? message.capabilities
          : [];
        // The connection's own client id, so `holder === myId` can recognise
        // the lease as ours. Absent/null means the server did not assign one.
        state.myId = message.client === null || message.client === undefined
          ? null
          : message.client;
        const metric = message.base_metric;
        if (
          metric && num(metric.width) > 0 && num(metric.height) > 0
        ) {
          state.base = {
            width: Math.round(num(metric.width)),
            height: Math.round(num(metric.height)),
          };
        }
        adoptDesktop(message.desktop);
        state.holder = message.controller === null ||
            message.controller === undefined
          ? null
          : message.controller;
        state.wm.controller = state.holder;
        state.reconnectAttempts = 0;
        computeFit();
        send({
          type: "client_info",
          name: "turbo-tui-web",
          viewport: viewportCells(),
          dpr: Number(layout.dpr.toFixed(2)),
        });
        state.viewportKey = viewportKey();
        updateRoleUi();
        updatePeerLine();
        updateWmStrip();
        setStatus("connected");
        schedulePaint();
        break;
      }
      case "snapshot": {
        timing.snapshotMs = sinceMs(timing.connectingFrom);
        state.hasSession = true;
        if (message.skin !== undefined && message.skin !== null) {
          state.skin = message.skin;
          applySkin(state.skin);
        } else if (message.skin === null) {
          state.skin = null;
          applySkin(null);
        }
        state.wm = normalizeWm(message.wm, state.wm);
        state.holder = state.wm.controller;
        if (adoptDesktop(message.desktop)) {
          computeFit();
          updatePeerLine();
        }
        const layers = new Map();
        if (Array.isArray(message.layers)) {
          for (const layer of message.layers) {
            if (isLayer(layer)) layers.set(layer.id, layer);
          }
        }
        state.layers = layers;
        state.cursor = normalizeCursor(message.cursor);
        state.snapshotApplied = true;
        blinkOn = true;
        if (state.status === "connected") hideBanner();
        updateWmStrip();
        updateRoleUi();
        updatePeerLine();
        schedulePaint();
        break;
      }
      case "wm": {
        state.wm = normalizeWm(
          {
            windows: message.windows,
            focus: message.focus,
            controller: message.controller,
          },
          state.wm,
        );
        // `wm.controller` is the authoritative lease; keep the badge and the
        // input gate in sync immediately so a revoked lease disables input.
        state.holder = state.wm.controller;
        if (adoptDesktop(message.desktop)) {
          computeFit();
          updatePeerLine();
        }
        updateWmStrip();
        updateRoleUi();
        schedulePaint();
        break;
      }
      case "layer": {
        const layer = {
          id: message.id,
          rev: message.rev,
          origin: message.origin,
          ops: message.ops,
        };
        if (!isLayer(layer)) break;
        state.layers.set(layer.id, layer);
        schedulePaint();
        break;
      }
      case "layer_remove": {
        if (typeof message.id === "number") state.layers.delete(message.id);
        schedulePaint();
        break;
      }
      case "skin": {
        state.skin = message.skin;
        applySkin(state.skin);
        schedulePaint();
        break;
      }
      case "cursor": {
        state.cursor = normalizeCursor(message);
        blinkOn = true;
        compose();
        break;
      }
      case "controller": {
        state.holder = message.holder === undefined ? null : message.holder;
        state.wm.controller = state.holder;
        updateWmStrip();
        updateRoleUi();
        break;
      }
      case "resync": {
        const reason = typeof message.reason === "string" && message.reason
          ? message.reason
          : "state dropped";
        showBanner(`Server resync: ${reason}`, "info");
        break;
      }
      case "error": {
        const fatal = message.fatal === true;
        const text = typeof message.message === "string" && message.message
          ? message.message
          : String(message.code ?? "protocol error");
        if (message.code === "read_only") {
          state.readOnly = true;
          updateRoleUi();
        }
        if (fatal) {
          state.fatal = true;
          clearReconnectTimer();
          const socket = state.socket;
          state.socket = null;
          stopPing();
          if (socket) {
            try {
              socket.close();
            } catch (_err) {
              // Already closed.
            }
          }
          setStatus("error", text);
        } else {
          showBanner(text, "info");
        }
        break;
      }
      case "pong": {
        const sent = Number(message.t);
        if (Number.isFinite(sent)) {
          const rtt = performance.now() - sent;
          if (rtt >= 0 && rtt < 60000) state.rtt = rtt;
        }
        break;
      }
      default:
        // Unknown message types are ignored for forward compatibility.
        break;
    }
  }

  // ── Client -> server input ──────────────────────────────────────────────
  function canControl() {
    return state.role === "controller" &&
      (state.holder === null || state.holder === state.myId);
  }

  function canInput() {
    return canControl() &&
      !state.readOnly &&
      !state.fatal &&
      state.socket !== null &&
      state.socket.readyState === 1;
  }

  function sendInput(events) {
    if (!canInput() || events.length === 0) return;
    send({ type: "input", events });
  }

  function modsOf(event) {
    const mods = [];
    if (event.ctrlKey) mods.push("ctrl");
    if (event.altKey) mods.push("alt");
    if (event.shiftKey) mods.push("shift");
    if (event.metaKey) mods.push("meta");
    return mods;
  }

  function buttonName(event) {
    if (event.button === 1) return "middle";
    if (event.button === 2) return "right";
    return "left";
  }

  function buttonsOf(event) {
    const buttons = [];
    if (event.buttons & 1) buttons.push("left");
    if (event.buttons & 2) buttons.push("right");
    if (event.buttons & 4) buttons.push("middle");
    return buttons;
  }

  function pointerFromCss(cssXValue, cssYValue) {
    const bm = state.base;
    const cols = Math.max(1, state.desktop.cols);
    const rows = Math.max(1, state.desktop.rows);
    // CSS -> device pixels with the same factors the canvas uses, then into
    // the integer cell grid that is actually painted. Using the unrounded
    // origin/scale made clicks land a cell off near right/bottom cell edges.
    const dx = cssXValue * layout.sx - layout.originX;
    const dy = cssYValue * layout.sy - layout.originY;
    const cellX = clampInt(Math.floor(dx / layout.cellW), 0, cols - 1);
    const cellY = clampInt(Math.floor(dy / layout.cellH), 0, rows - 1);
    const offsetX = clampInt(
      Math.round((dx - cellX * layout.cellW) / Math.max(0.0001, layout.scaleX)),
      0,
      bm.width - 1,
    );
    const offsetY = clampInt(
      Math.round((dy - cellY * layout.cellH) / Math.max(0.0001, layout.scaleY)),
      0,
      bm.height - 1,
    );
    return {
      cell: { x: cellX, y: cellY },
      offset: { x: offsetX, y: offsetY },
    };
  }

  function pointerFromEvent(event) {
    const rect = els.screen.getBoundingClientRect();
    return pointerFromCss(event.clientX - rect.left, event.clientY - rect.top);
  }

  function hitTestLink(event) {
    const rect = els.screen.getBoundingClientRect();
    // Link hits are recorded in device pixels by the text renderer.
    const x = (event.clientX - rect.left) * layout.sx;
    const y = (event.clientY - rect.top) * layout.sy;
    for (let i = state.linkHits.length - 1; i >= 0; i--) {
      const hit = state.linkHits[i];
      if (x >= hit.x0 && x <= hit.x1 && y >= hit.y0 && y <= hit.y1) {
        return hit;
      }
    }
    return null;
  }

  function updateHoverCursor(event) {
    els.screen.style.cursor = hitTestLink(event) ? "pointer" : "default";
  }

  function openLinkAt(event) {
    const hit = hitTestLink(event);
    if (!hit) return;
    if (/^(https?:|mailto:)/i.test(hit.target)) {
      globalThis.open(hit.target, "_blank", "noopener");
    }
  }

  function onPointerDown(event) {
    if (event.button > 2) return;
    suppressClick = false;
    if (!canInput()) return;
    event.preventDefault();
    if (state.interaction) return;
    state.interaction = `c-${randomId()}`;
    pressed = {
      id: event.pointerId,
      button: buttonName(event),
      x: event.clientX,
      y: event.clientY,
      moved: false,
    };
    try {
      els.screen.setPointerCapture(event.pointerId);
    } catch (_err) {
      // Pointer capture is best effort.
    }
    sendInput([{
      kind: "pointer_down",
      interaction: state.interaction,
      pointer: pointerFromEvent(event),
      button: pressed.button,
      modifiers: modsOf(event),
    }]);
  }

  function onPointerMove(event) {
    if (!state.interaction || !pressed) {
      updateHoverCursor(event);
      return;
    }
    if (
      Math.abs(event.clientX - pressed.x) > 3 ||
      Math.abs(event.clientY - pressed.y) > 3
    ) {
      pressed.moved = true;
    }
    pendingMove = {
      pointer: pointerFromEvent(event),
      buttons: buttonsOf(event),
      modifiers: modsOf(event),
    };
    if (moveQueued) return;
    moveQueued = true;
    requestAnimationFrame(() => {
      moveQueued = false;
      const latest = pendingMove;
      pendingMove = null;
      if (!latest || !state.interaction) return;
      sendInput([{
        kind: "pointer_move",
        interaction: state.interaction,
        pointer: latest.pointer,
        buttons: latest.buttons,
        modifiers: latest.modifiers,
      }]);
    });
  }

  function onPointerUp(event) {
    if (!state.interaction || !pressed) return;
    const interaction = state.interaction;
    const button = pressed.button;
    state.interaction = null;
    suppressClick = pressed.moved;
    pressed = null;
    pendingMove = null;
    try {
      els.screen.releasePointerCapture(event.pointerId);
    } catch (_err) {
      // Capture may already be gone.
    }
    sendInput([{
      kind: "pointer_up",
      interaction,
      pointer: pointerFromEvent(event),
      button,
      modifiers: modsOf(event),
    }]);
  }

  function onPointerCancel(event) {
    if (!state.interaction) return;
    const interaction = state.interaction;
    const button = pressed ? pressed.button : "left";
    state.interaction = null;
    pressed = null;
    pendingMove = null;
    sendInput([{
      kind: "pointer_up",
      interaction,
      pointer: pointerFromEvent(event),
      button,
      modifiers: modsOf(event),
    }]);
  }

  function onWheel(event) {
    event.preventDefault();
    if (!canInput()) return;
    const unit = event.deltaMode === 1 ? 16 : event.deltaMode === 2 ? 400 : 100;
    wheelAccum += event.deltaY;
    const ticks = Math.trunc(wheelAccum / unit);
    if (ticks === 0) return;
    wheelAccum -= ticks * unit;
    sendInput([{
      kind: "wheel",
      pointer: pointerFromEvent(event),
      // Protocol v1 (src/web/input.rs) maps delta.y > 0 to ScrollUp, while DOM
      // wheel.deltaY > 0 means scrolling down. Send the opposite sign so the
      // wheel follows the DOM; delta.x keeps its sign (DOM deltaX > 0 = right,
      // protocol x > 0 = ScrollRight).
      delta: { x: 0, y: clampInt(-ticks, -64, 64) },
      modifiers: modsOf(event),
    }]);
  }

  function isFormFocused() {
    const active = document.activeElement;
    if (!active) return false;
    if (active instanceof HTMLInputElement) return true;
    if (active instanceof HTMLTextAreaElement) return true;
    return active.isContentEditable === true;
  }

  function isReservedShortcut(event) {
    const key = event.key.length === 1 ? event.key.toLowerCase() : event.key;
    if ((event.ctrlKey || event.metaKey) && RESERVED_CTRL.has(key)) return true;
    if (key === "F5" || key === "F11" || key === "F12") return true;
    if (
      event.altKey &&
      (key === "ArrowLeft" || key === "ArrowRight" || key === "Home")
    ) {
      return true;
    }
    if (event.metaKey && (key === "ArrowLeft" || key === "ArrowRight")) {
      return true;
    }
    return false;
  }

  function onKeyDown(event) {
    if (event.isComposing) return;
    if (isFormFocused()) return;
    if (!canInput()) return;
    if (isReservedShortcut(event)) return;

    const modifiers = modsOf(event);
    const named = NAMED_KEY_CODES[event.key];
    if (named) {
      sendInput([{ kind: "key", code: { code: named }, modifiers }]);
      event.preventDefault();
      return;
    }

    const fn = /^F([1-9]|1[0-2])$/.exec(event.key);
    if (fn) {
      sendInput([{
        kind: "key",
        code: { code: "function", n: Number(fn[1]) },
        modifiers,
      }]);
      event.preventDefault();
      return;
    }

    const chars = Array.from(event.key);
    if (chars.length === 1 && chars[0] >= " ") {
      sendInput([{
        kind: "key",
        code: { code: "char", ch: chars[0] },
        text: event.key,
        modifiers,
      }]);
      event.preventDefault();
    }
  }

  function onPaste(event) {
    if (isFormFocused()) return;
    if (!canInput()) return;
    const data = event.clipboardData;
    const text = data ? data.getData("text") : "";
    if (!text) return;
    event.preventDefault();
    sendInput([{ kind: "paste", text }]);
  }

  // ── Wiring ──────────────────────────────────────────────────────────────
  els.form.addEventListener("submit", (event) => {
    event.preventDefault();
    connect();
  });

  els.disconnect.addEventListener("click", () => {
    state.manualStop = true;
    clearReconnectTimer();
    closeSocket();
    setStatus("offline", "Disconnected.");
  });

  els.screen.addEventListener("pointerdown", onPointerDown);
  els.screen.addEventListener("pointermove", onPointerMove);
  els.screen.addEventListener("pointerup", onPointerUp);
  els.screen.addEventListener("pointercancel", onPointerCancel);
  els.screen.addEventListener("pointerleave", () => {
    if (!state.interaction) els.screen.style.cursor = "default";
  });
  els.screen.addEventListener("wheel", onWheel, { passive: false });
  els.screen.addEventListener("contextmenu", (event) => {
    // Right-drag belongs to the session, not to the browser menu.
    event.preventDefault();
  });
  els.screen.addEventListener("click", (event) => {
    if (event.button !== 0) return;
    if (suppressClick) {
      suppressClick = false;
      return;
    }
    openLinkAt(event);
  });

  globalThis.addEventListener("keydown", onKeyDown);
  globalThis.addEventListener("paste", onPaste);
  globalThis.addEventListener("focus", () => {
    state.keyFocused = true;
    compose();
  });
  globalThis.addEventListener("blur", () => {
    state.keyFocused = false;
    compose();
  });
  globalThis.addEventListener("resize", layoutNow);

  const stageObserver = new ResizeObserver(() => layoutNow());
  stageObserver.observe(els.stage);

  function watchDpr() {
    const query = matchMedia(
      `(resolution: ${globalThis.devicePixelRatio || 1}dppx)`,
    );
    query.addEventListener("change", () => {
      layoutNow();
      watchDpr();
    }, { once: true });
  }
  watchDpr();

  setInterval(() => {
    if (!state.cursor || state.cursor.visible !== true) return;
    blinkOn = !blinkOn;
    compose();
  }, BLINK_MS);

  setInterval(updateStats, 500);

  // Read-only probe for the real-browser end-to-end test. Every accessor is a
  // defensive snapshot: it copies mutable state and exposes no rendered text
  // beyond the recorded title runs. Never the token, the socket or any other
  // connection state.
  globalThis.turboTuiProbe = {
    layout: () => ({ ...layout }),
    wm: () => JSON.parse(JSON.stringify(state.wm)),
    desktop: () => ({ cols: state.desktop.cols, rows: state.desktop.rows }),
    base: () => ({ width: state.base.width, height: state.base.height }),
    status: () => state.status,
    order: () => Array.from(state.layers.keys()),
    layers: () =>
      Array.from(state.layers.values()).map((layer) => ({
        id: layer.id,
        origin: {
          cell: { x: layer.origin.cell.x, y: layer.origin.cell.y },
          offset: { x: layer.origin.offset.x, y: layer.origin.offset.y },
        },
        kinds: layer.ops.reduce((counts, op) => {
          counts[op.op] = (counts[op.op] || 0) + 1;
          return counts;
        }, {}),
      })),
    titles: () =>
      state.titleRuns.map((run) => ({ title: run.title, text: run.text })),
    paintErrors: () => state.paintErrors.slice(),
  };

  layoutNow();
  updateStats();
  updatePeerLine();
  updateWmStrip();
  updateRoleUi();

  // An access URL (`#token=…`) is explicit intent: connect immediately. A
  // token remembered from a previous session only prefills the field.
  const fragmentToken = takeTokenFromLocation();
  const stored = fragmentToken || readToken();
  if (stored) els.token.value = stored;
  if (fragmentToken) connect();
})();
