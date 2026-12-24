//! Just enough ISO-BMFF (MP4) reading for HLS packaging:
//! * track ids, handler types, timescales and RFC 6381 codec strings from an init segment;
//! * per-track decode start times (`tfdt`) of a media segment.

/// One box: its type and payload (header stripped).
fn boxes(data: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> {
    let mut rest = data;
    std::iter::from_fn(move || {
        if rest.len() < 8 {
            return None;
        }
        let size32 = u32::from_be_bytes(rest[0..4].try_into().ok()?) as u64;
        let kind: [u8; 4] = rest[4..8].try_into().ok()?;
        let (header, size) = match size32 {
            0 => (8, rest.len() as u64),
            1 => {
                let large = u64::from_be_bytes(rest.get(8..16)?.try_into().ok()?);
                (16, large)
            }
            n => (8, n),
        };
        let size = usize::try_from(size).ok()?;
        if size < header || size > rest.len() {
            return None;
        }
        let payload = &rest[header..size];
        rest = &rest[size..];
        Some((kind, payload))
    })
}

fn child<'a>(data: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(data).find(|(k, _)| k == kind).map(|(_, p)| p)
}

fn be_u32(data: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?))
}

fn be_u64(data: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(data.get(at..at + 8)?.try_into().ok()?))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub id: u32,
    /// `vide`, `soun`, `subt`, ...
    pub handler: [u8; 4],
    pub timescale: u32,
    /// RFC 6381 codec string (`avc1.640028`, `mp4a.40.2`, ...), when recognized.
    pub codec: Option<String>,
}

impl Track {
    pub fn is_video(&self) -> bool {
        &self.handler == b"vide"
    }
}

/// Tracks of an init segment (`ftyp` + `moov`).
pub fn parse_init(data: &[u8]) -> Vec<Track> {
    let Some(moov) = child(data, b"moov") else {
        return Vec::new();
    };
    boxes(moov)
        .filter(|(k, _)| k == b"trak")
        .filter_map(|(_, trak)| parse_trak(trak))
        .collect()
}

fn parse_trak(trak: &[u8]) -> Option<Track> {
    let tkhd = child(trak, b"tkhd")?;
    let id = if tkhd.first()? == &1 {
        be_u32(tkhd, 20)?
    } else {
        be_u32(tkhd, 12)?
    };
    let mdia = child(trak, b"mdia")?;
    let mdhd = child(mdia, b"mdhd")?;
    let timescale = if mdhd.first()? == &1 {
        be_u32(mdhd, 20)?
    } else {
        be_u32(mdhd, 12)?
    };
    let handler: [u8; 4] = child(mdia, b"hdlr")?.get(8..12)?.try_into().ok()?;
    let codec = child(mdia, b"minf")
        .and_then(|minf| child(minf, b"stbl"))
        .and_then(|stbl| child(stbl, b"stsd"))
        .and_then(|stsd| stsd.get(8..))
        .and_then(|entries| boxes(entries).next())
        .and_then(|(kind, entry)| codec_string(kind, entry));
    Some(Track {
        id,
        handler,
        timescale,
        codec,
    })
}

/// Sample entry header sizes before child boxes: visual 78, audio 28 bytes.
const VISUAL_ENTRY: usize = 78;
const AUDIO_ENTRY: usize = 28;

