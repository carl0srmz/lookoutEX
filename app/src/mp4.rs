//! Wraps a raw H.264 stream (Annex B, one or more encodes back to back) in an
//! MP4, without re-encoding. The index goes first, so players can stream it.

use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Read, Seek, Write};
use std::path::Path;

/// Ticks per second, and per frame at `fps`.
const TIMESCALE: u32 = 90_000;

struct Nal {
    offset: u64,
    len: u32,
}

struct Sample {
    nals: Vec<Nal>,
    size: u32,
    key: bool,
    /// Which parameter sets it needs: an index into `Stream::params`.
    params: usize,
}

#[derive(Default)]
struct Stream {
    samples: Vec<Sample>,
    /// Every distinct (SPS, PPS). Resuming can start a new encoder's.
    params: Vec<(Vec<u8>, Vec<u8>)>,
    sps: Vec<u8>,
    pps: Vec<u8>,
}

impl Stream {
    /// `head` is the start of the NAL unit; parameter sets fit in it whole.
    fn add(&mut self, offset: u64, len: u64, head: &[u8]) {
        let Some(&first) = head.first() else { return };
        let Ok(size) = u32::try_from(len) else { return };
        match first & 0x1f {
            7 => self.sps = head.to_vec(),
            8 => self.pps = head.to_vec(),
            // A picture's slices. `first_mb_in_slice` 0 (a leading 1 bit) starts a new one.
            kind @ (1 | 5) if head.len() > 1 => {
                if self.sps.len() < 4 || self.pps.is_empty() {
                    return;
                }
                if head[1] & 0x80 != 0 || self.samples.is_empty() {
                    let now = (self.sps.clone(), self.pps.clone());
                    let params = self.params.iter().position(|p| *p == now).unwrap_or_else(|| {
                        self.params.push(now);
                        self.params.len() - 1
                    });
                    self.samples.push(Sample { nals: Vec::new(), size: 0, key: kind == 5, params });
                }
                let sample = self.samples.last_mut().expect("just added");
                sample.nals.push(Nal { offset, len: size });
                sample.size += size + 4;
            }
            _ => {}
        }
    }

    /// Find the NAL units between start codes (00 00 01).
    fn scan(input: &mut impl BufRead) -> std::io::Result<Self> {
        const HEAD: usize = 4096;
        let mut stream = Self::default();
        let mut head: Vec<u8> = Vec::with_capacity(HEAD);
        let (mut at, mut zeros, mut start) = (0u64, 0u64, None::<u64>);
        loop {
            let chunk = input.fill_buf()?;
            if chunk.is_empty() {
                break;
            }
            let used = chunk.len();
            for &byte in chunk {
                if byte == 0 {
                    zeros += 1;
                } else {
                    if byte == 1 && zeros >= 2 {
                        if let Some(start) = start {
                            stream.add(start, at - zeros - start, &head);
                        }
                        start = Some(at + 1);
                        head.clear();
                    } else if start.is_some() {
                        // Zeros count only once something follows them.
                        let room = HEAD - head.len();
                        head.extend(std::iter::repeat_n(0, (zeros as usize).min(room)));
                        if head.len() < HEAD {
                            head.push(byte);
                        }
                    }
                    zeros = 0;
                }
                at += 1;
            }
            input.consume(used);
        }
        if let Some(start) = start {
            stream.add(start, at - zeros - start, &head);
        }
        Ok(stream)
    }
}

fn atom(kind: &[u8; 4], body: &[&[u8]]) -> Vec<u8> {
    let len = 8 + body.iter().map(|b| b.len()).sum::<usize>();
    let mut out = Vec::with_capacity(len);
    out.extend((len as u32).to_be_bytes());
    out.extend(kind);
    body.iter().for_each(|b| out.extend(*b));
    out
}

fn words(values: impl IntoIterator<Item = u32>) -> Vec<u8> {
    values.into_iter().flat_map(u32::to_be_bytes).collect()
}

