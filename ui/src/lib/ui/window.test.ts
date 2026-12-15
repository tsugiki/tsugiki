import { readdirSync, readFileSync } from "node:fs";
import { expect, it } from "vitest";

const WINDOW_CSS = "src/lib/ui/window.css";

/** Every component, stylesheet and script in src but the tests, by path. They come from disk: an `?raw`
 * import hands a test each stylesheet as "". */
const sources: Record<string, string> = Object.fromEntries(
  readdirSync("src", { recursive: true, encoding: "utf8" })
    .map((path) => `src/${path.split(/[\\/]/).join("/")}`)
    .filter((path) => /\.(svelte|css|ts)$/.test(path) && !/\.(test|bench)\.ts$/.test(path))
    .map((path) => [path, readFileSync(path, "utf8")]),
);

const windowCss = sources[WINDOW_CSS] ?? "";

/** Each line of `source` that picks a font family: `font-family`, Svelte's `style:font-family`, or a
 * `font` shorthand that does more than inherit. */
const fontFamilies = (source: string) =>
  source
    .split("\n")
    .filter((line) => /\bfont-family\s*[:=]/.test(line) || /\bfont\s*[:=](?!\s*inherit\s*;)/.test(line));

it("finds a component's own font family", () => {
  expect(
    fontFamilies(
      '  font-family: serif;\n  font: 12px monospace;\n  font: inherit;\n  font-size: 1px;\n<p style:font-family="serif">',
    ),
  ).toEqual(["  font-family: serif;", "  font: 12px monospace;", '<p style:font-family="serif">']);
});

// window.css gives the fonts (#598), so the window keeps to two of them.
it("leaves the font family to the window's stylesheet", () => {
  const found = Object.entries(sources)
    .filter(([path]) => /\.(svelte|css)$/.test(path) && path !== WINDOW_CSS)
    .flatMap(([path, source]) => fontFamilies(source).map((line) => `${path}: ${line.trim()}`));

  expect(Object.keys(sources).length).toBeGreaterThan(10);
  expect(windowCss).toContain(":root");
  expect(found).toEqual([]);
});

/** Each z-index that `source` sets, as written: in a rule, a Svelte `style:z-index` or a script's
 * `zIndex`. */
const zIndices = (source: string) =>
  [...source.matchAll(/\b(?:z-index|zIndex)\s*[:=]\s*(?:"([^"]*)"|'([^']*)'|\{([^}]*)\}|([^;,}\n]*))/g)].map(
    (match) => (match[1] ?? match[2] ?? match[3] ?? match[4] ?? "").trim(),
  );

/** The stacking layers window.css names on the root, as `--layer-overlay: 10;`. */
const layers = new Map(
  [...windowCss.matchAll(/^\s*--layer-([\w-]+):\s*(\d+);/gm)].map((match) => [match[1], Number(match[2])]),
);

/** Whether a z-index is a whole number below the lowest layer, or names a layer. */
const fits = (value: string) => {
  const layer = /^var\(--layer-([\w-]+)\)$/.exec(value)?.[1];
  return layer ? layers.has(layer) : /^\d+$/.test(value) && Number(value) < Math.min(...layers.values());
};

/** The opening tag of each element in `source`'s markup whose test id ends in `-scrim`, as written or as a
 * template literal. A tag runs to the
 * first `>` outside quotes and `{…}`, so an arrow function in a handler doesn't end it. A `<` inside the
 * `<script>` or `<style>` block starts no tag. */
