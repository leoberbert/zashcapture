//! Minimal streaming AVI writer: Motion-JPEG video plus optional uncompressed PCM audio.
//! Format reference: Microsoft "AVI RIFF File Reference" (avih / strh / strf / movi / idx1).

use std::io::{Error, ErrorKind, Seek, SeekFrom, Write};

const OFF_RIFF_SIZE: u64 = 4;
const OFF_AVIH: u64 = 32;
const OFF_STRH: u64 = 108;
/// Bytes between the video `strl` end and the first audio-stream `strh` payload.
const AUDIO_STRL_LEN: u64 = 102; // LIST hdr (12) + strh (64) + strf (8 + 18)
const HDR_LEN_VIDEO: u64 = 224;

const AVIIF_KEYFRAME: u32 = 0x10;
const AVIF_HASINDEX: u32 = 0x10;
const AVIF_ISINTERLEAVED: u32 = 0x100;

/// PCM audio parameters of the optional audio stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioFormat {
    pub channels: u16,
    pub sample_rate: u32,
    pub bits: u16,
}

impl AudioFormat {
    /// Bytes per sample frame (all channels).
    pub fn block_align(&self) -> u32 {
        self.channels as u32 * ((self.bits as u32 + 7) / 8)
    }

    pub fn bytes_per_sec(&self) -> u32 {
        self.block_align().saturating_mul(self.sample_rate)
    }

    fn validate(&self) -> std::io::Result<()> {
        if self.channels == 0 || self.channels > 8 || self.sample_rate == 0 {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "formato de áudio inválido",
            ));
        }
        if !matches!(self.bits, 8 | 16 | 24 | 32) {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "bits por amostra inválido",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stream {
    Video,
    Audio,
}

impl Stream {
    fn id(self) -> &'static [u8; 4] {
        match self {
            Stream::Video => b"00dc",
            Stream::Audio => b"01wb",
        }
    }
}

pub struct AviWriter<W: Write + Seek> {
    w: W,
    #[allow(dead_code)]
    width: u32,
    #[allow(dead_code)]
    height: u32,
    fps: u32,
    audio: Option<AudioFormat>,
    index: Vec<(Stream, u32, u32)>, // (stream, offset from 'movi' tag, size)
    frames: u32,
    audio_bytes: u64,
    max_chunk: u32,
    max_audio_chunk: u32,
    pos: u64,
    movi_size_off: u64,
    movi_tag: u64,
}

fn u32le(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}

impl<W: Write + Seek> AviWriter<W> {
    /// Video-only AVI.
    pub fn new(w: W, width: u32, height: u32, fps: u32) -> std::io::Result<Self> {
        Self::build(w, width, height, fps, None)
    }

    /// AVI with an interleaved PCM audio stream (fed through [`AviWriter::add_audio`]).
    pub fn with_audio(
        w: W,
        width: u32,
        height: u32,
        fps: u32,
        audio: AudioFormat,
    ) -> std::io::Result<Self> {
        audio.validate()?;
        Self::build(w, width, height, fps, Some(audio))
    }