const MATRIX: [u32; 9] = [0x10000, 0, 0, 0, 0x10000, 0, 0, 0, 0x4000_0000];

fn sample_entry((sps, pps): &(Vec<u8>, Vec<u8>), width: u16, height: u16) -> Vec<u8> {
    let mut avcc = vec![1, sps[1], sps[2], sps[3], 0xff, 0xe1];
    avcc.extend((sps.len() as u16).to_be_bytes());
    avcc.extend(sps);
    avcc.push(1);
    avcc.extend((pps.len() as u16).to_be_bytes());
    avcc.extend(pps);
    if matches!(sps[1], 100 | 110 | 122 | 144) {
        // High profiles: 4:2:0, 8 bits, no SPS extensions.
        avcc.extend([0xfd, 0xf8, 0xf8, 0]);
    }
    let mut head = vec![0; 6];
    head.extend(1u16.to_be_bytes());
    head.extend([0; 16]);
    head.extend(width.to_be_bytes());
    head.extend(height.to_be_bytes());
    head.extend(words([0x48_0000, 0x48_0000, 0]));
    head.extend(1u16.to_be_bytes());
    head.extend([0; 32]);
    head.extend([0, 24, 0xff, 0xff]);
    atom(b"avc1", &[&head, &atom(b"avcC", &[&avcc])])
}

/// The index, for media data starting at `base`.
fn moov(stream: &Stream, (width, height): (u32, u32), fps: u32, base: u64) -> Vec<u8> {
    let samples = &stream.samples;
    let tick = TIMESCALE / fps;
    let duration = samples.len() as u32 * tick;

    // Chunks of up to a second, each using one set of parameters.
    let mut chunks: Vec<(u64, u32, usize)> = Vec::new();
    let mut at = base;
    for sample in samples {
        match chunks.last_mut() {
            Some((_, count, params)) if *params == sample.params && *count < fps => *count += 1,
            _ => chunks.push((at, 1, sample.params)),
        }
        at += u64::from(sample.size);
    }
    let mut runs: Vec<[u32; 3]> = Vec::new();
    for (i, (_, count, params)) in chunks.iter().enumerate() {
        let entry = *params as u32 + 1;
        if runs.last().is_none_or(|r| r[1] != *count || r[2] != entry) {
            runs.push([i as u32 + 1, *count, entry]);
        }
    }
    let keys: Vec<u32> = samples.iter().enumerate().filter(|(_, s)| s.key).map(|(i, _)| i as u32 + 1).collect();
    let entries: Vec<u8> = stream.params.iter().flat_map(|p| sample_entry(p, width as u16, height as u16)).collect();

    let table = |kind, count: usize, body: Vec<u8>| atom(kind, &[&words([0, count as u32]), &body]);
    let offsets = if at > u64::from(u32::MAX) {
        table(b"co64", chunks.len(), chunks.iter().flat_map(|c| c.0.to_be_bytes()).collect())
    } else {
        table(b"stco", chunks.len(), words(chunks.iter().map(|c| c.0 as u32)))
    };
    let stbl = atom(b"stbl", &[
        &table(b"stsd", stream.params.len(), entries),
        &table(b"stts", 1, words([samples.len() as u32, tick])),
        &table(b"stss", keys.len(), words(keys.iter().copied())),
        &table(b"stsc", runs.len(), words(runs.iter().flatten().copied())),
        &atom(b"stsz", &[&words([0, 0, samples.len() as u32]), &words(samples.iter().map(|s| s.size))]),
        &offsets,
    ]);
    let dinf = atom(b"dinf", &[&table(b"dref", 1, atom(b"url ", &[&words([1])]))]);
    let minf = atom(b"minf", &[&atom(b"vmhd", &[&words([1, 0, 0])]), &dinf, &stbl]);
    let hdlr = atom(b"hdlr", &[&words([0, 0]), b"vide", &[0; 12], b"video\0"]);
    // 0x55c4: language "und".
    let mdhd = atom(b"mdhd", &[&words([0, 0, 0, TIMESCALE, duration, 0x55c4_0000])]);
    let mdia = atom(b"mdia", &[&mdhd, &hdlr, &minf]);
    let tkhd = atom(b"tkhd", &[
        &words([3, 0, 0, 1, 0, duration, 0, 0, 0, 0]),
        &words(MATRIX),
        &words([width << 16, height << 16]),
    ]);
    let mvhd = atom(b"mvhd", &[
        &words([0, 0, 0, TIMESCALE, duration, 0x10000, 0x0100_0000, 0, 0]),
        &words(MATRIX),
        &words([0, 0, 0, 0, 0, 0, 2]),
    ]);
    atom(b"moov", &[&mvhd, &atom(b"trak", &[&tkhd, &mdia])])
}