fn codec_string(kind: [u8; 4], entry: &[u8]) -> Option<String> {
    let fourcc = std::str::from_utf8(&kind).ok()?;
    match &kind {
        b"avc1" | b"avc3" => {
            let avcc = child(entry.get(VISUAL_ENTRY..)?, b"avcC")?;
            Some(format!(
                "{fourcc}.{:02X}{:02X}{:02X}",
                avcc.get(1)?,
                avcc.get(2)?,
                avcc.get(3)?
            ))
        }
        b"hvc1" | b"hev1" => {
            let hvcc = child(entry.get(VISUAL_ENTRY..)?, b"hvcC")?;
            hevc_string(fourcc, hvcc)
        }
        b"av01" => {
            let av1c = child(entry.get(VISUAL_ENTRY..)?, b"av1C")?;
            av1_string(av1c)
        }
        b"mp4a" => {
            let esds = child(entry.get(AUDIO_ENTRY..)?, b"esds")?;
            Some(mp4a_string(esds.get(4..)?).unwrap_or_else(|| "mp4a.40.2".into()))
        }
        b"ac-3" => Some("ac-3".into()),
        b"ec-3" => Some("ec-3".into()),
        b"Opus" => Some("opus".into()),
        b"fLaC" => Some("flac".into()),
        _ => None,
    }
}

/// `hvc1.{space}{profile}.{compat}.{tier}{level}.{constraints}` (ISO/IEC 14496-15 annex E).
fn hevc_string(fourcc: &str, c: &[u8]) -> Option<String> {
    let b1 = *c.get(1)?;
    let space = ["", "A", "B", "C"][usize::from(b1 >> 6)];
    let tier = if b1 & 0x20 != 0 { 'H' } else { 'L' };
    let profile = b1 & 0x1f;
    let compat = be_u32(c, 2)?.reverse_bits();
    let constraints = c.get(6..12)?;
    let level = c.get(12)?;
    let keep = constraints
        .iter()
        .rposition(|b| *b != 0)
        .map_or(0, |i| i + 1);
    let mut s = format!("{fourcc}.{space}{profile}.{compat:X}.{tier}{level}");
    for b in &constraints[..keep] {
        s.push_str(&format!(".{b:X}"));
    }
    Some(s)
}

/// `av01.{profile}.{level}{tier}.{bit depth}` (AV1 Codec ISO Media File Format Binding,
/// "Codecs Parameter String").
fn av1_string(c: &[u8]) -> Option<String> {
    let (b1, b2) = (*c.get(1)?, *c.get(2)?);
    let profile = b1 >> 5;
    let level = b1 & 0x1f;
    let tier = if b2 & 0x80 != 0 { 'H' } else { 'M' };
    let high_bitdepth = b2 & 0x40 != 0;
    let twelve_bit = b2 & 0x20 != 0;
    let depth = match (high_bitdepth, twelve_bit) {
        (false, _) => 8,
        (true, false) => 10,
        (true, true) => 12,
    };
    Some(format!("av01.{profile}.{level:02}{tier}.{depth:02}"))
}

/// Walks ES_Descriptor → DecoderConfigDescriptor (→ DecoderSpecificInfo).
fn mp4a_string(es: &[u8]) -> Option<String> {
    fn descriptor(data: &[u8]) -> Option<(u8, &[u8], &[u8])> {
        let tag = *data.first()?;
        let mut len = 0usize;
        let mut i = 1;
        loop {
            let b = *data.get(i)?;
            len = (len << 7) | usize::from(b & 0x7f);
            i += 1;
            if b & 0x80 == 0 || i > 4 {
                break;
            }
        }
        let body = data.get(i..i + len)?;
        Some((tag, body, &data[i + len..]))
    }
    let (tag, es_body, _) = descriptor(es)?;
    if tag != 3 {
        return None;
    }
    let flags = *es_body.get(2)?;
    let mut at = 3;
    if flags & 0x80 != 0 {
        at += 2;
    }
    if flags & 0x40 != 0 {
        at += 1 + usize::from(*es_body.get(at)?);
    }
    if flags & 0x20 != 0 {
        at += 2;
    }
    let (tag, dc, _) = descriptor(es_body.get(at..)?)?;
    if tag != 4 {
        return None;
    }
    let oti = *dc.first()?;
    if oti != 0x40 {
        return Some(format!("mp4a.{oti:02X}"));
    }
    let (tag, dsi, _) = descriptor(dc.get(13..)?)?;
    if tag != 5 {
        return Some("mp4a.40.2".into());
    }
    let aot = dsi.first()? >> 3;
    Some(format!("mp4a.40.{aot}"))
}

