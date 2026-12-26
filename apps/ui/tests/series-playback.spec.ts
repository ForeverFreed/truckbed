import { expect } from "@playwright/test";
import { canonicalLanguage, sameLanguage } from "../src/lib/languages";
import {
  countdownPlan,
  pickAudioTrack,
  pickSubtitleTrack,
  type LanguageDefaults,
  type SeriesTrackPreferences,
  type SubtitleCandidate,
} from "../src/lib/seriesPlayback";
import { test } from "./test";

// Pure logic: no page needed, so it runs once, in the `logic` project (playwright.config.ts).

test("audio and subtitle matching falls back cleanly across episodes", () => {
  const saved: SeriesTrackPreferences = {
    audio: { language: "jpn", title: "Original", channels: 6 },
    subtitle: { language: "eng", title: "Dialogue", isForced: false, isHearingImpaired: true, burn: false },
  };
  expect(
    pickAudioTrack(saved.audio, [
      { index: 1, language: "eng", title: "Dub", channels: 6, isDefault: true },
      { index: 2, language: "jpn", title: "Stereo", channels: 2, isDefault: false },
      { index: 3, language: "jpn", title: "Original", channels: 6, isDefault: false },
    ]),
  ).toBe(3);

  expect(
    pickSubtitleTrack(saved.subtitle, [
      { key: "s2", language: "eng", title: "Signs", isForced: true, isHearingImpaired: false, format: "text" },
      { key: "s3", language: "eng", title: "Dialogue", isForced: false, isHearingImpaired: true, format: "text" },
    ]),
  ).toEqual({ key: "s3", burn: false });

  expect(pickSubtitleTrack(null, [{ key: "s3", language: "eng", title: "Dialogue", isForced: false, isHearingImpaired: false, format: "text" }])).toEqual({
    key: null,
    burn: false,
  });
});

test("a remembered audio choice without a channel count doesn't score on channels", () => {
  const tracks = [
    { index: 1, language: "eng", channels: 6, isDefault: true },
    { index: 2, language: "jpn", channels: 2 },
    { index: 3, language: "jpn" },
  ];
  // Language alone decides: the first Japanese stream, not the one whose missing channel
  // count "equals" the missing one in the memory.
  expect(pickAudioTrack({ language: "jpn" }, tracks)).toBe(2);
  expect(pickAudioTrack({ language: "jpn", channels: null }, tracks)).toBe(2);
});

test("a remembered choice matches its language however the next file writes it", () => {
  // Remembered from a file tagged `ger`; the next release says `deu`, another `de` or `de-AT`.
  for (const tag of ["deu", "de", "de-AT", "GER"]) {
    const audio = [
      { index: 1, language: "eng", channels: 6, isDefault: true },
      { index: 2, language: tag, channels: 2 },
    ];
    expect(pickAudioTrack({ language: "ger" }, audio), `audio tagged ${tag}`).toBe(2);
    const subtitles = [sub("s2", "eng"), sub("s3", tag)];
    const remembered = { language: "ger", isForced: false, isHearingImpaired: false, burn: false };
    expect(pickSubtitleTrack(remembered, subtitles), `subtitles tagged ${tag}`).toEqual({ key: "s3", burn: false });
  }
  // A track marked undetermined, picked by hand, is found again by the same mark.
  expect(pickAudioTrack({ language: "und" }, [{ index: 1, language: "eng", isDefault: true }, { index: 2, language: "und" }])).toBe(2);
});

