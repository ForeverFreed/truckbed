//! ABR ladders: the renditions a session offers, so the player can step down when the
//! connection (or the encoder) can't keep up.
//!
//! The top rendition is what [`crate::decision::decide`] picked for this client: the
//! original video (remux) or a transcode at the best size it may have. Below it come H.264
//! renditions at standard heights, each at most ~60% of the bitrate above it. Every rendition
//! carries the same audio and burned-in subtitle, so switching only changes the picture.
//! Lower renditions are encoded lazily, only while a player is fetching them.

use crate::decision::{Decision, PlayMode, VideoPlan, video_bitrate_for};

/// Heights offered below the top rendition, largest first.
pub const RUNG_HEIGHTS: [u32; 4] = [1080, 720, 480, 360];

/// A lower rendition must be at most this share of the height above it (no 1040p next to a
/// 1080p).
const MAX_HEIGHT_SHARE: f64 = 0.9;

/// Each lower rendition gets at most this share of the bitrate above it.
const MAX_BITRATE_SHARE: f64 = 0.6;

/// Below this, a rendition isn't worth watching.
pub(crate) const MIN_VIDEO_BITRATE: u64 = 300_000;

/// What the ladder needs to know about the source.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LadderSource {
    pub width: u32,
    pub height: u32,
    /// HDR video: lower renditions (8-bit H.264) are tone-mapped to SDR.
    pub hdr: bool,
    /// Whole-file bits per second, if known (the top rendition's bitrate when copying).
    pub bitrate: Option<u64>,
    /// The source video is H.264, like the lower renditions.
    pub h264: bool,
    /// The player can switch video codec mid-stream
    /// ([`crate::decision::ClientCapabilities::codec_switch`]).
    pub codec_switch: bool,
}

fn even(x: u32) -> u32 {
    (x / 2 * 2).max(2)
}

/// The renditions to offer, best first. `max_renditions` counts the top one; 1 (or a direct
/// play decision) gives just the top.
pub fn ladder(top: &Decision, source: &LadderSource, max_renditions: usize) -> Vec<Decision> {
    let mut out = vec![top.clone()];
    if top.mode == PlayMode::Direct || max_renditions <= 1 {
        return out;
    }
    // Lower renditions are H.264: below a copied HEVC/AV1/VP9 video they'd change the codec
    // mid-stream, which stalls players that can't (WebKitGTK's MSE has no `changeType`).
    if top.video == VideoPlan::Copy && !source.h264 && !source.codec_switch {
        return out;
    }
    let (mut above_height, mut above_bitrate, tonemap) = match &top.video {
        VideoPlan::Copy => (
            source.height,
            // Whole-file bitrate: the video is most of it.
            source
                .bitrate
                .unwrap_or_else(|| video_bitrate_for(source.height)),
            source.hdr,
        ),
        VideoPlan::Encode {
            height,
            bitrate,
            tonemap,
            ..
        } => (*height, *bitrate, *tonemap),
    };
    if above_height == 0 || source.height == 0 || source.width == 0 {
        return out;
    }
    for &height in &RUNG_HEIGHTS {
        if out.len() >= max_renditions {
            break;
        }
        if f64::from(height) > f64::from(above_height) * MAX_HEIGHT_SHARE {
            continue;
        }
        let bitrate =
            video_bitrate_for(height).min((above_bitrate as f64 * MAX_BITRATE_SHARE) as u64);
        if bitrate < MIN_VIDEO_BITRATE {
            break;
        }
        let height = even(height);
        let width =
            even((u64::from(source.width) * u64::from(height) / u64::from(source.height)) as u32);
        out.push(Decision {
            mode: PlayMode::Transcode,
            video: VideoPlan::Encode {
                codec: "h264".into(),
                width,
                height,
                bitrate,
                tonemap,
            },
            ..top.clone()
        });
        above_height = height;
        above_bitrate = bitrate;
    }
    out
}