/// `(track id, base media decode time)` of every track fragment in a media segment.
pub fn decode_times(segment: &[u8]) -> Vec<(u32, u64)> {
    boxes(segment)
        .filter(|(k, _)| k == b"moof")
        .flat_map(|(_, moof)| boxes(moof).filter(|(k, _)| k == b"traf"))
        .filter_map(|(_, traf)| {
            let id = be_u32(child(traf, b"tfhd")?, 4)?;
            let tfdt = child(traf, b"tfdt")?;
            let time = if tfdt.first()? == &1 {
                be_u64(tfdt, 4)?
            } else {
                u64::from(be_u32(tfdt, 4)?)
            };
            Some((id, time))
        })
        .collect()
}

/// Start time of a segment on the playlist timeline, in milliseconds: the first video fragment's
/// decode time (or the first track's if there's no video) less the jobs' constant offset
/// ([`crate::command::MEDIA_TIME_OFFSET_MS`]).
pub fn segment_start_ms(tracks: &[Track], segment: &[u8]) -> Option<i64> {
    let times = decode_times(segment);
    let pick = tracks
        .iter()
        .find(|t| t.is_video())
        .or_else(|| tracks.first())?;
    let (_, time) = times.iter().find(|(id, _)| *id == pick.id)?;
    let ms = u128::from(*time) * 1000 / u128::from(pick.timescale.max(1));
    Some(i64::try_from(ms).ok()? - crate::command::MEDIA_TIME_OFFSET_MS)
}

/// Largest `moof` box [`read_segment_start_ms`] reads; a bigger one isn't a segment of ours.
const MAX_MOOF: u64 = 1 << 20;

/// [`segment_start_ms`] of the segment `reader` is at the start of, reading only the
/// fragment headers (`moof`): the media data between them is skipped, not read. `None` when
/// the segment has no decode time for the track it's timed by.
pub async fn read_segment_start_ms<R>(
    tracks: &[Track],
    reader: &mut R,
) -> std::io::Result<Option<i64>>
where
    R: tokio::io::AsyncRead + tokio::io::AsyncSeek + Unpin,
{
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let mut moofs = Vec::new();
    loop {
        let mut header = [0u8; 16];
        match reader.read_exact(&mut header[..8]).await {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(e),
        }
        let size32 = u32::from_be_bytes([header[0], header[1], header[2], header[3]]);
        let (header_len, size) = match size32 {
            // Runs to the end of the file: nothing follows it.
            0 => break,
            1 => {
                reader.read_exact(&mut header[8..16]).await?;
                let mut large = [0u8; 8];
                large.copy_from_slice(&header[8..16]);
                (16, u64::from_be_bytes(large))
            }
            n => (8, u64::from(n)),
        };
        let Some(body) = size.checked_sub(header_len) else {
            break;
        };
        if &header[4..8] == b"moof" {
            if size > MAX_MOOF {
                break;
            }
            let start = moofs.len();
            moofs.extend_from_slice(&header[..header_len as usize]);
            moofs.resize(start + size as usize, 0);
            reader
                .read_exact(&mut moofs[start + header_len as usize..])
                .await?;
            if let Some(ms) = segment_start_ms(tracks, &moofs) {
                return Ok(Some(ms));
            }
        } else {
            let skip = i64::try_from(body).map_err(std::io::Error::other)?;
            reader.seek(std::io::SeekFrom::Current(skip)).await?;
        }
    }
    Ok(segment_start_ms(tracks, &moofs))
}