test("a remembered choice tells the two forms of a code from another region", () => {
  const remembered = { language: "ger", title: "Dialogue", isForced: false, isHearingImpaired: false, burn: false };
  // `ger` and `deu` in one file are the same language: what else was remembered decides.
  expect(pickAudioTrack({ language: "ger", channels: 6 }, [{ index: 1, language: "ger", channels: 2 }, { index: 2, language: "deu", channels: 6 }])).toBe(2);
  expect(pickSubtitleTrack(remembered, [sub("s2", "ger", { isForced: true }), sub("s3", "deu", { title: "Dialogue" })])).toEqual({ key: "s3", burn: false });
  // Brazilian and European Portuguese aren't: the remembered one first, the other when it's the only one.
  const portuguese = { language: "pt-BR", isForced: false, isHearingImpaired: false, burn: false };
  expect(pickAudioTrack({ language: "pt-BR", channels: 6 }, [{ index: 1, language: "pt-PT", channels: 6 }, { index: 2, language: "pt_br", channels: 2 }])).toBe(2);
  expect(pickSubtitleTrack(portuguese, [sub("s2", "pt-PT"), sub("s3", "pt-BR", { isHearingImpaired: true })])).toEqual({ key: "s3", burn: false });
  expect(pickSubtitleTrack(portuguese, [sub("s2", "eng"), sub("s3", "por")])).toEqual({ key: "s3", burn: false });
});

test("next-episode countdown honors the autoplay preference and stops on cancel", () => {
  expect(countdownPlan(false, true, 10)).toEqual({ show: true, autoplay: false, remainingSec: null });
  expect(countdownPlan(true, true, 10)).toEqual({ show: true, autoplay: true, remainingSec: 10 });
  expect(countdownPlan(true, false, 10)).toEqual({ show: false, autoplay: false, remainingSec: null });
});

// ---- default languages (docs/decisions.md, "Default audio and subtitle languages") ----------

const UNSET: LanguageDefaults = { audioLanguage: null, subtitleLanguage: null, subtitleMode: null };
/** Every way of saying "no default languages anywhere". */
const NOTHING_SET = [undefined, null, UNSET];
const set = (d: Partial<LanguageDefaults>): LanguageDefaults => ({ ...UNSET, ...d });

const AUDIO = [
  { index: 1, language: "eng", title: "Commentary", isDefault: false, isCommentary: true },
  { index: 2, language: "eng", title: "Stereo", isDefault: false },
  { index: 3, language: "deu", title: "5.1", isDefault: true },
  { index: 4, language: "ger", title: "Stereo", isDefault: false },
  { index: 5, language: null, title: "Music", isDefault: false },
];

const sub = (key: string, language: string | null, extra: Partial<SubtitleCandidate> = {}): SubtitleCandidate => ({
  key,
  language,
  isForced: false,
  isHearingImpaired: false,
  format: "text",
  ...extra,
});

const SUBS = [
  sub("s1", "eng", { isForced: true }),
  sub("s2", "eng", { format: "image" }),
  sub("s3", "eng", { isHearingImpaired: true }),
  sub("s4", "eng"),
  sub("s5", "fra", { isDefault: true }),
  sub("s6", "ger", { isForced: true }),
  sub("s7", "spa", { format: "image" }),
];

test("with no default languages anywhere, the audio pick is what it was before they existed", () => {
  for (const nothing of NOTHING_SET) {
    // The file's default track, else the first.
    expect(pickAudioTrack(undefined, AUDIO, nothing)).toBe(3);
    expect(pickAudioTrack(null, AUDIO, nothing)).toBe(3);
    expect(pickAudioTrack(undefined, AUDIO.map((a) => ({ ...a, isDefault: false })), nothing)).toBe(1);
    expect(pickAudioTrack(undefined, [], nothing)).toBe(null);
    // A remembered choice that matches, and one that doesn't.
    expect(pickAudioTrack({ language: "eng", title: "Stereo" }, AUDIO, nothing)).toBe(2);
    expect(pickAudioTrack({ language: "jpn" }, AUDIO, nothing)).toBe(3);
  }
});