    fn build(
        mut w: W,
        width: u32,
        height: u32,
        fps: u32,
        audio: Option<AudioFormat>,
    ) -> std::io::Result<Self> {
        let fps = fps.max(1);
        let streams = if audio.is_some() { 2 } else { 1 };
        let hdr_len = HDR_LEN_VIDEO + if audio.is_some() { AUDIO_STRL_LEN } else { 0 };
        let mut h: Vec<u8> = Vec::with_capacity(hdr_len as usize);
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&u32le(0));
        h.extend_from_slice(b"AVI ");
        h.extend_from_slice(b"LIST");
        h.extend_from_slice(&u32le(
            192 + if audio.is_some() {
                AUDIO_STRL_LEN as u32
            } else {
                0
            },
        ));
        h.extend_from_slice(b"hdrl");
        // avih
        h.extend_from_slice(b"avih");
        h.extend_from_slice(&u32le(56));
        h.extend_from_slice(&u32le(1_000_000 / fps)); // microseconds per frame
        h.extend_from_slice(&u32le(0)); // max bytes per second (patched)
        h.extend_from_slice(&u32le(0)); // padding granularity
        let mut flags = AVIF_HASINDEX;
        if audio.is_some() {
            flags |= AVIF_ISINTERLEAVED;
        }
        h.extend_from_slice(&u32le(flags));
        h.extend_from_slice(&u32le(0)); // total frames (patched)
        h.extend_from_slice(&u32le(0)); // initial frames
        h.extend_from_slice(&u32le(streams)); // streams
        h.extend_from_slice(&u32le(0)); // suggested buffer (patched)
        h.extend_from_slice(&u32le(width));
        h.extend_from_slice(&u32le(height));
        h.extend_from_slice(&[0u8; 16]); // reserved
                                         // video strl
        h.extend_from_slice(b"LIST");
        h.extend_from_slice(&u32le(116));
        h.extend_from_slice(b"strl");
        h.extend_from_slice(b"strh");
        h.extend_from_slice(&u32le(56));
        h.extend_from_slice(b"vids");
        h.extend_from_slice(b"MJPG");
        h.extend_from_slice(&u32le(0)); // flags
        h.extend_from_slice(&[0u8; 4]); // priority + language
        h.extend_from_slice(&u32le(0)); // initial frames
        h.extend_from_slice(&u32le(1)); // scale
        h.extend_from_slice(&u32le(fps)); // rate
        h.extend_from_slice(&u32le(0)); // start
        h.extend_from_slice(&u32le(0)); // length (patched)
        h.extend_from_slice(&u32le(0)); // suggested buffer (patched)
        h.extend_from_slice(&u32le(0xFFFF_FFFF)); // quality
        h.extend_from_slice(&u32le(0)); // sample size
        h.extend_from_slice(&0i16.to_le_bytes());
        h.extend_from_slice(&0i16.to_le_bytes());
        h.extend_from_slice(&(width as i16).to_le_bytes());
        h.extend_from_slice(&(height as i16).to_le_bytes());
        h.extend_from_slice(b"strf");
        h.extend_from_slice(&u32le(40));
        h.extend_from_slice(&u32le(40)); // biSize
        h.extend_from_slice(&u32le(width));
        h.extend_from_slice(&u32le(height));
        h.extend_from_slice(&1u16.to_le_bytes()); // planes
        h.extend_from_slice(&24u16.to_le_bytes()); // bit count
        h.extend_from_slice(b"MJPG");
        h.extend_from_slice(&u32le(width.saturating_mul(height).saturating_mul(3)));
        h.extend_from_slice(&[0u8; 16]); // ppm x/y, clr used/important
        if let Some(a) = audio {
            let (ba, bps) = (a.block_align(), a.bytes_per_sec());
            h.extend_from_slice(b"LIST");
            h.extend_from_slice(&u32le(94));
            h.extend_from_slice(b"strl");
            h.extend_from_slice(b"strh");
            h.extend_from_slice(&u32le(56));
            h.extend_from_slice(b"auds");
            h.extend_from_slice(&u32le(0)); // handler
            h.extend_from_slice(&u32le(0)); // flags
            h.extend_from_slice(&[0u8; 4]); // priority + language
            h.extend_from_slice(&u32le(0)); // initial frames
            h.extend_from_slice(&u32le(ba)); // scale
            h.extend_from_slice(&u32le(bps)); // rate
            h.extend_from_slice(&u32le(0)); // start
            h.extend_from_slice(&u32le(0)); // length in samples (patched)
            h.extend_from_slice(&u32le(0)); // suggested buffer (patched)
            h.extend_from_slice(&u32le(0xFFFF_FFFF)); // quality
            h.extend_from_slice(&u32le(ba)); // sample size
            h.extend_from_slice(&[0u8; 8]); // rcFrame
            h.extend_from_slice(b"strf");
            h.extend_from_slice(&u32le(18));
            h.extend_from_slice(&1u16.to_le_bytes()); // WAVE_FORMAT_PCM
            h.extend_from_slice(&a.channels.to_le_bytes());
            h.extend_from_slice(&u32le(a.sample_rate));
            h.extend_from_slice(&u32le(bps));
            h.extend_from_slice(&(ba as u16).to_le_bytes());
            h.extend_from_slice(&a.bits.to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes()); // cbSize
        }
        // movi
        h.extend_from_slice(b"LIST");
        h.extend_from_slice(&u32le(4)); // patched
        h.extend_from_slice(b"movi");
        debug_assert_eq!(h.len() as u64, hdr_len);
        w.write_all(&h)?;
        Ok(Self {
            w,
            width,
            height,
            fps,
            audio,
            index: Vec::new(),
            frames: 0,
            audio_bytes: 0,
            max_chunk: 0,
            max_audio_chunk: 0,
            pos: hdr_len,
            movi_size_off: hdr_len - 8,
            movi_tag: hdr_len - 4,
        })
    }

    pub fn frames(&self) -> usize {
        self.frames as usize
    }

    #[cfg(test)]
    /// Total PCM bytes written so far.
    pub fn audio_bytes(&self) -> u64 {
        self.audio_bytes
    }

    fn put_chunk(&mut self, s: Stream, data: &[u8]) -> std::io::Result<u32> {
        let size = u32::try_from(data.len())
            .map_err(|_| Error::new(ErrorKind::InvalidInput, "bloco grande demais"))?;
        if self.pos + 8 + size as u64 + 1 > 0xFFFF_0000 {
            return Err(Error::new(
                ErrorKind::Other,
                "arquivo AVI excede o limite de 4 GB",
            ));
        }
        let rel = (self.pos - self.movi_tag) as u32;
        self.w.write_all(s.id())?;
        self.w.write_all(&u32le(size))?;
        self.w.write_all(data)?;
        self.pos += 8 + size as u64;
        if size % 2 == 1 {
            self.w.write_all(&[0])?;
            self.pos += 1;
        }
        self.index.push((s, rel, size));
        Ok(size)
    }

    /// Append one JPEG-encoded frame.
    pub fn add_frame(&mut self, jpeg: &[u8]) -> std::io::Result<()> {
        let size = self.put_chunk(Stream::Video, jpeg)?;
        self.frames += 1;
        self.max_chunk = self.max_chunk.max(size);
        Ok(())
    }

    /// Append raw PCM bytes as one `01wb` chunk. A trailing partial sample frame is dropped.
    /// Fails if the writer was created without audio.
    pub fn add_audio(&mut self, pcm: &[u8]) -> std::io::Result<()> {
        let Some(a) = self.audio else {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "o AVI foi criado sem trilha de áudio",
            ));
        };
        let ba = a.block_align() as usize;
        let pcm = &pcm[..pcm.len() - pcm.len() % ba];
        if pcm.is_empty() {
            return Ok(());
        }
        let size = self.put_chunk(Stream::Audio, pcm)?;
        self.audio_bytes += size as u64;
        self.max_audio_chunk = self.max_audio_chunk.max(size);
        Ok(())
    }

    /// Write the index and patch all sizes. Returns the underlying writer.
    pub fn finish(mut self) -> std::io::Result<W> {
        let movi_end = self.pos;
        self.w.write_all(b"idx1")?;
        self.w.write_all(&u32le(self.index.len() as u32 * 16))?;
        for (s, off, size) in &self.index {
            self.w.write_all(s.id())?;
            self.w.write_all(&u32le(AVIIF_KEYFRAME))?; // audio chunks are all key chunks
            self.w.write_all(&u32le(*off))?;
            self.w.write_all(&u32le(*size))?;
        }
        let total = movi_end + 8 + self.index.len() as u64 * 16;
        let frames = self.frames;
        let patch = |w: &mut W, at: u64, v: u32| -> std::io::Result<()> {
            w.seek(SeekFrom::Start(at))?;
            w.write_all(&v.to_le_bytes())
        };
        let audio_rate = self.audio.map_or(0, |a| a.bytes_per_sec());
        let suggested = self.max_chunk.max(self.max_audio_chunk);
        patch(&mut self.w, OFF_RIFF_SIZE, (total - 8) as u32)?;
        patch(
            &mut self.w,
            OFF_AVIH + 4,
            self.max_chunk
                .saturating_mul(self.fps)
                .saturating_add(audio_rate),
        )?;
        patch(&mut self.w, OFF_AVIH + 16, frames)?;
        patch(&mut self.w, OFF_AVIH + 28, suggested)?;
        patch(&mut self.w, OFF_STRH + 32, frames)?;
        patch(&mut self.w, OFF_STRH + 36, self.max_chunk)?;
        if let Some(a) = self.audio {
            let astrh = HDR_LEN_VIDEO - 12 + 20; // first audio strh payload (232)
            patch(
                &mut self.w,
                astrh + 32,
                (self.audio_bytes / a.block_align() as u64) as u32,
            )?;
            patch(&mut self.w, astrh + 36, self.max_audio_chunk)?;
        }
        patch(
            &mut self.w,
            self.movi_size_off,
            (movi_end - self.movi_tag) as u32,
        )?;
        self.w.seek(SeekFrom::Start(total))?;
        self.w.flush()?;
        Ok(self.w)
    }
}