/// `CODECS` attribute for a master playlist.
pub fn codecs_attribute(tracks: &[Track]) -> Option<String> {
    let codecs: Vec<&str> = tracks.iter().filter_map(|t| t.codec.as_deref()).collect();
    (!codecs.is_empty()).then(|| codecs.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut v = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(kind);
        v.extend_from_slice(payload);
        v
    }

    fn full(version: u8, rest: &[u8]) -> Vec<u8> {
        let mut v = vec![version, 0, 0, 0];
        v.extend_from_slice(rest);
        v
    }

    fn trak(id: u32, handler: &[u8; 4], timescale: u32, entry: Vec<u8>) -> Vec<u8> {
        let mut tkhd = vec![0u8; 8];
        tkhd.extend_from_slice(&id.to_be_bytes());
        let mut mdhd = vec![0u8; 8];
        mdhd.extend_from_slice(&timescale.to_be_bytes());
        let mut hdlr = vec![0u8; 4];
        hdlr.extend_from_slice(handler);
        let mut stsd = vec![0, 0, 0, 1];
        stsd.extend(entry);
        let stbl = mk(b"stbl", &mk(b"stsd", &full(0, &stsd)));
        let minf = mk(b"minf", &stbl);
        let mut mdia = mk(b"mdhd", &full(0, &mdhd));
        mdia.extend(mk(b"hdlr", &full(0, &hdlr)));
        mdia.extend(minf);
        let mut t = mk(b"tkhd", &full(0, &tkhd));
        t.extend(mk(b"mdia", &mdia));
        mk(b"trak", &t)
    }

    #[test]
    fn init_tracks_and_codecs() {
        let mut avc1 = vec![0u8; VISUAL_ENTRY];
        avc1.extend(mk(b"avcC", &[1, 0x64, 0x00, 0x28, 0xff]));
        // ES_Descriptor(3) { id, flags=0, DecoderConfig(4) { oti 0x40, ..., DSI(5) { AOT 2 } } }
        let dsi = [5u8, 2, 0x12, 0x10];
        let mut dc = vec![0x40, 0x15, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        dc.extend_from_slice(&dsi);
        let mut dcd = vec![4u8, dc.len() as u8];
        dcd.extend(dc);
        let mut es = vec![3u8, (dcd.len() + 3) as u8, 0, 1, 0];
        es.extend(dcd);
        let mut mp4a = vec![0u8; AUDIO_ENTRY];
        mp4a.extend(mk(b"esds", &full(0, &es)));

        let mut moov = trak(1, b"vide", 24000, mk(b"avc1", &avc1));
        moov.extend(trak(2, b"soun", 48000, mk(b"mp4a", &mp4a)));
        let mut init = mk(b"ftyp", b"iso5");
        init.extend(mk(b"moov", &moov));

        let tracks = parse_init(&init);
        assert_eq!(tracks.len(), 2);
        assert_eq!(tracks[0].codec.as_deref(), Some("avc1.640028"));
        assert_eq!(tracks[1].codec.as_deref(), Some("mp4a.40.2"));
        assert_eq!(codecs_attribute(&tracks).unwrap(), "avc1.640028,mp4a.40.2");

        let traf = |id: u32, t: u64| {
            let mut tfhd = vec![0u8; 4];
            tfhd.extend_from_slice(&id.to_be_bytes());
            let mut tfdt = vec![1u8, 0, 0, 0];
            tfdt.extend_from_slice(&t.to_be_bytes());
            let mut b = mk(b"tfhd", &tfhd);
            b.extend(mk(b"tfdt", &tfdt));
            mk(b"traf", &b)
        };
        let mut moof = mk(b"mfhd", &[0u8; 8]);
        moof.extend(traf(2, 48000 * 22));
        moof.extend(traf(1, 24000 * 22 + 1001));
        let mut seg = mk(b"styp", b"msdh");
        seg.extend(mk(b"moof", &moof));
        seg.extend(mk(b"mdat", &[0u8; 16]));
        assert_eq!(decode_times(&seg), vec![(2, 1_056_000), (1, 529_001)]);
        assert_eq!(segment_start_ms(&tracks, &seg), Some(12_041));
        segment_start_from_the_headers_alone(&tracks, &moof);
    }

    /// The start time read from a segment file stops at the first fragment header: the media
    /// data isn't read.
    fn segment_start_from_the_headers_alone(tracks: &[Track], moof: &[u8]) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut seg = mk(b"styp", b"msdh");
        seg.extend(mk(b"moof", moof));
        let moof_end = seg.len() as u64;
        seg.extend(mk(b"mdat", &vec![0u8; 1 << 20]));
        let mut file = std::io::Cursor::new(seg.clone());
        let start = runtime.block_on(read_segment_start_ms(tracks, &mut file));
        assert_eq!(start.unwrap(), Some(12_041));
        assert_eq!(file.position(), moof_end, "read past the fragment header");

        // A segment of several fragments, the first without the video track: the data
        // between the headers is skipped.
        let audio_only = {
            let mut tfhd = vec![0u8; 4];
            tfhd.extend_from_slice(&2u32.to_be_bytes());
            let mut tfdt = vec![0u8, 0, 0, 0];
            tfdt.extend_from_slice(&(48000u32 * 22).to_be_bytes());
            let mut traf = mk(b"tfhd", &tfhd);
            traf.extend(mk(b"tfdt", &tfdt));
            let mut m = mk(b"mfhd", &[0u8; 8]);
            m.extend(mk(b"traf", &traf));
            m
        };
        let mut seg = mk(b"moof", &audio_only);
        seg.extend(mk(b"mdat", &[0u8; 4096]));
        seg.extend(mk(b"moof", moof));
        seg.extend(mk(b"mdat", &[0u8; 16]));
        let mut file = std::io::Cursor::new(seg);
        let start = runtime.block_on(read_segment_start_ms(tracks, &mut file));
        assert_eq!(start.unwrap(), Some(12_041));

        // No fragment, or a truncated one: no start time, no error past the end.
        let mut file = std::io::Cursor::new(mk(b"mdat", &[0u8; 16]));
        assert_eq!(
            runtime
                .block_on(read_segment_start_ms(tracks, &mut file))
                .unwrap(),
            None
        );
        let mut truncated = mk(b"moof", moof);
        truncated.truncate(20);
        let mut file = std::io::Cursor::new(truncated);
        assert!(
            runtime
                .block_on(read_segment_start_ms(tracks, &mut file))
                .is_err()
        );
    }

    #[test]
    fn hevc_codec_string() {
        // Main 10, L5.1 (level_idc 153), progressive-source constraint flag.
        let mut c = vec![1u8, 0x02, 0x20, 0, 0, 0, 0x90, 0, 0, 0, 0, 0, 153];
        assert_eq!(hevc_string("hvc1", &c).unwrap(), "hvc1.2.4.L153.90");
        c[1] = 0x21; // high tier, Main
        assert_eq!(hevc_string("hvc1", &c).unwrap(), "hvc1.1.4.H153.90");
    }

    #[test]
    fn av1_codec_string() {
        // Main profile, level 4.0 (index 8), Main tier, 8-bit 4:2:0.
        assert_eq!(av1_string(&[0x81, 0x08, 0x0c, 0]).unwrap(), "av01.0.08M.08");
        // Level 5.1 (index 13), High tier, 10-bit.
        assert_eq!(av1_string(&[0x81, 0x0d, 0xcc, 0]).unwrap(), "av01.0.13H.10");
        // Professional profile, 12-bit.
        assert_eq!(av1_string(&[0x81, 0x4d, 0x60, 0]).unwrap(), "av01.2.13M.12");
        assert_eq!(av1_string(&[0x81]), None);
    }

    #[test]
    fn garbage_is_harmless() {
        assert!(parse_init(b"\x00\x00\x00\x09moovX").is_empty());
        assert!(decode_times(&[0xff; 64]).is_empty());
    }
}
