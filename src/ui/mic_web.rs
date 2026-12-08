//! Push-to-talk recording in the browser (Web Audio).
//!
//! `getUserMedia` answers asynchronously (the first time after the browser has
//! asked for permission), so a recording starts empty and fills once the
//! microphone is open. Errors arrive the same way and are read with `error()`.

use std::cell::RefCell;
use std::rc::{Rc, Weak};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{AudioContext, AudioProcessingEvent, MediaStream, MediaStreamAudioSourceNode, ScriptProcessorNode};

#[derive(Default)]
struct State {
    samples: Vec<f32>,
    rate: u32,
    stopped: bool,
    error: Option<String>,
    stream: Option<MediaStream>,
    ctx: Option<AudioContext>,
    source: Option<MediaStreamAudioSourceNode>,
    node: Option<ScriptProcessorNode>,
    callback: Option<Closure<dyn FnMut(AudioProcessingEvent)>>,
}

pub struct Recording {
    st: Rc<RefCell<State>>,
}

fn js_err(e: JsValue) -> String {
    let msg = e
        .dyn_ref::<js_sys::Error>()
        .map(|e| String::from(e.message()))
        .or_else(|| e.as_string())
        .unwrap_or_else(|| format!("{e:?}"));
    format!("microphone: {msg}")
}

impl Recording {
    pub fn start() -> Result<Self, String> {
        let window = web_sys::window().ok_or("no window")?;
        let devices = window.navigator().media_devices().map_err(|_| "microphone needs an https page")?;
        let constraints = web_sys::MediaStreamConstraints::new();
        constraints.set_audio(&JsValue::TRUE);
        let promise = devices.get_user_media_with_constraints(&constraints).map_err(js_err)?;
        let st = Rc::new(RefCell::new(State::default()));
        let weak = Rc::downgrade(&st);
        wasm_bindgen_futures::spawn_local(async move {
            let res = JsFuture::from(promise).await;
            let Some(st) = weak.upgrade() else {
                // Released before the microphone opened: close it again.
                if let Ok(s) = res {
                    stop_tracks(&s.unchecked_into());
                }
                return;
            };
            match res {
                Ok(s) => {
                    let stream: MediaStream = s.unchecked_into();
                    if st.borrow().stopped {
                        stop_tracks(&stream);
                    } else if let Err(e) = open(&st, stream) {
                        st.borrow_mut().error = Some(e);
                    }
                }
                Err(e) => st.borrow_mut().error = Some(js_err(e)),
            }
        });
        Ok(Self { st })
    }

    pub fn error(&self) -> Option<String> {
        self.st.borrow().error.clone()
    }

    pub fn seconds(&self) -> f32 {
        let s = self.st.borrow();
        if s.rate == 0 { 0.0 } else { s.samples.len() as f32 / s.rate as f32 }
    }

    /// Stop and return the clip as 16 kHz mono 16-bit samples.
    pub fn finish(self) -> Vec<i16> {
        let mut s = self.st.borrow_mut();
        s.stopped = true;
        close(&mut s);
        let samples = std::mem::take(&mut s.samples);
        cwp::stt::to_pcm16(&samples, s.rate)
    }
}

impl Drop for Recording {
    fn drop(&mut self) {
        if let Ok(mut s) = self.st.try_borrow_mut() {
            s.stopped = true;
            close(&mut s);
        }
    }
}

fn open(st: &Rc<RefCell<State>>, stream: MediaStream) -> Result<(), String> {
    let ctx = AudioContext::new().map_err(js_err)?;
    let _ = ctx.resume();
    let source = ctx.create_media_stream_source(&stream).map_err(js_err)?;
    let node = ctx
        .create_script_processor_with_buffer_size_and_number_of_input_channels_and_number_of_output_channels(4096, 1, 1)
        .map_err(js_err)?;
    let weak: Weak<RefCell<State>> = Rc::downgrade(st);
    let callback = Closure::<dyn FnMut(AudioProcessingEvent)>::new(move |e: AudioProcessingEvent| {
        if let (Some(st), Ok(buf)) = (weak.upgrade(), e.input_buffer())
            && let Ok(data) = buf.get_channel_data(0)
            && let Ok(mut s) = st.try_borrow_mut()
            && !s.stopped
        {
            s.samples.extend_from_slice(&data);
        }
    });
    node.set_onaudioprocess(Some(callback.as_ref().unchecked_ref()));
    source.connect_with_audio_node(&node).map_err(js_err)?;
    // The processor only runs while connected to the output; it writes silence.
    node.connect_with_audio_node(&ctx.destination()).map_err(js_err)?;
    let mut s = st.borrow_mut();
    s.rate = ctx.sample_rate() as u32;
    s.stream = Some(stream);
    s.ctx = Some(ctx);
    s.source = Some(source);
    s.node = Some(node);
    s.callback = Some(callback);
    Ok(())
}

fn close(s: &mut State) {
    if let Some(node) = s.node.take() {
        node.set_onaudioprocess(None);
        let _ = node.disconnect();
    }
    if let Some(src) = s.source.take() {
        let _ = src.disconnect();
    }
    if let Some(ctx) = s.ctx.take() {
        let _ = ctx.close();
    }
    if let Some(stream) = s.stream.take() {
        stop_tracks(&stream);
    }
    s.callback = None;
}

fn stop_tracks(stream: &MediaStream) {
    for t in stream.get_tracks().iter() {
        if let Ok(t) = t.dyn_into::<web_sys::MediaStreamTrack>() {
            t.stop();
        }
    }
}

/// Relay settings are kept in the browser's local storage.
pub fn load(key: &str) -> Option<String> {
    web_sys::window()?.local_storage().ok()??.get_item(key).ok()?
}

pub fn save(key: &str, value: &str) {
    if let Some(s) = web_sys::window().and_then(|w| w.local_storage().ok().flatten()) {
        let _ = if value.is_empty() { s.remove_item(key) } else { s.set_item(key, value) };
    }
}
