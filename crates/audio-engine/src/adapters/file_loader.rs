//! `symphonia` adapter implementing [`AudioFileLoader`] for `.wav` and `.ogg` files.

use crate::ports::{AudioFileLoader, DecodedAudio};
use anyhow::{anyhow, Context};
use std::fs::File;
use std::path::Path;
use std::sync::Arc;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

pub struct SymphoniaFileLoader;

impl AudioFileLoader for SymphoniaFileLoader {
    fn load_mono(&self, path: &Path) -> anyhow::Result<DecodedAudio> {
        let file = File::open(path)
            .with_context(|| format!("failed to open audio file {}", path.display()))?;
        let mss = MediaSourceStream::new(Box::new(file), Default::default());

        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }

        let probed = symphonia::default::get_probe()
            .format(
                &hint,
                mss,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .with_context(|| format!("unsupported audio container: {}", path.display()))?;

        let mut format = probed.format;
        let track = format
            .default_track()
            .ok_or_else(|| anyhow!("no audio tracks found in {}", path.display()))?;
        let track_id = track.id;
        let sample_rate = track.codec_params.sample_rate.unwrap_or(48_000);
        let channels = track.codec_params.channels.map(|c| c.count()).unwrap_or(1);

        let mut decoder = symphonia::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
            .with_context(|| format!("failed to initialize codec for {}", path.display()))?;

        let mut mono_samples = Vec::new();
        let mut sample_buf: Option<SampleBuffer<f32>> = None;

        loop {
            let packet = match format.next_packet() {
                Ok(packet) => packet,
                Err(SymphoniaError::IoError(err))
                    if err.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    break;
                }
                Err(SymphoniaError::ResetRequired) => continue,
                Err(err) => return Err(err.into()),
            };

            if packet.track_id() != track_id {
                continue;
            }

            let decoded = match decoder.decode(&packet) {
                Ok(d) => d,
                Err(SymphoniaError::DecodeError(_)) => continue,
                Err(err) => return Err(err.into()),
            };

            let spec = *decoded.spec();
            let buf = sample_buf.get_or_insert_with(|| {
                SampleBuffer::<f32>::new(decoded.capacity() as u64, spec)
            });
            buf.copy_interleaved_ref(decoded);

            let ch = spec.channels.count().max(channels).max(1);
            for frame in buf.samples().chunks(ch) {
                let sum: f32 = frame.iter().copied().sum();
                mono_samples.push(sum / frame.len() as f32);
            }
        }

        Ok(DecodedAudio {
            sample_rate,
            samples: Arc::from(mono_samples),
        })
    }
}
