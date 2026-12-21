//! Real audio devices through `cpal` (Apache-2.0): listing, selection by name, capture and
//! playback. cpal streams are not `Send`, so each stream lives on its own small thread.
//!
//! Devices are identified by the name the operating system reports. The list can be refreshed
//! at any time and a stream whose device disappears reports [`CaptureEvent::Ended`], which lets
//! the engine fall back to the default device (microphone switching without restart).

use crate::error::{Result, VoiceError};
use crate::io::{CaptureEvent, CaptureSource, FrameAssembler, PlaybackSink, RingPlayback};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, SizedSample};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::Arc;
use std::time::Duration;

/// A device as shown in settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    /// Name reported by the operating system; also the selection key.
    pub name: String,
    /// True for the system default.
    pub is_default: bool,
    /// Default sample rate in Hz, if known.
    pub sample_rate: Option<u32>,
    /// Channel count of the default configuration, if known.
    pub channels: Option<u16>,
}

fn describe(d: &cpal::Device, default_name: &Option<String>, input: bool) -> Option<DeviceInfo> {
    let name = d.name().ok()?;
    let cfg = if input {
        d.default_input_config().ok()
    } else {
        d.default_output_config().ok()
    };
    Some(DeviceInfo {
        is_default: default_name.as_deref() == Some(name.as_str()),
        name,
        sample_rate: cfg.as_ref().map(|c| c.sample_rate().0),
        channels: cfg.as_ref().map(|c| c.channels()),
    })
}

/// Lists microphones. An empty list is a valid answer on machines without audio hardware.
pub fn list_input_devices() -> Result<Vec<DeviceInfo>> {
    let host = cpal::default_host();
    let default_name = host.default_input_device().and_then(|d| d.name().ok());
    let devices = host
        .input_devices()
        .map_err(|e| VoiceError::Audio(format!("cannot list input devices: {e}")))?;
    Ok(devices
        .filter_map(|d| describe(&d, &default_name, true))
        .collect())
}

/// Lists speakers.
pub fn list_output_devices() -> Result<Vec<DeviceInfo>> {
    let host = cpal::default_host();
    let default_name = host.default_output_device().and_then(|d| d.name().ok());
    let devices = host
        .output_devices()
        .map_err(|e| VoiceError::Audio(format!("cannot list output devices: {e}")))?;
    Ok(devices
        .filter_map(|d| describe(&d, &default_name, false))
        .collect())
}

fn find_device(name: Option<&str>, input: bool) -> Result<cpal::Device> {
    let host = cpal::default_host();
    match name {
        None => if input {
            host.default_input_device()
        } else {
            host.default_output_device()
        }
        .ok_or_else(|| {
            VoiceError::Audio(format!(
                "no default {} device",
                if input { "input" } else { "output" }
            ))
        }),
        Some(n) => {
            let mut devices = if input {
                host.input_devices()
            } else {
                host.output_devices()
            }
            .map_err(|e| VoiceError::Audio(format!("cannot list devices: {e}")))?;
            devices
                .find(|d| d.name().map(|x| x == n).unwrap_or(false))
                .ok_or_else(|| VoiceError::Audio(format!("device {n:?} not found")))
        }
    }
}

/// Microphone capture. The stream is opened by `start` and closed by `stop`, so the OS
/// recording indicator is on only while Sky listens.
pub struct CpalCapture {
    device_name: Option<String>,
    rx: Option<Receiver<Vec<f32>>>,
    stop_flag: Arc<AtomicBool>,
    lost: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl CpalCapture {
    /// `device_name` of `None` selects the system default.
    pub fn new(device_name: Option<String>) -> Self {
        Self {
            device_name,
            rx: None,
            stop_flag: Arc::new(AtomicBool::new(false)),
            lost: Arc::new(AtomicBool::new(false)),
            thread: None,
        }
    }

    /// Switches to another device; takes effect on the next `start`.
    pub fn select_device(&mut self, name: Option<String>) {
        self.stop();
        self.device_name = name;
    }
}

fn build_input<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    mut assembler: FrameAssembler,
    tx: SyncSender<Vec<f32>>,
    lost: Arc<AtomicBool>,
) -> std::result::Result<cpal::Stream, cpal::BuildStreamError>
where
    T: SizedSample + 'static,
    f32: cpal::FromSample<T>,
{
    let err_lost = lost;
    device.build_input_stream(
        config,
        move |data: &[T], _| {
            let f: Vec<f32> = data
                .iter()
                .map(|s| cpal::Sample::to_sample::<f32>(*s))
                .collect();
            if let Ok(frames) = assembler.push(&f) {
                for fr in frames {
                    // Drop frames if the consumer is behind; never block the audio thread.
                    let _ = tx.try_send(fr);
                }
            }
        },
        move |_e| err_lost.store(true, Ordering::Relaxed),
        None,
    )
}

