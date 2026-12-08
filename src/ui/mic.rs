//! Push-to-talk recording from the default input device (native only).

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use std::sync::{Arc, Mutex};

/// Sample rate sent to the speech service.
pub const RATE: u32 = 16_000;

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
        resample(&src, rate, RATE).into_iter().map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16).collect()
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

/// Linear-interpolation resampling (speech only needs to be intelligible).
fn resample(src: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || src.is_empty() {
        return src.to_vec();
    }
    let n = (src.len() as u64 * to as u64 / from as u64) as usize;
    let step = from as f64 / to as f64;
    (0..n)
        .map(|i| {
            let x = i as f64 * step;
            let k = x as usize;
            let f = (x - k as f64) as f32;
            let a = src[k.min(src.len() - 1)];
            let b = src[(k + 1).min(src.len() - 1)];
            a + (b - a) * f
        })
        .collect()
}
