//! Export-only readers. Never reserve from the recording's claimed total duration.
use super::{comments, take, wav::Wave};
use crate::cartridge::qoa;
use ogg::reading::BasePacketReader;
use sha2::{Digest, Sha256};
use std::io::Cursor;
use symphonia::core::{
    codecs::audio::{
        AudioCodecParameters, AudioDecoder, AudioDecoderOptions,
        well_known::{CODEC_ID_FLAC, CODEC_ID_MP3, CODEC_ID_VORBIS},
    },
    formats::FormatReader,
    io::MediaSourceStream,
    packet::Packet,
    units::{Duration, Timestamp},
};
use symphonia::default::{
    formats::{FlacReader, MpaReader},
    get_codecs,
};

const LIMIT: &str = "decoded recording allowance exceeded; shorten audio";
const SPEC: &str =
    "expected mono/stereo at 8000–48000 Hz for FLAC, 44100 or 48000 Hz for MP3 and Vorbis";
const FLAC: &str = "expected 8/16/24-bit FLAC with STREAMINFO, optional comments and padding";
const MP3: &str = "expected MPEG-1 Layer III with Xing/Info length and gapless encoder tag";
const VORBIS: &str = "expected Ogg Vorbis with libvorbis quality 3, 4 or 5 setup";

struct Pcm {
    samples: Vec<i16>,
    rate: u32,
    channels: usize,
}

impl Pcm {
    fn new(rate: u32, channels: usize) -> Result<Self, &'static str> {
        if !qoa::supported_rate(rate) || !matches!(channels, 1 | 2) {
            return Err(SPEC);
        }
        Ok(Self {
            samples: Vec::new(),
            rate,
            channels,
        })
    }

    fn frames(&self) -> usize {
        self.samples.len() / self.channels
    }

    fn decode(
        &mut self,
        decoder: &mut dyn AudioDecoder,
        packet: &Packet,
        budget: &mut usize,
        bound: usize,
    ) -> Result<usize, &'static str> {
        // Check a complete block including discarded samples before each codec call.
        *budget = budget.checked_sub(bound * self.channels * 2).ok_or(LIMIT)?;
        let block = decoder
            .decode(packet)
            .map_err(|_| "invalid compressed audio packet")?;
        let n = block.frames();
        if block.spec().rate() != self.rate
            || block.spec().channels().count() != self.channels
            || n > bound
        {
            return Err(SPEC);
        }
        let start = self.samples.len();
        let count = n * self.channels;
        // Amortize growth, but never request capacity beyond the remaining
        // allowance. Only the actual samples survive this source's decode.
        if start + count > self.samples.capacity() {
            let grow = start.max(count).min(count + *budget / 2);
            self.samples.try_reserve_exact(grow).map_err(|_| LIMIT)?;
        }
        self.samples.resize(start + count, 0);
        block.copy_to_slice_interleaved(&mut self.samples[start..]);
        Ok(n)
    }

    fn finish(self) -> Result<Wave, &'static str> {
        if self.samples.is_empty() {
            return Err("empty recording");
        }
        Ok(Wave::decoded(
            self.samples.into_boxed_slice(),
            self.rate,
            self.channels,
        ))
    }
}

// Preflight only small, complete metadata blocks. In particular don't forward
// picture, seek-table or application lengths to a general metadata parser.
fn flac_start(data: &[u8]) -> Result<usize, &'static str> {
    let mut bytes = data;
    let info = take(&mut bytes, 42)?;
    if !matches!(info[4], 0 | 128) || info[5..8] != [0, 0, 34] {
        return Err(FLAC);
    }
    let mut last = info[4] == 128;
    for kind in [4, 1] {
        if last || bytes.first().map(|b| b & 127) != Some(kind) {
            continue;
        }
        let h = take(&mut bytes, 4)?;
        last = h[0] >= 128;
        let n = u32::from_be_bytes([0, h[1], h[2], h[3]]) as usize;
        let block = take(&mut bytes, n)?;
        if kind == 4 {
            if n > 65535 {
                return Err(FLAC);
            }
            comments(block, true)?;
        } else if block.iter().any(|&b| b != 0) {
            return Err(FLAC);
        }
    }
    if !last {
        return Err(FLAC);
    }
    Ok(data.len() - bytes.len())
}