/// `CODECS` value for an H.264 High rendition of this size: the level x264 and the GPU
/// encoders pick for it (frame size and rate within the level's limits). Used in the master
/// playlist for renditions that haven't been encoded yet.
pub fn h264_codec(width: u32, height: u32, frame_rate: Option<f64>) -> String {
    let macroblocks = u64::from(width.div_ceil(16)) * u64::from(height.div_ceil(16));
    let per_second = macroblocks as f64 * frame_rate.filter(|f| *f > 0.0).unwrap_or(30.0);
    // (level_idc, max frame size in macroblocks, max macroblocks per second), H.264 Table A-1.
    const LEVELS: [(u32, u64, f64); 9] = [
        (30, 1_620, 40_500.0),
        (31, 3_600, 108_000.0),
        (32, 5_120, 216_000.0),
        (40, 8_192, 245_760.0),
        (42, 8_704, 522_240.0),
        (50, 22_080, 589_824.0),
        (51, 36_864, 983_040.0),
        (52, 36_864, 2_073_600.0),
        (60, 139_264, 4_177_920.0),
    ];
    let level = LEVELS
        .iter()
        .find(|(_, frame, rate)| macroblocks <= *frame && per_second <= *rate)
        .map_or(62, |(l, ..)| *l);
    format!("avc1.6400{level:02x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decision::{AudioPlan, Burn, Reason};

    fn top(video: VideoPlan, mode: PlayMode) -> Decision {
        Decision {
            mode,
            reasons: vec![Reason::ContainerNotSupported],
            video_index: 0,
            video,
            audio_index: Some(1),
            audio: Some(AudioPlan::Copy),
            burn: None,
            subtitle_offset_ms: 0,
        }
    }

    fn heights(l: &[Decision]) -> Vec<(u32, u64)> {
        l.iter()
            .map(|d| match &d.video {
                VideoPlan::Copy => (0, 0),
                VideoPlan::Encode {
                    height, bitrate, ..
                } => (*height, *bitrate),
            })
            .collect()
    }

    const UHD: LadderSource = LadderSource {
        width: 3840,
        height: 2160,
        hdr: true,
        bitrate: Some(40_000_000),
        h264: false,
        codec_switch: true,
    };

    #[test]
    fn remux_top_gets_tonemapped_h264_rungs_below_it() {
        let l = ladder(&top(VideoPlan::Copy, PlayMode::Remux), &UHD, 4);
        assert_eq!(
            heights(&l),
            vec![
                (0, 0),
                (1080, 8_000_000),
                (720, 4_000_000),
                (480, 2_000_000)
            ]
        );
        for d in &l[1..] {
            assert_eq!(d.mode, PlayMode::Transcode);
            assert!(
                matches!(d.video, VideoPlan::Encode { tonemap: true, width, .. } if width % 2 == 0)
            );
            // Same audio for every rendition: switching never changes the sound.
            assert_eq!((d.audio_index, &d.audio), (Some(1), &Some(AudioPlan::Copy)));
        }
        assert!(matches!(l[1].video, VideoPlan::Encode { width: 1920, .. }));
    }

    #[test]
    fn transcode_top_steps_down_in_height_and_bitrate() {
        let enc = VideoPlan::Encode {
            codec: "h264".into(),
            width: 1280,
            height: 720,
            bitrate: 4_000_000,
            tonemap: false,
        };
        let src = LadderSource {
            width: 1920,
            height: 1080,
            hdr: false,
            bitrate: Some(10_000_000),
            h264: true,
            codec_switch: true,
        };
        let l = ladder(&top(enc, PlayMode::Transcode), &src, 6);
        assert_eq!(
            heights(&l),
            vec![(720, 4_000_000), (480, 2_000_000), (360, 1_000_000)]
        );
        assert!(matches!(
            l[2].video,
            VideoPlan::Encode {
                width: 640,
                tonemap: false,
                ..
            }
        ));
    }

    #[test]
    fn low_bitrate_sources_and_limits() {
        // A 2 Mbps 1080p remux: rungs stay below the source's own bitrate, and stop once
        // they'd be too starved to watch.
        let src = LadderSource {
            width: 1920,
            height: 1080,
            hdr: false,
            bitrate: Some(2_000_000),
            h264: true,
            codec_switch: true,
        };
        let l = ladder(&top(VideoPlan::Copy, PlayMode::Remux), &src, 8);
        assert_eq!(
            heights(&l),
            vec![(0, 0), (720, 1_200_000), (480, 720_000), (360, 432_000)]
        );
        // Off, or direct play: just the top.
        assert_eq!(
            ladder(&top(VideoPlan::Copy, PlayMode::Remux), &src, 1).len(),
            1
        );
        assert_eq!(
            ladder(&top(VideoPlan::Copy, PlayMode::Direct), &src, 4).len(),
            1
        );
        // A 1040p source doesn't get a 1080p (or near-1080p) rung.
        let odd = LadderSource {
            height: 1040,
            ..src
        };
        assert_eq!(
            heights(&ladder(&top(VideoPlan::Copy, PlayMode::Remux), &odd, 2))[1].0,
            720
        );
    }

    #[test]
    fn no_codec_change_for_players_that_cant_switch() {
        let stuck = LadderSource {
            codec_switch: false,
            ..UHD
        };
        // A copied HEVC top: H.264 rungs below it would change the codec mid-stream.
        assert_eq!(
            ladder(&top(VideoPlan::Copy, PlayMode::Remux), &stuck, 4).len(),
            1
        );
        // A copied H.264 top keeps its rungs: they're H.264 too.
        let h264 = LadderSource {
            h264: true,
            ..stuck
        };
        assert_eq!(
            ladder(&top(VideoPlan::Copy, PlayMode::Remux), &h264, 4).len(),
            4
        );
        // So does a transcoded top, whatever the source: every rung is H.264.
        let enc = VideoPlan::Encode {
            codec: "h264".into(),
            width: 1920,
            height: 1080,
            bitrate: 8_000_000,
            tonemap: true,
        };
        assert_eq!(ladder(&top(enc, PlayMode::Transcode), &stuck, 4).len(), 4);
    }

    #[test]
    fn burn_in_is_kept_on_every_rung() {
        let mut t = top(VideoPlan::Copy, PlayMode::Remux);
        t.burn = Some(Burn::Image { index: 3 });
        let l = ladder(&t, &UHD, 3);
        assert!(l.iter().all(|d| d.burn == Some(Burn::Image { index: 3 })));
    }

    #[test]
    fn h264_levels() {
        assert_eq!(h264_codec(640, 360, Some(24.0)), "avc1.64001e");
        assert_eq!(h264_codec(1280, 720, Some(30.0)), "avc1.64001f");
        assert_eq!(h264_codec(1920, 1080, Some(23.976)), "avc1.640028");
        assert_eq!(h264_codec(1920, 1080, Some(60.0)), "avc1.64002a");
        assert_eq!(h264_codec(3840, 2160, Some(30.0)), "avc1.640033");
    }
}