#[cfg(test)]
/// One `idx1` entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IndexEntry {
    pub id: [u8; 4],
    pub flags: u32,
    /// Offset from the `movi` FOURCC to the chunk header.
    pub offset: u32,
    pub size: u32,
}

#[cfg(test)]
/// Everything [`inspect_full`] can tell about an AVI produced by [`AviWriter`].
#[derive(Clone, Debug)]
pub struct AviInfo {
    pub width: u32,
    pub height: u32,
    /// Video frame rate (`dwRate / dwScale`).
    pub fps: u32,
    /// `dwTotalFrames` from `avih`.
    pub total_frames: u32,
    /// Stream count from `avih`.
    pub streams: u32,
    /// Video chunk payload ranges `(offset, len)` in the file.
    pub frames: Vec<(usize, usize)>,
    pub audio: Option<AudioFormat>,
    /// Audio chunk payload ranges `(offset, len)` in the file.
    pub audio_chunks: Vec<(usize, usize)>,
    pub audio_bytes: u64,
    /// File offset of the `movi` FOURCC (base for `idx1` offsets).
    pub movi_tag: usize,
    pub index: Vec<IndexEntry>,
}

#[cfg(test)]
fn slice(b: &[u8], o: usize, n: usize) -> Result<&[u8], String> {
    o.checked_add(n)
        .and_then(|e| b.get(o..e))
        .ok_or_else(|| "AVI truncado ou corrompido".to_string())
}

