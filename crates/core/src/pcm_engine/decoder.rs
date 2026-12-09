//! Pure-Rust Multi-Codec PCM Decoder (`crates/core/src/pcm_engine/decoder.rs`).
//!
//! - Fast RIFF/WAV decoder (`WavDecoder`) supporting 16-bit PCM (`fmt=1`) and 32-bit IEEE float (`fmt=3`).
//! - Multi-codec `SymphoniaDecoder` (when `pcm-symphonia` feature is enabled) supporting
//!   AAC/M4A (`isomp4`), FLAC, MP3, Vorbis/OGG, ALAC, MKV/WebM-PCM, and WAV with gapless
//!   packet trimming into interleaved `f32` frames.
//! - `UniversalPcmDecoder` auto-detects RIFF/WAVE fast path vs `SymphoniaDecoder`.

use std::io::{self, Read};

#[derive(Debug, Clone)]
pub struct DecodedPcmTrack {
    pub sample_rate: u32,
    pub channels: usize,
    pub samples: Vec<f32>,
    pub encoder_delay_frames: usize,
    pub trailing_padding_frames: usize,
}

impl DecodedPcmTrack {
    /// Returns the trimmed slice with codec encoder delay & trailing padding stripped.
    pub fn trimmed_samples(&self) -> &[f32] {
        let total_frames = self.samples.len() / self.channels.max(1);
        let start = self.encoder_delay_frames.min(total_frames) * self.channels;
        let end_frame = total_frames
            .saturating_sub(self.trailing_padding_frames)
            .max(self.encoder_delay_frames.min(total_frames));
        let end = (end_frame * self.channels).min(self.samples.len());
        &self.samples[start..end]
    }

    pub fn duration_ms(&self) -> u64 {
        let frames = self.trimmed_samples().len() / self.channels.max(1);
        ((frames as u64) * 1000) / (self.sample_rate.max(1) as u64)
    }

    /// Converts mono/multichannel PCM to interleaved `target_channels` (typically stereo = 2).
    pub fn into_channel_count(mut self, target_channels: usize) -> Self {
        let target = target_channels.max(1);
        if self.channels == target || self.samples.is_empty() {
            self.channels = target;
            return self;
        }
        let src_ch = self.channels.max(1);
        let frames = self.samples.len() / src_ch;
        let mut out = Vec::with_capacity(frames * target);
        for f in 0..frames {
            let base = f * src_ch;
            if src_ch == 1 {
                let s = self.samples[base];
                for _ in 0..target {
                    out.push(s);
                }
            } else if target == 1 {
                let sum: f32 = self.samples[base..base + src_ch].iter().sum();
                out.push(sum / src_ch as f32);
            } else {
                for c in 0..target {
                    let s = self.samples[base + c.min(src_ch - 1)];
                    out.push(s);
                }
            }
        }
        self.samples = out;
        self.channels = target;
        self
    }
}

pub trait PcmDecoder: Send {
    fn decode_all(&mut self, reader: &mut dyn Read) -> io::Result<DecodedPcmTrack>;
}

/// Pure-Rust RIFF/WAV decoder supporting 16-bit PCM (`fmt=1`) and 32-bit IEEE float (`fmt=3`).
pub struct WavDecoder;