impl CaptureSource for CpalCapture {
    fn start(&mut self) -> Result<()> {
        if self.thread.is_some() {
            return Ok(());
        }
        self.stop_flag.store(false, Ordering::Relaxed);
        self.lost.store(false, Ordering::Relaxed);
        let (frame_tx, frame_rx) = mpsc::sync_channel::<Vec<f32>>(256);
        let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();
        let name = self.device_name.clone();
        let stop = self.stop_flag.clone();
        let lost = self.lost.clone();
        let handle = std::thread::spawn(move || {
            let setup = || -> Result<cpal::Stream> {
                let device = find_device(name.as_deref(), true)?;
                let supported = device
                    .default_input_config()
                    .map_err(|e| VoiceError::Audio(format!("no input config: {e}")))?;
                let config: cpal::StreamConfig = supported.clone().into();
                let assembler =
                    FrameAssembler::new(config.sample_rate.0, config.channels as usize)?;
                let stream = match supported.sample_format() {
                    SampleFormat::F32 => {
                        build_input::<f32>(&device, &config, assembler, frame_tx, lost)
                    }
                    SampleFormat::I16 => {
                        build_input::<i16>(&device, &config, assembler, frame_tx, lost)
                    }
                    SampleFormat::U16 => {
                        build_input::<u16>(&device, &config, assembler, frame_tx, lost)
                    }
                    other => {
                        return Err(VoiceError::Audio(format!(
                            "unsupported sample format {other:?}"
                        )))
                    }
                }
                .map_err(|e| VoiceError::Audio(format!("cannot open microphone: {e}")))?;
                stream
                    .play()
                    .map_err(|e| VoiceError::Audio(format!("cannot start microphone: {e}")))?;
                Ok(stream)
            };
            match setup() {
                Ok(stream) => {
                    let _ = ready_tx.send(Ok(()));
                    while !stop.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    drop(stream);
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            }
        });
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => {
                self.rx = Some(frame_rx);
                self.thread = Some(handle);
                Ok(())
            }
            Ok(Err(e)) => {
                let _ = handle.join();
                Err(e)
            }
            Err(_) => {
                self.stop_flag.store(true, Ordering::Relaxed);
                Err(VoiceError::Audio(
                    "microphone did not open within 5 s".into(),
                ))
            }
        }
    }

    fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.rx = None;
    }

    fn next_frame(&mut self, timeout: Duration) -> Result<CaptureEvent> {
        let Some(rx) = &self.rx else {
            std::thread::sleep(timeout.min(Duration::from_millis(10)));
            return Ok(CaptureEvent::Timeout);
        };
        match rx.recv_timeout(timeout) {
            Ok(f) => Ok(CaptureEvent::Frame(f)),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if self.lost.load(Ordering::Relaxed) {
                    Ok(CaptureEvent::Ended)
                } else {
                    Ok(CaptureEvent::Timeout)
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => Ok(CaptureEvent::Ended),
        }
    }
}

impl Drop for CpalCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

fn build_output<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    ring: Arc<RingPlayback>,
    lost: Arc<AtomicBool>,
) -> std::result::Result<cpal::Stream, cpal::BuildStreamError>
where
    T: SizedSample + cpal::FromSample<f32> + 'static,
{
    let channels = config.channels as usize;
    let mut mono: Vec<f32> = Vec::new();
    device.build_output_stream(
        config,
        move |data: &mut [T], _| {
            let frames = data.len() / channels;
            mono.resize(frames, 0.0);
            ring.pull(&mut mono);
            for (i, frame) in data.chunks_mut(channels).enumerate() {
                let v: T = cpal::Sample::from_sample(mono[i]);
                frame.iter_mut().for_each(|s| *s = v);
            }
        },
        move |_e| lost.store(true, Ordering::Relaxed),
        None,
    )
}