/// Write `video` into a new MP4 at `out`.
pub fn wrap(video: &Path, out: &Path, size: (u32, u32), fps: u32) -> Result<(), String> {
    let work = || -> std::io::Result<bool> {
        let mut input = BufReader::with_capacity(1 << 20, File::open(video)?);
        let stream = Stream::scan(&mut input)?;
        if stream.samples.is_empty() {
            return Ok(false);
        }
        let ftyp = atom(b"ftyp", &[b"isom", &words([0x200]), b"isomiso2avc1mp41"]);
        let media: u64 = stream.samples.iter().map(|s| u64::from(s.size)).sum();
        // 64-bit media size, always. Its place depends on the index's size,
        // which can grow once if the offsets then need 64 bits.
        let mut base = 0;
        let mut index = Vec::new();
        for _ in 0..3 {
            index = moov(&stream, size, fps, base);
            base = (ftyp.len() + index.len() + 16) as u64;
        }
        let mut output = BufWriter::with_capacity(1 << 20, File::create(out)?);
        output.write_all(&ftyp)?;
        output.write_all(&index)?;
        output.write_all(&words([1]))?;
        output.write_all(b"mdat")?;
        output.write_all(&(media + 16).to_be_bytes())?;
        for nal in stream.samples.iter().flat_map(|s| &s.nals) {
            let here = input.stream_position()?;
            // Seeking relative keeps the read buffer.
            input.seek_relative(nal.offset as i64 - here as i64)?;
            output.write_all(&nal.len.to_be_bytes())?;
            let copied = std::io::copy(&mut (&mut input).take(u64::from(nal.len)), &mut output)?;
            if copied != u64::from(nal.len) {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
        }
        let file = output.into_inner().map_err(|e| e.into_error())?;
        file.sync_all()?;
        Ok(true)
    };
    match work() {
        Ok(true) => Ok(()),
        Ok(false) => Err("The recording has no video in it.".into()),
        Err(e) => Err(format!("Couldn't write the video: {e}")),
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_nal_units_across_any_start_code() {
        // SPS, PPS, a two-slice key picture, a picture; padding zeros between.
        let raw = [
            &[0, 0, 0, 1, 0x67, 100, 0, 40, 9][..], &[0, 0, 1, 0x68, 7], &[0, 0, 0, 0, 1, 0x65, 0x80, 0, 0, 3, 5],
            &[0, 0, 1, 0x65, 0x40, 6], &[0, 0, 0, 1, 0x41, 0x9a, 8, 0, 0],
        ]
        .concat();
        // A tiny buffer, so every unit spans reads.
        let stream = Stream::scan(&mut BufReader::with_capacity(3, &raw[..])).unwrap();
        assert_eq!(stream.params, [(vec![0x67, 100, 0, 40, 9], vec![0x68, 7])]);
        let shape: Vec<_> = stream.samples.iter().map(|s| (s.key, s.nals.len(), s.size)).collect();
        assert_eq!(shape, [(true, 2, 6 + 4 + 3 + 4), (false, 1, 3 + 4)]);
        for nal in stream.samples.iter().flat_map(|s| &s.nals) {
            assert_eq!(raw[nal.offset as usize - 1], 1, "starts right after a start code");
        }
    }
}
