// CSS lint (DESIGN.md §4 and §18.1). Runs in `dev/truckbed check`.
// Colours, font sizes and z-index come from tokens; layout uses logical properties; and
// nothing Chromium 85 (2022 TVs) can't parse gets through. Lightning CSS lowers `inset`,
// symmetric logical shorthands and nesting, so those are allowed; direction-dependent ones
// it can only lower with `:lang()` selectors Chromium 85 rejects (see below, and the
// `:lang(` guard in scripts/check-budget.mjs).
const chromium85Bans = {
  // Unsupported before Chromium 88-105; a selector list containing one is dropped whole.
  "selector-pseudo-class-disallowed-list": [["has", "is", "where"], { message: "Not in Chromium 85 (DESIGN.md §18.1)" }],
  "property-disallowed-list": [
    ["aspect-ratio", "container", "container-type", "container-name", "accent-color", "translate", "scale", "rotate"],
    { message: "Not in Chromium 85 (DESIGN.md §18.1); use the padding box / transform instead" },
  ],
  "at-rule-disallowed-list": [["container", "layer"], { message: "Not in Chromium 85 (DESIGN.md §18.1)" }],
  "function-disallowed-list": [["color-mix", "oklch", "oklab", "lch", "lab"], { message: "Not in Chromium 85 (DESIGN.md §18.1)" }],
  "unit-disallowed-list": [["dvh", "svh", "lvh", "dvw", "svw", "lvw", "cqw", "cqh", "cqi", "lh", "rlh"], { message: "Not in Chromium 85 (DESIGN.md §18.1)" }],
};

/** @type {import('stylelint').Config} */
export default {
  rules: {
    ...chromium85Bans,
    "color-no-hex": [true, { message: "Use a colour token from tokens.css (DESIGN.md §4.1)" }],
    "color-named": ["never", { message: "Use a colour token from tokens.css (DESIGN.md §4.1)" }],
    "function-disallowed-list": [
      [...chromium85Bans["function-disallowed-list"][0], "rgb", "rgba", "hsl", "hsla"],
      { message: "Use a token from tokens.css (DESIGN.md §4.1); Chromium 85 lacks newer colour functions" },
    ],
    "declaration-property-value-disallowed-list": [
      {
        "font-size": ["/px$/"],
        "z-index": ["/^-?\\d+$/"],
      },
      { message: "Use a type/z-index token (DESIGN.md §4.2, §4.6)" },
    ],
    // Logical properties so RTL works (DESIGN.md §14).
    "property-disallowed-list": [
      [
        ...chromium85Bans["property-disallowed-list"][0],
        // Lightning CSS lowers these to `left`/`right` behind `:not(:lang(ar),…)`, a selector
        // Chromium 85 drops: the rule silently does nothing on 2022 TVs. Write `left`/`right`
        // with a `[dir="rtl"] &` override instead (DESIGN.md §18.1).
        "inset-inline-start", "inset-inline-end",
        // Chromium 87 shorthands. Lightning CSS lowers them only for literal values; with
        // var() (i.e. tokens, so always) they ship as-is and Chromium 85 drops them. Use the
        // longhands (`padding-inline-start`/`-end`, since Chromium 69), or top/bottom/left/right.
        "padding-inline", "padding-block", "margin-inline", "margin-block",
        "scroll-padding-inline", "scroll-padding-block", "scroll-margin-inline", "scroll-margin-block",
        "inset-inline", "inset-block",
        "border-start-start-radius", "border-start-end-radius", "border-end-start-radius", "border-end-end-radius",
        "margin-left", "margin-right", "padding-left", "padding-right",
        "border-left", "border-right", "text-align-last",
        "width", "height", "min-width", "max-width", "min-height", "max-height",
        "margin-top", "margin-bottom", "padding-top", "padding-bottom",
      ],
      { message: "Use the logical property (DESIGN.md §14), or physical left/right plus a [dir=rtl] override where Lightning CSS can't lower it for Chromium 85 (§18.1)" },
    ],
    // `:focus-visible` alone drops the whole rule on Chromium 85; pair :focus with :not(:focus-visible).
    "selector-disallowed-list": [["/(^|[^(]):focus-visible/"], { message: "Bare :focus-visible: use :focus plus :focus:not(:focus-visible) (DESIGN.md §18.1)" }],
  },
  overrides: [
    {
      // The token and theme files are where raw values live.
      files: ["src/styles/tokens.css", "src/styles/themes.css"],
      // `rgb()`/`hsl()` are fine here; the Chromium 85 function bans still apply.
      rules: {
        "color-no-hex": null,
        "function-disallowed-list": chromium85Bans["function-disallowed-list"],
        "declaration-property-value-disallowed-list": null,
      },
    },
  ],
};