/// Speaker output backed by a [`RingPlayback`] that the device callback drains.
pub struct CpalPlayback {
    ring: Arc<RingPlayback>,
    stop_flag: Arc<AtomicBool>,
    lost: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl CpalPlayback {
    /// Opens the output device (`None` = system default) and starts the stream.
    pub fn open(device_name: Option<&str>) -> Result<Self> {
        let name = device_name.map(str::to_string);
        let (ready_tx, ready_rx) = mpsc::channel::<Result<Arc<RingPlayback>>>();
        let stop = Arc::new(AtomicBool::new(false));
        let lost = Arc::new(AtomicBool::new(false));
        let (stop2, lost2) = (stop.clone(), lost.clone());
        let handle = std::thread::spawn(move || {
            let setup = || -> Result<(cpal::Stream, Arc<RingPlayback>)> {
                let device = find_device(name.as_deref(), false)?;
                let supported = device
                    .default_output_config()
                    .map_err(|e| VoiceError::Audio(format!("no output config: {e}")))?;
                let config: cpal::StreamConfig = supported.clone().into();
                let ring = Arc::new(RingPlayback::new(config.sample_rate.0)?);
                let stream = match supported.sample_format() {
                    SampleFormat::F32 => build_output::<f32>(&device, &config, ring.clone(), lost2),
                    SampleFormat::I16 => build_output::<i16>(&device, &config, ring.clone(), lost2),
                    SampleFormat::U16 => build_output::<u16>(&device, &config, ring.clone(), lost2),
                    other => {
                        return Err(VoiceError::Audio(format!(
                            "unsupported sample format {other:?}"
                        )))
                    }
                }
                .map_err(|e| VoiceError::Audio(format!("cannot open speaker: {e}")))?;
                stream
                    .play()
                    .map_err(|e| VoiceError::Audio(format!("cannot start speaker: {e}")))?;
                Ok((stream, ring))
            };
            match setup() {
                Ok((stream, ring)) => {
                    let _ = ready_tx.send(Ok(ring));
                    while !stop2.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    drop(stream);
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            }
        });
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(ring)) => Ok(Self {
                ring,
                stop_flag: stop,
                lost,
                thread: Some(handle),
            }),
            Ok(Err(e)) => {
                let _ = handle.join();
                Err(e)
            }
            Err(_) => {
                stop.store(true, Ordering::Relaxed);
                Err(VoiceError::Audio("speaker did not open within 5 s".into()))
            }
        }
    }

    /// The queue behind the device (for the echo-canceller reference tap).
    pub fn ring(&self) -> Arc<RingPlayback> {
        self.ring.clone()
    }

    /// True once the OS reported a stream error (device unplugged).
    pub fn device_lost(&self) -> bool {
        self.lost.load(Ordering::Relaxed)
    }
}

impl PlaybackSink for CpalPlayback {
    fn sample_rate(&self) -> u32 {
        self.ring.sample_rate()
    }
    fn enqueue(&self, samples: &[f32], rate: u32) -> Result<()> {
        self.ring.enqueue(samples, rate)
    }
    fn flush(&self) {
        self.ring.flush()
    }
    fn stats(&self) -> crate::io::PlaybackStats {
        self.ring.stats()
    }
    fn set_volume_db(&self, db: f32) {
        self.ring.set_volume_db(db)
    }
    fn volume_db(&self) -> f32 {
        self.ring.volume_db()
    }
}

impl Drop for CpalPlayback {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listing_works_without_hardware() {
        // CI runners and containers often have no audio devices; an empty list is fine,
        // a panic or a hard error is not.
        let _ = list_input_devices();
        let _ = list_output_devices();
    }

    #[test]
    fn unknown_device_is_a_clean_error() {
        let mut c = CpalCapture::new(Some("sky-no-such-microphone".into()));
        let err = c.start().unwrap_err();
        assert!(matches!(err, VoiceError::Audio(_)), "{err:?}");
        assert_eq!(
            c.next_frame(Duration::from_millis(1)).unwrap(),
            CaptureEvent::Timeout
        );
        assert!(CpalPlayback::open(Some("sky-no-such-speaker")).is_err());
    }
}