test("with no default languages anywhere, the subtitle pick is what it was before they existed", () => {
  for (const nothing of NOTHING_SET) {
    // No memory: no subtitles, not even a forced or a default-flagged track.
    expect(pickSubtitleTrack(undefined, SUBS, nothing, "ger")).toEqual({ key: null, burn: false });
    expect(pickSubtitleTrack(undefined, SUBS, nothing, "eng")).toEqual({ key: null, burn: false });
    // An explicit Off.
    expect(pickSubtitleTrack(null, SUBS, nothing, "ger")).toEqual({ key: null, burn: false });
    // A remembered choice that matches, and one that doesn't.
    expect(pickSubtitleTrack({ language: "spa", isForced: false, isHearingImpaired: false, burn: false }, SUBS, nothing, "eng")).toEqual({ key: "s7", burn: true });
    expect(pickSubtitleTrack({ language: "jpn", isForced: false, isHearingImpaired: false, burn: false }, SUBS, nothing, "ger")).toEqual({ key: null, burn: false });
  }
});

test("the audio language picks its first track that isn't a commentary, a default-flagged one first", () => {
  expect(pickAudioTrack(undefined, AUDIO, set({ audioLanguage: "eng" }))).toBe(2);
  // `ger`, `deu` and `de` are one language; of two matches the default-flagged one wins.
  expect(pickAudioTrack(undefined, AUDIO, set({ audioLanguage: "de" }))).toBe(3);
  expect(pickAudioTrack(undefined, AUDIO.map((a) => ({ ...a, isDefault: false })), set({ audioLanguage: "ger" }))).toBe(3);
  // Only a commentary in the language: as if nothing matched.
  expect(pickAudioTrack(undefined, AUDIO.slice(0, 1).concat(AUDIO.slice(2)), set({ audioLanguage: "eng" }))).toBe(3);
});

test("an audio language no track has leaves the file's default track", () => {
  expect(pickAudioTrack(undefined, AUDIO, set({ audioLanguage: "jpn" }))).toBe(3);
});

test("a remembered audio choice wins over the audio language", () => {
  expect(pickAudioTrack({ language: "eng", title: "Stereo" }, AUDIO, set({ audioLanguage: "ger" }))).toBe(2);
  // One that matches nothing here gives way to the default language.
  expect(pickAudioTrack({ language: "jpn" }, AUDIO, set({ audioLanguage: "eng" }))).toBe(2);
});

test("always: a full track in the subtitle language comes first, text before image", () => {
  const always = set({ subtitleMode: "always", subtitleLanguage: "en" });
  expect(pickSubtitleTrack(undefined, SUBS, always, "ger")).toEqual({ key: "s4", burn: false });
  // Without the plain text one: the full image track, then the hearing-impaired one.
  const without = (...keys: string[]) => SUBS.filter((s) => !keys.includes(s.key));
  expect(pickSubtitleTrack(undefined, without("s4"), always, "ger")).toEqual({ key: "s2", burn: true });
  expect(pickSubtitleTrack(undefined, without("s4", "s2"), always, "ger")).toEqual({ key: "s3", burn: false });
  // A forced-only track is no full track.
  expect(pickSubtitleTrack(undefined, without("s4", "s2", "s3"), always, "ita")).toEqual({ key: null, burn: false });
});

test("always: an image-format track is chosen when it is the only one in the language", () => {
  expect(pickSubtitleTrack(undefined, SUBS, set({ subtitleMode: "always", subtitleLanguage: "es-MX" }), "eng")).toEqual({ key: "s7", burn: true });
});

test("always without a subtitle language takes the file's default subtitle track, else the first", () => {
  expect(pickSubtitleTrack(undefined, SUBS, set({ subtitleMode: "always" }), "eng")).toEqual({ key: "s5", burn: false });
  const unflagged = SUBS.map((s) => ({ ...s, isDefault: false }));
  expect(pickSubtitleTrack(undefined, unflagged, set({ subtitleMode: "always" }), "eng")).toEqual({ key: "s1", burn: false });
});