impl WavDecoder {
    pub fn decode_wav(reader: &mut dyn Read) -> io::Result<DecodedPcmTrack> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes)?;
        Self::decode_wav_bytes(&bytes)
    }

    pub fn decode_wav_bytes(bytes: &[u8]) -> io::Result<DecodedPcmTrack> {
        if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "not a RIFF/WAVE stream",
            ));
        }

        let mut audio_format = 0u16;
        let mut channels = 0u16;
        let mut sample_rate = 0u32;
        let mut bits_per_sample = 0u16;
        let mut data_slice: Option<&[u8]> = None;

        let mut offset = 12usize;
        while offset + 8 <= bytes.len() {
            let chunk_id = &bytes[offset..offset + 4];
            let chunk_size = u32::from_le_bytes(
                bytes[offset + 4..offset + 8]
                    .try_into()
                    .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "chunk hdr"))?,
            ) as usize;
            let body_start = offset + 8;
            let body_end = body_start.saturating_add(chunk_size).min(bytes.len());
            if chunk_id == b"fmt " && body_end - body_start >= 16 {
                let fmt = &bytes[body_start..body_end];
                audio_format = u16::from_le_bytes([fmt[0], fmt[1]]);
                channels = u16::from_le_bytes([fmt[2], fmt[3]]);
                sample_rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
                bits_per_sample = u16::from_le_bytes([fmt[14], fmt[15]]);
            } else if chunk_id == b"data" {
                data_slice = Some(&bytes[body_start..body_end]);
            }
            offset = body_end + (chunk_size & 1);
        }

        let data = data_slice
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing WAV data chunk"))?;
        if channels == 0 || sample_rate == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid WAV format header",
            ));
        }

        let samples = match (audio_format, bits_per_sample) {
            (1, 16) => data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0)
                .collect(),
            (3, 32) => data
                .as_chunks::<4>()
                .0
                .iter()
                .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect(),
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    format!("unsupported WAV format={audio_format} bits={bits_per_sample}"),
                ));
            }
        };

        Ok(DecodedPcmTrack {
            sample_rate,
            channels: channels as usize,
            samples,
            encoder_delay_frames: 0,
            trailing_padding_frames: 0,
        })
    }
}

impl PcmDecoder for WavDecoder {
    fn decode_all(&mut self, reader: &mut dyn Read) -> io::Result<DecodedPcmTrack> {
        Self::decode_wav(reader)
    }
}

/// Pure-Rust Symphonia multi-codec decoder (AAC/M4A, FLAC, MP3, Vorbis/OGG, ALAC, MKV, WAV).
#[cfg(feature = "pcm-symphonia")]
pub struct SymphoniaDecoder {
    hint_extension: Option<String>,
}

#[cfg(feature = "pcm-symphonia")]
impl SymphoniaDecoder {
    pub fn new(hint_extension: Option<&str>) -> Self {
        Self {
            hint_extension: hint_extension
                .map(|ext| ext.trim().trim_start_matches('.').to_ascii_lowercase())
                .filter(|ext| !ext.is_empty()),
        }
    }

