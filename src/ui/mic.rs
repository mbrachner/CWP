//! Push-to-talk recording from the default input device (native only).

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use std::sync::{Arc, Mutex};

pub struct Recording {
    _stream: cpal::Stream,
    samples: Arc<Mutex<Vec<f32>>>,
    rate: u32,
}

impl Recording {
    pub fn start() -> Result<Self, String> {
        let dev = cpal::default_host().default_input_device().ok_or("no microphone found")?;
        let cfg = dev.default_input_config().map_err(|e| format!("microphone: {e}"))?;
        let rate = cfg.sample_rate().0;
        let channels = cfg.channels() as usize;
        let samples = Arc::new(Mutex::new(Vec::with_capacity(rate as usize * 10)));
        let stream = match cfg.sample_format() {
            cpal::SampleFormat::F32 => build::<f32>(&dev, &cfg.into(), channels, samples.clone()),
            cpal::SampleFormat::I16 => build::<i16>(&dev, &cfg.into(), channels, samples.clone()),
            cpal::SampleFormat::U16 => build::<u16>(&dev, &cfg.into(), channels, samples.clone()),
            cpal::SampleFormat::I32 => build::<i32>(&dev, &cfg.into(), channels, samples.clone()),
            f => return Err(format!("microphone: unsupported sample format {f}")),
        }?;
        stream.play().map_err(|e| format!("microphone: {e}"))?;
        Ok(Self { _stream: stream, samples, rate })
    }

    /// Stop and return the clip as 16 kHz mono 16-bit samples.
    pub fn finish(self) -> Vec<i16> {
        let rate = self.rate;
        let src = std::mem::take(&mut *self.samples.lock().unwrap());
        drop(self);
        cwp::stt::to_pcm16(&src, rate)
    }

    /// Errors after starting (only the browser reports these).
    pub fn error(&self) -> Option<String> {
        None
    }

    pub fn seconds(&self) -> f32 {
        self.samples.lock().map(|s| s.len() as f32 / self.rate as f32).unwrap_or(0.0)
    }
}

fn build<T: SizedSample>(
    dev: &cpal::Device,
    cfg: &cpal::StreamConfig,
    channels: usize,
    out: Arc<Mutex<Vec<f32>>>,
) -> Result<cpal::Stream, String>
where
    f32: FromSample<T>,
{
    dev.build_input_stream(
        cfg,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            if let Ok(mut buf) = out.lock() {
                for frame in data.chunks(channels.max(1)) {
                    let sum: f32 = frame.iter().map(|s| s.to_sample::<f32>()).sum();
                    buf.push(sum / frame.len() as f32);
                }
            }
        },
        |e| eprintln!("microphone error: {e}"),
        None,
    )
    .map_err(|e| format!("microphone: {e}"))
}