const scrimTags = (source: string) => {
  const blocks = [...source.matchAll(/<(script|style)\b[\s\S]*?<\/\1>/g)].map(({ index, 0: block }) => [
    index,
    index + block.length,
  ]);
  return [...source.matchAll(/<[a-zA-Z]/g)]
    .filter(({ index }) => !blocks.some(([start = 0, end = 0]) => index >= start && index < end))
    .map(({ index }) => {
      let depth = 0;
      let quote = "";
      for (let i = index + 1; i < source.length; i++) {
        const c = source[i];
        if (quote) quote = c === quote ? "" : quote;
        else if (c === '"' || c === "'" || c === "`") quote = c;
        else if (c === "{") depth++;
        else if (c === "}") depth--;
        else if (c === ">" && depth === 0) return source.slice(index, i + 1);
      }
      return source.slice(index);
    })
    .filter((tag) => /\bdata-testid=(?:"[\w-]+-scrim"|\{`[^`]*-scrim`\})/.test(tag));
};

/** Whether `tag` carries the `scrim` class among its classes. */
const hasScrimClass = (tag: string) =>
  /\bclass="([^"]*)"/.exec(tag)?.[1]?.split(/\s+/).includes("scrim") ?? false;

it("reads each z-index as written, and finds each scrim's tag", () => {
  expect(
    zIndices(
      '  z-index: 2;\n<p style:z-index="30" style:z-index={20}>\n  z-index: var(--layer-hud);\nel.style.zIndex = String(z);\n{ zIndex: 5, top: 0 }',
    ),
  ).toEqual(["2", "30", "20", "var(--layer-hud)", "String(z)", "5"]);
  expect(
    scrimTags(
      '<script>const t = `<p data-testid="t-scrim">`;</script>\n<style>a<b[data-testid="s-scrim"] {}</style>\n<div class="scrim wide" data-testid="a-scrim" onmousedown={() => close()}>\n<div data-testid="b">\n<div data-testid={`${id}-scrim`}>',
    ),
  ).toEqual([
    '<div class="scrim wide" data-testid="a-scrim" onmousedown={() => close()}>',
    "<div data-testid={`${id}-scrim`}>",
  ]);
  expect(hasScrimClass('<div class="scrim wide">')).toBe(true);
  expect(hasScrimClass('<div class="scrimmed">')).toBe(false);
});

// A sticky bar or an icon in a pane painted over the palette's text box (#703). The palette and the dialogs
// sit on window.css's scrim, on the overlay layer, and nothing else in the window reaches it.
it("keeps every z-index under the overlay layer, apart from the layers themselves", () => {
  const found = Object.entries(sources).flatMap(([path, source]) =>
    zIndices(source)
      .filter((value) => !fits(value))
      .map((value) => `${path}: ${value}`),
  );

  expect(layers.get("overlay")).toBeGreaterThan(0);
  expect(layers.get("hud")).toBeGreaterThan(layers.get("overlay") ?? Infinity);
  expect(found).toEqual([]);
});

/** Each block in `css` as the selectors before it, split at their commas, and the text inside it, in the
 * order the blocks close. A rule inside an at-rule, such as a keyframe or a rule under `@media`, reads as a
 * rule of its own, and the at-rule's text leaves it out. Comments count for nothing. */
const rulesOf = (css: string) => {
  const rules: { selectors: string[]; body: string }[] = [];
  /** The selectors before each block still open, innermost last. */
  const open: string[] = [];
  let text = "";
  for (let at = 0; at < css.length; at++) {
    const c = css.charAt(at);
    if (css.startsWith("/*", at)) {
      const end = css.indexOf("*/", at + 2);
      at = end < 0 ? css.length : end + 1;
    } else if (c === "{") {
      open.push(text);
      text = "";
    } else if (c === "}") {
      const selectors = (open.pop() ?? "").split(",").map((selector) => selector.trim());
      rules.push({ selectors, body: text });
      text = "";
    } else {
      text += c;
    }
  }
  return rules;
};

/** The bodies of the rules in `css` with a selector that `wanted` takes. */
const bodiesOf = (css: string, wanted: (selector: string) => boolean) =>
  rulesOf(css)
    .filter((rule) => rule.selectors.some(wanted))
    .map((rule) => rule.body);

it("reads a stylesheet's rules, nested ones and those with a comment among their selectors too", () => {
  const css =
    "/* A note. */\n.a,\n.b.c {\n  top: 0;\n}\n\n@media (x) {\n  .d /* over */ {\n    left: 0;\n  }\n}\n";

  expect(rulesOf(css)).toEqual([
    { selectors: [".a", ".b.c"], body: "\n  top: 0;\n" },
    { selectors: [".d"], body: "\n    left: 0;\n  " },
    { selectors: ["@media (x)"], body: "\n" },
  ]);
  expect(bodiesOf(css, (selector) => selector.startsWith(".b"))).toEqual(["\n  top: 0;\n"]);
  expect(rulesOf("/* Never closed")).toEqual([]);
});

// Each dialog and the palette drew its own scrim and box, until Dialog.svelte drew them for all (#857).
it("puts each overlay on the scrim, from Dialog.svelte, and the performance HUD above it", () => {
  const scrimRule = bodiesOf(windowCss, (selector) => selector === ".scrim").join("");
  const drawn = Object.entries(sources).flatMap(([path, source]) =>
    scrimTags(source).map((tag) => ({ path, scrim: hasScrimClass(tag) })),
  );

  expect(zIndices(scrimRule)).toEqual(["var(--layer-overlay)"]);
  expect(drawn).toEqual([{ path: "src/lib/ui/Dialog.svelte", scrim: true }]);
  expect(zIndices(sources["src/lib/ui/PerformanceHud.svelte"] ?? "")).toEqual(["var(--layer-hud)"]);
});

// The file view and the Definition peek drew their code at the window's 14px, and marked the line Go to
// definition landed on in another colour than the diff's (#754). window.css now gives both, once, and the
// component tests check that the code and its landed line take the classes.
it("draws code at one size, and the line Go to definition lands on in one colour, from window.css", () => {
  const diff = sources["src/lib/ui/DiffRows.svelte"] ?? "";
  const peek = sources["src/lib/ui/PeekCode.svelte"] ?? "";
  const styleOf = (source: string) => /<style>([\s\S]*)<\/style>/.exec(source)?.[1] ?? "";
  const marks = bodiesOf(styleOf(diff), (selector) => /^\.mark\b/.test(selector));

  expect(bodiesOf(windowCss, (selector) => selector === ".code-lines")).toEqual([
    expect.stringContaining("font-size: 12px;"),
  ]);
  expect(bodiesOf(windowCss, (selector) => selector === ".code-lines .landed")).toEqual([
    expect.stringContaining("var(--find-current)"),
  ]);
  expect([styleOf(diff), styleOf(peek)].filter((style) => style.includes("font-size"))).toEqual([]);
  expect(marks.length).toBeGreaterThan(0);
  expect(marks.filter((body) => body.includes("background"))).toEqual([]);
});

/** Extracts the percentage from `color-mix(in srgb, var(--<token>) <pct>%, transparent)` in `body`. */
const mixPercent = (body: string, token: string) => {
  const match = new RegExp(
    `color-mix\\(in srgb,\\s*var\\(--${token}\\)\\s*(\\d+(?:\\.\\d+)?)%,\\s*transparent\\)`,
  ).exec(body);
  return match === null ? NaN : Number(match[1]);
};

type Rgb = [number, number, number];

/** Parses a `#rrggbb` hex colour into sRGB channels in `[0, 255]`. */
const hexRgb = (hex: string): Rgb => [
  Number.parseInt(hex.slice(1, 3), 16),
  Number.parseInt(hex.slice(3, 5), 16),
  Number.parseInt(hex.slice(5, 7), 16),
];

/** Alpha-composites `fg` at `percent`% over opaque `bg` in sRGB. */
const over = (bg: Rgb, fg: Rgb, percent: number): Rgb => {
  const alpha = percent / 100;
  return [
    bg[0] * (1 - alpha) + fg[0] * alpha,
    bg[1] * (1 - alpha) + fg[1] * alpha,
    bg[2] * (1 - alpha) + fg[2] * alpha,
  ];
};

const rgbDistance = (a: Rgb, b: Rgb) => Math.hypot(a[0] - b[0], a[1] - b[1], a[2] - b[2]);

/** The built-in light and dark themes' relevant `[colors]` tokens, matching `docs/devel/themes.md`. */
const BUILTIN_THEMES = [
  {
    name: "VS Code Light Modern",
    kind: "light",
    bg: "#ffffff",
    accent: "#005fb8",
    add: "#48a14d",
    del: "#e51400",
    findCurrent: "#a8ac94",
  },
  {
    name: "Gruvbox Light Hard",
    kind: "light",
    bg: "#f9f5d7",
    accent: "#076678",
    add: "#79740e",
    del: "#9d0006",
    findCurrent: "#d5c4a1",
  },
  {
    name: "VS Code Dark Modern",
    kind: "dark",
    bg: "#1f1f1f",
    accent: "#4daafc",
    add: "#2ea043",
    del: "#f85149",
    findCurrent: "#515c6a",
  },
  {
    name: "Gruvbox Dark Hard",
    kind: "dark",
    bg: "#1d2021",
    accent: "#83a598",
    add: "#b8bb26",
    del: "#fb4934",
    findCurrent: "#665c54",
  },
] as const;

// The picked line layers a quieter accent tint over added, removed, landed and context backgrounds, distinct
// from the stronger picked-word tint and the destination marker across all built-in light and dark themes
// (#1239).
it("layers a quieter picked-line tint over diff and landed backgrounds, distinct in light and dark themes", () => {
  const rule = (selector: string) => bodiesOf(windowCss, (s) => s === selector).join("");
  const pickedLineRule = rule(".code-lines .picked-line");
  const pickedWordRule = rule(".code-lines .text .picked");
  const occurrenceRule = rule(".code-lines .text .occurrence");
  const addedRule = rule(".code-lines .added");
  const removedRule = rule(".code-lines .removed");
  const landedRule = rule(".code-lines .landed");

  expect(pickedLineRule).toContain("background-image: linear-gradient(");
  for (const base of [addedRule, removedRule, landedRule]) {
    expect(base).toContain("background-color:");
    expect(base).not.toMatch(/\bbackground\s*:/);
  }

  const linePct = mixPercent(pickedLineRule, "accent");
  const occurrencePct = mixPercent(occurrenceRule, "accent");
  const wordPct = mixPercent(pickedWordRule, "accent");
  const addPct = mixPercent(addedRule, "add");
  const delPct = mixPercent(removedRule, "del");
  const landedPct = mixPercent(landedRule, "find-current");

  expect(linePct).toBeGreaterThan(0);
  expect(linePct).toBeLessThan(occurrencePct);
  expect(occurrencePct).toBeLessThan(wordPct);
  expect(new Set(BUILTIN_THEMES.map((theme) => theme.kind))).toEqual(new Set(["light", "dark"]));

  for (const theme of BUILTIN_THEMES) {
    const bg = hexRgb(theme.bg);
    const accent = hexRgb(theme.accent);
    const add = hexRgb(theme.add);
    const del = hexRgb(theme.del);
    const findCurrent = hexRgb(theme.findCurrent);
    const pickedLine = over(bg, accent, linePct);
    const pickedWord = over(pickedLine, accent, wordPct);
    const added = over(bg, add, addPct);
    const addedPicked = over(added, accent, linePct);
    const removed = over(bg, del, delPct);
    const removedPicked = over(removed, accent, linePct);
    const landed = over(bg, findCurrent, landedPct);

    // Distinct from plain background, stronger word highlight, and landed marker.
    expect(rgbDistance(pickedLine, bg), theme.name).toBeGreaterThan(10);
    expect(rgbDistance(pickedWord, pickedLine), theme.name).toBeGreaterThan(25);
    expect(rgbDistance(pickedLine, landed), theme.name).toBeGreaterThan(10);
    // Layered over added/removed: keeps its diff colour while shifting towards the accent.
    expect(rgbDistance(addedPicked, added), theme.name).toBeGreaterThan(10);
    expect(rgbDistance(addedPicked, pickedLine), theme.name).toBeGreaterThan(15);
    expect(rgbDistance(addedPicked, added), theme.name).toBeLessThan(rgbDistance(addedPicked, removed));
    expect(rgbDistance(removedPicked, removed), theme.name).toBeGreaterThan(10);
    expect(rgbDistance(removedPicked, pickedLine), theme.name).toBeGreaterThan(15);
    expect(rgbDistance(removedPicked, removed), theme.name).toBeLessThan(rgbDistance(removedPicked, added));
  }
});
