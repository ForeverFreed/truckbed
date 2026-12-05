import { expect, test } from "@playwright/test";
import { countdownPlan, pickAudioTrack, pickSubtitleTrack, type SeriesTrackPreferences } from "../src/lib/seriesPlayback";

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

test("next-episode countdown honours the autoplay preference and stops on cancel", () => {
  expect(countdownPlan(false, true, 10)).toEqual({ show: true, autoplay: false, remainingSec: null });
  expect(countdownPlan(true, true, 10)).toEqual({ show: true, autoplay: true, remainingSec: 10 });
  expect(countdownPlan(true, false, 10)).toEqual({ show: false, autoplay: false, remainingSec: null });
});