    pub fn decode_bytes(
        bytes: Vec<u8>,
        hint_extension: Option<&str>,
    ) -> io::Result<DecodedPcmTrack> {
        use symphonia::core::audio::{SampleBuffer, SignalSpec};
        use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
        use symphonia::core::errors::Error as SymphoniaError;
        use symphonia::core::formats::FormatOptions;
        use symphonia::core::io::MediaSourceStream;
        use symphonia::core::meta::MetadataOptions;
        use symphonia::core::probe::Hint;

        let cursor = io::Cursor::new(bytes);
        let mss = MediaSourceStream::new(Box::new(cursor), Default::default());

        let mut hint = Hint::new();
        if let Some(ext) = hint_extension
            .map(|e| e.trim().trim_start_matches('.'))
            .filter(|e| !e.is_empty())
        {
            hint.with_extension(ext);
        }

        let probed = symphonia::default::get_probe()
            .format(
                &hint,
                mss,
                &FormatOptions {
                    enable_gapless: true,
                    ..Default::default()
                },
                &MetadataOptions::default(),
            )
            .map_err(|e| {
                io::Error::new(io::ErrorKind::InvalidData, format!("probe failed: {e}"))
            })?;

        let mut format = probed.format;
        let track = format
            .default_track()
            .or_else(|| {
                format
                    .tracks()
                    .iter()
                    .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            })
            .ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "no decodable audio track found")
            })?;

        let track_id = track.id;
        let mut sample_rate = track.codec_params.sample_rate.unwrap_or(48_000);
        let mut channels = track
            .codec_params
            .channels
            .map(|c| c.count())
            .unwrap_or(2)
            .max(1);
        let mut decoder = symphonia::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
            .map_err(|e| {
                io::Error::new(
                    io::ErrorKind::Unsupported,
                    format!("unsupported audio codec: {e}"),
                )
            })?;

        let mut samples = Vec::new();
        let mut sample_buf: Option<(SampleBuffer<f32>, usize, SignalSpec)> = None;

        loop {
            let packet = match format.next_packet() {
                Ok(packet) => packet,
                Err(SymphoniaError::IoError(err)) if err.kind() == io::ErrorKind::UnexpectedEof => {
                    break;
                }
                Err(SymphoniaError::ResetRequired) => {
                    decoder.reset();
                    continue;
                }
                Err(err) => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("demux packet error: {err}"),
                    ));
                }
            };

            if packet.track_id() != track_id {
                continue;
            }

            match decoder.decode(&packet) {
                Ok(decoded) => {
                    let spec = *decoded.spec();
                    let frames_cap = decoded.capacity();
                    sample_rate = spec.rate.max(8_000);
                    channels = spec.channels.count().max(1);

                    let needs_realloc = match &sample_buf {
                        Some((_, cap, prev_spec)) => *cap < frames_cap || *prev_spec != spec,
                        None => true,
                    };
                    if needs_realloc {
                        sample_buf = Some((
                            SampleBuffer::<f32>::new(frames_cap as u64, spec),
                            frames_cap,
                            spec,
                        ));
                    }
                    if let Some((ref mut buf, _, _)) = sample_buf {
                        buf.copy_interleaved_ref(decoded);
                        samples.extend_from_slice(buf.samples());
                    }
                }
                Err(SymphoniaError::DecodeError(_)) => {
                    // Skip transient corrupt packet and continue decoding subsequent frames.
                    continue;
                }
                Err(SymphoniaError::IoError(err)) if err.kind() == io::ErrorKind::UnexpectedEof => {
                    break;
                }
                Err(err) => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("audio decode error: {err}"),
                    ));
                }
            }
        }

        if samples.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "audio stream produced zero PCM frames",
            ));
        }

        // `FormatOptions::enable_gapless` already trimmed packet-level encoder delay & padding.
        Ok(DecodedPcmTrack {
            sample_rate,
            channels,
            samples,
            encoder_delay_frames: 0,
            trailing_padding_frames: 0,
        })
    }
}

#[cfg(feature = "pcm-symphonia")]
impl PcmDecoder for SymphoniaDecoder {
    fn decode_all(&mut self, reader: &mut dyn Read) -> io::Result<DecodedPcmTrack> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes)?;
        Self::decode_bytes(bytes, self.hint_extension.as_deref())
    }
}

/// Unified decoder that uses the zero-overhead RIFF/WAV fast path when possible and
/// delegates compressed/lossless streams (AAC/M4A, FLAC, MP3, Vorbis/OGG, ALAC, MKV) to Symphonia.
pub struct UniversalPcmDecoder {
    hint_extension: Option<String>,
}

impl UniversalPcmDecoder {
    pub fn new(hint_extension: Option<&str>) -> Self {
        Self {
            hint_extension: hint_extension
                .map(|ext| ext.trim().trim_start_matches('.').to_ascii_lowercase())
                .filter(|ext| !ext.is_empty()),
        }
    }

    pub fn decode_bytes(
        bytes: Vec<u8>,
        hint_extension: Option<&str>,
    ) -> io::Result<DecodedPcmTrack> {
        if bytes.len() >= 12
            && &bytes[0..4] == b"RIFF"
            && &bytes[8..12] == b"WAVE"
            && let Ok(track) = WavDecoder::decode_wav_bytes(&bytes)
        {
            return Ok(track);
        }

        #[cfg(feature = "pcm-symphonia")]
        {
            SymphoniaDecoder::decode_bytes(bytes, hint_extension)
        }
        #[cfg(not(feature = "pcm-symphonia"))]
        {
            let _hint = hint_extension;
            WavDecoder::decode_wav_bytes(&bytes)
        }
    }
}

impl PcmDecoder for UniversalPcmDecoder {
    fn decode_all(&mut self, reader: &mut dyn Read) -> io::Result<DecodedPcmTrack> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes)?;
        Self::decode_bytes(bytes, self.hint_extension.as_deref())
    }
}