pub(super) fn read(mut data: &[u8], budget: &mut usize) -> Result<Wave, &'static str> {
    let flac = data.starts_with(b"fLaC");
    // Skip one bounded, opaque ID3v2 prefix. No embedded files or tag decoding.
    if data.starts_with(b"ID3") {
        let h = take(&mut data, 10)?;
        if !matches!(h[3], 3 | 4) || h[4..6] != [0, 0] || h[6..].iter().any(|&b| b >= 128) {
            return Err(MP3);
        }
        let n = h[6..].iter().fold(0usize, |n, &b| n * 128 + b as usize);
        take(&mut data, n)?;
    }
    let stream = MediaSourceStream::new(Box::new(Cursor::new(data)), Default::default());
    let mut offset;
    let mut reader: Box<dyn FormatReader + '_> = if flac {
        offset = flac_start(data)?;
        Box::new(FlacReader::try_new(stream, Default::default()).map_err(|_| FLAC)?)
    } else {
        if data.first() != Some(&0xff) {
            return Err(
                "unrecognized audio header. Supply a WAV, Ogg Opus, FLAC or gapless MP3 recording",
            );
        }
        if !data.starts_with(&[0xff, 0xfb]) || data.len() < 52 {
            return Err(MP3);
        }
        let tag = if data[3] >> 6 == 3 { 21 } else { 36 };
        if !matches!(&data[tag..tag + 4], b"Xing" | b"Info")
            || data[tag + 4..tag + 8] != 15u32.to_be_bytes()
            || u32::from_be_bytes(data[tag + 12..tag + 16].try_into().unwrap()) as usize
                != data.len()
        {
            return Err(MP3);
        }
        // The reader skips the information frame. Check its exact byte cost so
        // resynchronization or a truncated last frame can't silently drop data.
        let kbps = [
            0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 0,
        ][usize::from(data[2] >> 4)];
        let rate = match data[2] & 12 {
            0 => 44100,
            4 => 48000,
            _ => return Err(SPEC),
        };
        offset = 144000 * kbps / rate + usize::from(data[2] & 2 != 0);
        if offset < tag + 156 || offset > data.len() {
            return Err(MP3);
        }
        Box::new(MpaReader::try_new(stream, Default::default()).map_err(|_| MP3)?)
    };
    let [track] = reader.tracks() else {
        return Err(SPEC);
    };
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or(SPEC)?;
    let mut pcm = Pcm::new(
        params.sample_rate.ok_or(SPEC)?,
        params.channels.as_ref().ok_or(SPEC)?.count(),
    )?;
    let frames = track.num_frames.ok_or("missing recording duration")?;
    let mut raw = frames;
    if flac {
        if params.codec != CODEC_ID_FLAC || !matches!(params.bits_per_sample, Some(8 | 16 | 24)) {
            return Err(FLAC);
        }
    } else {
        let delay = track.delay.filter(|&d| d == 1105).ok_or(MP3)?;
        let padding = track
            .padding
            .filter(|&n| (1..=1152).contains(&n))
            .ok_or(MP3)?;
        if params.codec != CODEC_ID_MP3 || frames == 0 {
            return Err(MP3);
        }
        raw += u64::from(delay + padding);
    }
    if raw > (*budget / (2 * pcm.channels)) as u64 {
        return Err(LIMIT);
    }
    let mut decoder = get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default().verify(true))
        .map_err(|_| SPEC)?;
    while let Some(packet) = reader
        .next_packet()
        .map_err(|_| "invalid FLAC or MP3 frame")?
    {
        // Symphonia 0.6.1's MPEG packet duration still includes trim. Check
        // actual full Layer III blocks and the gapless total independently.
        let n = if flac { packet.block_dur().get() } else { 1152 };
        if n == 0
            || n > 65535
            || n > raw
            || !data[offset..].starts_with(&packet.data)
            || (flac && packet.pts.get() != pcm.frames() as i64)
        {
            return Err("inconsistent frame length, duration or skipped audio");
        }
        offset += packet.data.len();
        raw -= n;
        let got = pcm.decode(&mut *decoder, &packet, budget, n as usize)?;
        if flac && got as u64 != packet.dur.get() {
            return Err("inconsistent decoded duration");
        }
    }
    if offset != data.len() || raw != 0 || pcm.frames() as u64 != frames {
        return Err("truncated or inconsistent recording");
    }
    if flac && decoder.finalize().verify_ok != Some(true) {
        return Err("missing or inconsistent FLAC MD5");
    }
    pcm.finish()
}

pub(super) struct Vorbis {
    pcm: Pcm,
    ident: Vec<u8>,
    decoder: Option<Box<dyn AudioDecoder>>,
}