#[cfg(test)]
fn rd32(b: &[u8], o: usize) -> Result<u32, String> {
    Ok(u32::from_le_bytes(slice(b, o, 4)?.try_into().unwrap()))
}

#[cfg(test)]
fn rd16(b: &[u8], o: usize) -> Result<u16, String> {
    Ok(u16::from_le_bytes(slice(b, o, 2)?.try_into().unwrap()))
}

#[cfg(test)]
/// Iterates RIFF chunks in `[start, end)`: yields `(id, header offset, payload len)`.
fn chunks(b: &[u8], start: usize, end: usize) -> Result<Vec<([u8; 4], usize, usize)>, String> {
    let mut out = Vec::new();
    let mut p = start;
    while p + 8 <= end {
        let id: [u8; 4] = slice(b, p, 4)?.try_into().unwrap();
        let size = rd32(b, p + 4)? as usize;
        slice(b, p + 8, size)?;
        out.push((id, p, size));
        p += 8 + size + (size & 1);
    }
    Ok(out)
}

#[cfg(test)]
/// Parses an AVI produced by [`AviWriter`] (video-only or video + PCM audio).
pub fn inspect_full(bytes: &[u8]) -> Result<AviInfo, String> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"AVI " {
        return Err("não é um AVI".into());
    }
    let riff = rd32(bytes, 4)? as usize;
    if riff + 8 != bytes.len() {
        return Err(format!(
            "tamanho RIFF {} difere do arquivo {}",
            riff + 8,
            bytes.len()
        ));
    }
    let mut info = AviInfo {
        width: 0,
        height: 0,
        fps: 0,
        total_frames: 0,
        streams: 0,
        frames: Vec::new(),
        audio: None,
        audio_chunks: Vec::new(),
        audio_bytes: 0,
        movi_tag: 0,
        index: Vec::new(),
    };
    let mut have_hdrl = false;
    let mut have_movi = false;
    for (id, p, size) in chunks(bytes, 12, bytes.len())? {
        let body = p + 8;
        if &id == b"LIST" {
            let kind = slice(bytes, body, 4)?;
            if kind == b"hdrl" {
                have_hdrl = true;
                for (cid, cp, csize) in chunks(bytes, body + 4, body + size)? {
                    let cb = cp + 8;
                    if &cid == b"avih" {
                        info.total_frames = rd32(bytes, cb + 16)?;
                        info.streams = rd32(bytes, cb + 24)?;
                        info.width = rd32(bytes, cb + 32)?;
                        info.height = rd32(bytes, cb + 36)?;
                    } else if &cid == b"LIST" && slice(bytes, cb, 4)? == b"strl" {
                        parse_strl(bytes, &mut info, cb + 4, cb + csize)?;
                    }
                }
            } else if kind == b"movi" {
                have_movi = true;
                info.movi_tag = body;
                for (cid, cp, csize) in chunks(bytes, body + 4, body + size)? {
                    match &cid {
                        b"00dc" => info.frames.push((cp + 8, csize)),
                        b"01wb" => {
                            info.audio_chunks.push((cp + 8, csize));
                            info.audio_bytes += csize as u64;
                        }
                        _ => {}
                    }
                }
            }
        } else if &id == b"idx1" {
            for e in 0..size / 16 {
                let o = body + e * 16;
                info.index.push(IndexEntry {
                    id: slice(bytes, o, 4)?.try_into().unwrap(),
                    flags: rd32(bytes, o + 4)?,
                    offset: rd32(bytes, o + 8)?,
                    size: rd32(bytes, o + 12)?,
                });
            }
        }
    }
    if !have_hdrl || !have_movi {
        return Err("AVI sem cabeçalho ou dados".into());
    }
    Ok(info)
}

