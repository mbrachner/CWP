//! Audio output for pilot voices (desktop, default output device).

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

pub struct Speaker {
    _stream: cpal::Stream,
    queue: Arc<Mutex<VecDeque<f32>>>,
    rate: u32,
}

impl Speaker {
    pub fn new() -> Result<Self, String> {
        let dev = cpal::default_host().default_output_device().ok_or("no audio output device")?;
        let cfg = dev.default_output_config().map_err(|e| format!("audio output: {e}"))?;
        let rate = cfg.sample_rate().0;
        let ch = cfg.channels() as usize;
        let queue = Arc::new(Mutex::new(VecDeque::new()));
        let q = queue.clone();
        let stream = match cfg.sample_format() {
            cpal::SampleFormat::F32 => build::<f32>(&dev, &cfg.into(), ch, q),
            cpal::SampleFormat::I16 => build::<i16>(&dev, &cfg.into(), ch, q),
            cpal::SampleFormat::U16 => build::<u16>(&dev, &cfg.into(), ch, q),
            cpal::SampleFormat::I32 => build::<i32>(&dev, &cfg.into(), ch, q),
            f => return Err(format!("audio output: unsupported sample format {f}")),
        }?;
        stream.play().map_err(|e| format!("audio output: {e}"))?;
        Ok(Self { _stream: stream, queue, rate })
    }

    /// Queue mono samples recorded at `rate` for playback.
    pub fn play(&mut self, samples: &[f32], rate: u32) {
        let s = cwp::stt::resample(samples, rate, self.rate);
        if let Ok(mut q) = self.queue.lock() {
            q.extend(s);
        }
    }

    /// Still playing something.
    pub fn busy(&self) -> bool {
        self.queue.lock().map(|q| !q.is_empty()).unwrap_or(false)
    }
}

fn build<T: SizedSample + FromSample<f32>>(
    dev: &cpal::Device,
    cfg: &cpal::StreamConfig,
    channels: usize,
    queue: Arc<Mutex<VecDeque<f32>>>,
) -> Result<cpal::Stream, String> {
    dev.build_output_stream(
        cfg,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            let mut q = queue.lock().ok();
            for frame in data.chunks_mut(channels.max(1)) {
                let v = q.as_mut().and_then(|q| q.pop_front()).unwrap_or(0.0);
                for s in frame {
                    *s = T::from_sample(v);
                }
            }
        },
        |e| eprintln!("audio output error: {e}"),
        None,
    )
    .map_err(|e| format!("audio output: {e}"))
}
