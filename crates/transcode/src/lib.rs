//! Playback: deciding how a client plays a file, and producing HLS for it with ffmpeg.
//!
//! * [`decision`]: direct play, remux or transcode, from what the client can decode.
//! * [`session`]: playback sessions running ffmpeg jobs, restarted on seeks.
//! * [`slots`]: the limits on how many videos are converted at once.
//! * [`ladder`]: the ABR renditions a session offers.
//! * [`hls`] and [`mp4`]: playlists and the bits of MP4 needed to file segments.
//! * [`command`]: ffmpeg command lines and the [`command::VideoEncoder`] backends.
//! * [`hardware`]: what the transcoding hardware can do, as the GPU backends report it.
//! * [`vaapi`]: the VAAPI backend (AMD/Intel GPUs) and device probing.
//! * [`nvenc`]: the NVENC backend (NVIDIA GPUs) and its probing.
//! * [`subtitles`]: subtitle tracks, WebVTT conversion and burn-in preparation.
//! * [`tail`]: where a file's video ends.
//! * [`in_flight`]: merging identical runs in flight, of subtitle conversions and the like.

pub mod command;
pub mod decision;
pub mod hardware;
pub mod hls;
pub mod in_flight;
pub mod ladder;
pub mod mp4;
pub mod nvenc;
pub mod session;
pub mod slots;
pub mod subtitles;
pub mod tail;
pub mod vaapi;

pub use command::{EncoderKind, Software, VideoEncoder};
pub use decision::{ClientCapabilities, Decision, PlayMode, Reason};
pub use hardware::{CodecSwitch, CodecUnavailable, GpuCaps, HardwareInfo, VideoCodec};
pub use in_flight::InFlight;
pub use nvenc::Nvenc;
pub use session::{
    FailureHook, RenditionInfo, SessionError, SessionInfo, SessionSpec, TranscodeConfig,
    TranscodeFailure, TranscodeManager,
};
pub use vaapi::Vaapi;