test("audio isn't in the subtitle language: subtitles when the audio differs", () => {
  const mode = set({ subtitleMode: "audio_differs", subtitleLanguage: "eng" });
  expect(pickSubtitleTrack(undefined, SUBS, mode, "ger")).toEqual({ key: "s4", burn: false });
  // An untagged or undetermined audio track counts as another language.
  expect(pickSubtitleTrack(undefined, SUBS, mode, null)).toEqual({ key: "s4", burn: false });
  expect(pickSubtitleTrack(undefined, SUBS, mode, "und")).toEqual({ key: "s4", burn: false });
});

test("audio isn't in the subtitle language: off when the audio is in it, the forced track still shows", () => {
  const mode = set({ subtitleMode: "audio_differs", subtitleLanguage: "en" });
  expect(pickSubtitleTrack(undefined, SUBS, mode, "eng")).toEqual({ key: "s1", burn: false });
  expect(pickSubtitleTrack(undefined, SUBS.slice(1), mode, "eng")).toEqual({ key: null, burn: false });
});

test("audio isn't in the subtitle language: without a subtitle language it acts as off", () => {
  expect(pickSubtitleTrack(undefined, SUBS, set({ subtitleMode: "audio_differs" }), "spa")).toEqual({ key: null, burn: false });
  expect(pickSubtitleTrack(undefined, SUBS, set({ subtitleMode: "audio_differs" }), "deu")).toEqual({ key: "s6", burn: false });
});

test("off: no subtitles, except a forced track in the audio's language", () => {
  expect(pickSubtitleTrack(undefined, SUBS, set({ subtitleMode: "off", subtitleLanguage: "eng" }), "spa")).toEqual({ key: null, burn: false });
  expect(pickSubtitleTrack(undefined, SUBS, set({ subtitleMode: "off" }), "de")).toEqual({ key: "s6", burn: false });
});

test("always with no track in the subtitle language: the forced track in the audio's language", () => {
  expect(pickSubtitleTrack(undefined, SUBS, set({ subtitleMode: "always", subtitleLanguage: "jpn" }), "ger")).toEqual({ key: "s6", burn: false });
  expect(pickSubtitleTrack(undefined, SUBS, set({ subtitleMode: "always", subtitleLanguage: "jpn" }), "ita")).toEqual({ key: null, burn: false });
});

test("a remembered subtitle choice wins over the defaults, an explicit Off included", () => {
  const always = set({ subtitleMode: "always", subtitleLanguage: "eng" });
  expect(pickSubtitleTrack(null, SUBS, always, "ger")).toEqual({ key: null, burn: false });
  expect(pickSubtitleTrack({ language: "fra", isForced: false, isHearingImpaired: false, burn: false }, SUBS, always, "ger")).toEqual({ key: "s5", burn: false });
  // One that matches nothing here gives way to the defaults.
  expect(pickSubtitleTrack({ language: "jpn", isForced: false, isHearingImpaired: false, burn: false }, SUBS, always, "ger")).toEqual({ key: "s4", burn: false });
});

test("every form of a language code is one language", () => {
  const cases: [string | null | undefined, string | null][] = [
    ["de", "ger"],
    ["ger", "ger"],
    ["DEU", "ger"],
    ["de-AT", "ger"],
    ["fra", "fre"],
    ["fr", "fre"],
    ["zho", "chi"],
    ["zh_Hans", "chi"],
    ["nld", "dut"],
    ["pt-BR", "por"],
    ["und", null],
    ["xx", null],
    ["", null],
    [null, null],
  ];
  for (const [code, expected] of cases) expect(canonicalLanguage(code), String(code)).toBe(expected);
  expect(sameLanguage("ger", "deu")).toBe(true);
  expect(sameLanguage("pt-BR", "por")).toBe(true);
  expect(sameLanguage("eng", "ger")).toBe(false);
  // Codes outside the table match only themselves; untagged matches nothing.
  expect(sameLanguage("fil", "FIL")).toBe(true);
  expect(sameLanguage("und", "und")).toBe(false);
  expect(sameLanguage(null, null)).toBe(false);
});