#[cfg(test)]
fn parse_strl(b: &[u8], info: &mut AviInfo, start: usize, end: usize) -> Result<(), String> {
    let mut kind = [0u8; 4];
    for (id, p, _) in chunks(b, start, end)? {
        let d = p + 8;
        if &id == b"strh" {
            kind = slice(b, d, 4)?.try_into().unwrap();
            if &kind == b"vids" {
                let scale = rd32(b, d + 20)?.max(1);
                info.fps = rd32(b, d + 24)? / scale;
            }
        } else if &id == b"strf" && &kind == b"auds" {
            info.audio = Some(AudioFormat {
                channels: rd16(b, d + 2)?,
                sample_rate: rd32(b, d + 4)?,
                bits: rd16(b, d + 14)?,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
/// Reads an AVI produced by [`AviWriter`]: (width, height, fps, frames as JPEG byte ranges).
pub fn inspect(bytes: &[u8]) -> Result<(u32, u32, u32, Vec<(usize, usize)>), String> {
    let i = inspect_full(bytes)?;
    Ok((i.width, i.height, i.fps, i.frames))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::img::{decode, encode_jpeg, Shot};
    use std::io::Cursor;

    #[test]
    fn writes_valid_avi() {
        let mut w = AviWriter::new(Cursor::new(Vec::new()), 32, 24, 10).unwrap();
        for i in 0..5u8 {
            let s = Shot::filled(32, 24, [i * 40, 100, 200, 255]);
            w.add_frame(&encode_jpeg(&s, 80).unwrap()).unwrap();
        }
        assert_eq!(w.frames(), 5);
        let bytes = w.finish().unwrap().into_inner();
        let (wd, ht, fps, frames) = inspect(&bytes).unwrap();
        assert_eq!((wd, ht, fps, frames.len()), (32, 24, 10, 5));
        let (o, l) = frames[2];
        let d = decode(&bytes[o..o + l]).unwrap();
        assert_eq!((d.w, d.h), (32, 24));
        // avih total frames patched
        assert_eq!(u32::from_le_bytes(bytes[48..52].try_into().unwrap()), 5);
    }

    fn le32(b: &[u8], o: usize) -> u32 {
        u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
    }

    /// Writes 5 frames interleaved with audio chunks of the given sizes and validates structure.
    fn roundtrip_audio(fmt: AudioFormat, chunk_sizes: &[usize]) {
        let mut w = AviWriter::with_audio(Cursor::new(Vec::new()), 32, 24, 10, fmt).unwrap();
        let mut pcm_total = 0u64;
        let mut order = Vec::new(); // expected chunk ids in file order
        for i in 0..5u8 {
            let s = Shot::filled(32, 24, [i * 40, 100, 200, 255]);
            w.add_frame(&encode_jpeg(&s, 80).unwrap()).unwrap();
            order.push(*b"00dc");
            if let Some(&n) = chunk_sizes.get(i as usize) {
                let pcm: Vec<u8> = (0..n).map(|k| (k as u8).wrapping_add(i)).collect();
                w.add_audio(&pcm).unwrap();
                pcm_total += n as u64;
                order.push(*b"01wb");
            }
        }
        assert_eq!(w.frames(), 5);
        assert_eq!(w.audio_bytes(), pcm_total);
        let bytes = w.finish().unwrap().into_inner();

        // RIFF / hdrl / movi sizes
        assert_eq!(le32(&bytes, 4) as usize + 8, bytes.len());
        let info = inspect_full(&bytes).unwrap();
        assert_eq!((info.width, info.height, info.fps), (32, 24, 10));
        assert_eq!(info.total_frames, 5);
        assert_eq!(info.streams, 2);
        assert_eq!(info.frames.len(), 5);
        assert_eq!(info.audio, Some(fmt));
        assert_eq!(info.audio_chunks.len(), chunk_sizes.len());
        assert_eq!(info.audio_bytes, pcm_total);
        // hdrl list size covers up to the movi LIST
        assert_eq!(&bytes[12..16], b"LIST");
        assert_eq!(&bytes[20..24], b"hdrl");
        let hdrl_end = 20 + le32(&bytes, 16) as usize;
        assert_eq!(&bytes[hdrl_end..hdrl_end + 4], b"LIST");
        assert_eq!(&bytes[hdrl_end + 8..hdrl_end + 12], b"movi");
        assert_eq!(info.movi_tag, hdrl_end + 8);
        // movi size ends exactly where idx1 starts
        let movi_end = hdrl_end + 8 + le32(&bytes, hdrl_end + 4) as usize;
        assert_eq!(&bytes[movi_end..movi_end + 4], b"idx1");
        assert_eq!(le32(&bytes, movi_end + 4) as usize, order.len() * 16);
        assert_eq!(movi_end + 8 + order.len() * 16, bytes.len());
        // idx1 entries point at the right FOURCCs in write order
        assert_eq!(info.index.len(), order.len());
        for (e, id) in info.index.iter().zip(&order) {
            assert_eq!(&e.id, id);
            let at = info.movi_tag + e.offset as usize;
            assert_eq!(&bytes[at..at + 4], id);
            assert_eq!(le32(&bytes, at + 4), e.size);
            assert_eq!(e.flags & AVIIF_KEYFRAME, AVIIF_KEYFRAME);
        }
        // strh lengths patched: video frames and audio samples
        let vstrh = OFF_STRH as usize;
        assert_eq!(le32(&bytes, vstrh + 32), 5);
        let astrh = vstrh + 56 + 8 + 40 + 12 + 8; // video strh+strf, then audio LIST/strl hdr, strh tag
        assert_eq!(&bytes[astrh - 8..astrh - 4], b"strh");
        assert_eq!(&bytes[astrh..astrh + 4], b"auds");
        assert_eq!(
            le32(&bytes, astrh + 32) as u64,
            pcm_total / fmt.block_align() as u64
        );
        // payload of each audio chunk is intact
        for (n, (o, l)) in info.audio_chunks.iter().enumerate() {
            assert_eq!(*l, chunk_sizes[n]);
            assert_eq!(bytes[*o], n as u8);
        }
        // frames still decode
        let (o, l) = info.frames[4];
        assert_eq!(decode(&bytes[o..o + l]).unwrap().w, 32);
    }

    #[test]
    fn audio_stereo16_roundtrip() {
        let fmt = AudioFormat {
            channels: 2,
            sample_rate: 44100,
            bits: 16,
        };
        roundtrip_audio(fmt, &[4410 * 4, 1764 * 4, 400, 8, 4]);
    }

    #[test]
    fn audio_odd_sized_chunks_are_padded() {
        // 8-bit mono: odd chunk sizes need RIFF pad bytes
        let fmt = AudioFormat {
            channels: 1,
            sample_rate: 8000,
            bits: 8,
        };
        roundtrip_audio(fmt, &[801, 333, 1]);
    }

    #[test]
    fn partial_sample_frame_dropped_and_errors() {
        let fmt = AudioFormat {
            channels: 1,
            sample_rate: 44100,
            bits: 16,
        };
        let mut w = AviWriter::with_audio(Cursor::new(Vec::new()), 16, 16, 5, fmt).unwrap();
        w.add_audio(&[1, 2, 3]).unwrap(); // 1 sample + 1 stray byte
        w.add_audio(&[9]).unwrap(); // nothing left -> no chunk
        w.add_audio(&[]).unwrap();
        assert_eq!(w.audio_bytes(), 2);
        let bytes = w.finish().unwrap().into_inner();
        let info = inspect_full(&bytes).unwrap();
        assert_eq!(
            (info.frames.len(), info.audio_chunks.len(), info.index.len()),
            (0, 1, 1)
        );

        let mut v = AviWriter::new(Cursor::new(Vec::new()), 16, 16, 5).unwrap();
        assert!(v.add_audio(&[0, 0]).is_err());
        assert!(AviWriter::with_audio(
            Cursor::new(Vec::new()),
            16,
            16,
            5,
            AudioFormat {
                channels: 0,
                sample_rate: 44100,
                bits: 16
            }
        )
        .is_err());
        assert!(AviWriter::with_audio(
            Cursor::new(Vec::new()),
            16,
            16,
            5,
            AudioFormat {
                channels: 1,
                sample_rate: 44100,
                bits: 12
            }
        )
        .is_err());
    }

    #[test]
    fn video_only_has_no_audio_info() {
        let mut w = AviWriter::new(Cursor::new(Vec::new()), 32, 24, 10).unwrap();
        w.add_frame(&encode_jpeg(&Shot::filled(32, 24, [1, 2, 3, 255]), 80).unwrap())
            .unwrap();
        let bytes = w.finish().unwrap().into_inner();
        let info = inspect_full(&bytes).unwrap();
        assert_eq!(
            (
                info.streams,
                info.audio,
                info.audio_chunks.len(),
                info.audio_bytes
            ),
            (1, None, 0, 0)
        );
        assert_eq!(info.movi_tag, 220);
        assert_eq!(info.index.len(), 1);
    }

    #[test]
    fn inspect_rejects_garbage_without_panic() {
        assert!(inspect_full(b"").is_err());
        assert!(inspect_full(b"RIFF\0\0\0\0AVI ").is_err());
        let mut w = AviWriter::new(Cursor::new(Vec::new()), 32, 24, 10).unwrap();
        w.add_frame(&[0xFF, 0xD8, 0xFF, 0xD9]).unwrap();
        let mut bytes = w.finish().unwrap().into_inner();
        let n = bytes.len();
        bytes.truncate(n - 3);
        assert!(inspect_full(&bytes).is_err());
    }
}