impl Vorbis {
    pub(super) fn new(id: &[u8]) -> Result<Self, &'static str> {
        if id.len() != 30 || id[28..] != [0xb8, 1] {
            return Err(VORBIS);
        }
        let rate = u32::from_le_bytes(id[12..16].try_into().unwrap());
        if !matches!(rate, 44100 | 48000) {
            return Err(SPEC);
        }
        Ok(Self {
            pcm: Pcm::new(rate, id[11] as usize)?,
            ident: id.to_vec(),
            decoder: None,
        })
    }

    pub(super) fn page(
        &mut self,
        reader: &mut BasePacketReader,
        sequence: u32,
        granule: u64,
        eos: bool,
        budget: &mut usize,
    ) -> Result<(), &'static str> {
        if sequence == 1 {
            let tags = reader.read_packet().ok_or(VORBIS)?;
            comments(
                tags.data
                    .strip_prefix(b"\x03vorbis")
                    .and_then(|b| b.strip_suffix(&[1]))
                    .ok_or(VORBIS)?,
                false,
            )?;
            let setup = reader.read_packet().ok_or(VORBIS)?;
            // Upstream limits each codebook, not their sum. Admit known bounded
            // libvorbis setups only, before any decoder allocation (not song IDs).
            let hash = format!("{:x}", Sha256::digest(&setup.data));
            let known = match (self.pcm.rate, self.pcm.channels) {
                (44100, 1) => [
                    "15204c180b5425de9e2c6402ed9a8487300943ed8013ac3ea63e5f073011a732",
                    "1a6785f8c979186c86ecee059a76609e6f44cdfbd7e9cd6ba6361f5bdb019a92",
                    "00830733c1983d78a0c4310d04ce6d80ec6077c73ff9464a86d10e1e97a49a06",
                ],
                (44100, 2) => [
                    "86fb99a97cc994e8359346ccc14f4e81c418d5955c11550a75ed1cd283175e7d",
                    "8dbb400d1883f8e30fd473a66978e934dfd4029393d187050f82e2069ceef7eb",
                    "936eace142731fecb7dff30e8eb7d4f858fa7d1be96675338d65bca0e289effe",
                ],
                (48000, 1) => [
                    "b27f80cb28852e2c96e62c51c8a6fa49123a589161888185c4089edd7215ef70",
                    "b1a3a1c2751584eea2585654ae118c35bd490ccb8870bf2494ea391a352ee704",
                    "b31b8ab438221970929ce5efe2b1d3e09dd923b23d2c2599573b48fb674f35ca",
                ],
                (48000, 2) => [
                    "a3286e615432ebd190bd804bc7970f4ae3ef33e2164145a20260c948d4bc7124",
                    "12f062eaac0fbe65db9c4f84da5c68a019ac14c21a24310ce0405328a03b6d0d",
                    "e29696dc86b52d72b5611c41a93605302dd96b1e8781ac48ab180fff4cc093fd",
                ],
                _ => return Err(VORBIS),
            };
            if granule != 0 || reader.read_packet().is_some() || !known.contains(&hash.as_str()) {
                return Err(VORBIS);
            }
            self.ident.extend(setup.data);
            let mut params = AudioCodecParameters::new();
            params
                .for_codec(CODEC_ID_VORBIS)
                .with_extra_data(std::mem::take(&mut self.ident).into_boxed_slice());
            self.decoder = Some(
                get_codecs()
                    .make_audio_decoder(&params, &Default::default())
                    .map_err(|_| VORBIS)?,
            );
            return Ok(());
        }
        let decoder = self.decoder.as_deref_mut().ok_or(VORBIS)?;
        let mut last = self.pcm.frames();
        while let Some(p) = reader.read_packet() {
            last = self.pcm.frames();
            let packet = Packet::new(0, Timestamp::ZERO, Duration::ZERO, p.data);
            self.pcm.decode(decoder, &packet, budget, 1024)?;
        }
        let end = self.pcm.frames() as u64;
        if granule > end
            || if eos {
                granule <= last as u64
            } else {
                granule != end
            }
        {
            return Err("invalid Vorbis granule or end trim");
        }
        self.pcm
            .samples
            .truncate(granule as usize * self.pcm.channels);
        Ok(())
    }

    pub(super) fn finish(self) -> Result<Wave, &'static str> {
        self.pcm.finish()
    }
}

#[cfg(test)]
#[test]
fn compressed_work() {
    let silence = include_bytes!("../../../../tests/fixtures/opus/silence.flac");
    let vorbis = include_bytes!("../../../../tests/fixtures/opus/left.ogg");
    let mut budget = 192000;
    assert_eq!(read(silence, &mut (budget - 1)).err(), Some(LIMIT));
    read(silence, &mut budget).unwrap();
    assert_eq!(budget, 0);
    // Granules don't grant allocation. Stop part-way through a valid page.
    let mut remaining = 3 * 4096;
    assert_eq!(super::parse(vorbis, &mut remaining).err(), Some(LIMIT));
    assert_eq!(remaining, 0);
    assert!(super::parse(vorbis, &mut 300000).is_ok());
}
