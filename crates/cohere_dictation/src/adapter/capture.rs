//! Native microphone capture and streaming conversion to mono PCM.

use std::fmt::Write as _;
use std::ops::ControlFlow::{self, Break, Continue};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use audioadapter_buffers::direct::InterleavedSlice;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    Device, DeviceId, FromSample, Host, I24, SampleFormat, SizedSample, Stream, StreamConfig, U24,
};
use indexmap::IndexMap;
use ringbuf::traits::{Consumer, Producer, Split};
use ringbuf::{HeapProd, HeapRb};
use rubato::{Fft, FixedSync, Resampler};

use crate::domain::Error;
use crate::service::SAMPLE_RATE;

const SCRATCH_FRAMES: usize = 1024;

#[cfg(target_os = "linux")]
fn host() -> Result<Host, Error> {
    use cpal::HostId::{Alsa, PulseAudio};

    if cpal::available_hosts().contains(&PulseAudio)
        && let Ok(host) = cpal::host_from_id(PulseAudio)
    {
        return Ok(host);
    }
    cpal::host_from_id(Alsa).map_err(|err| Error::context("could not open ALSA", err))
}

#[cfg(target_os = "macos")]
fn host() -> Result<Host, Error> {
    cpal::host_from_id(cpal::HostId::CoreAudio)
        .map_err(|err| Error::context("could not open CoreAudio", err))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
#[expect(
    clippy::unnecessary_wraps,
    reason = "shared interface with fallible host selection"
)]
fn host() -> Result<Host, Error> {
    Ok(cpal::default_host())
}

fn microphone_id(device: &Device) -> Option<DeviceId> {
    device.id().ok().filter(is_microphone)
}

fn is_microphone(id: &DeviceId) -> bool {
    #[cfg(target_os = "linux")]
    return id.host() != cpal::HostId::PulseAudio || !id.id().ends_with(".monitor");
    #[cfg(not(target_os = "linux"))]
    {
        let _ = id;
        true
    }
}

fn microphones(host: &Host) -> Result<impl Iterator<Item = (DeviceId, Device)> + use<>, Error> {
    Ok(host
        .input_devices()
        .map_err(|err| Error::context("could not list microphones", err))?
        .filter_map(|device| Some((microphone_id(&device)?, device))))
}

pub(super) fn list_microphones() -> Result<IndexMap<String, String>, Error> {
    Ok(microphones(&host()?)?
        .map(|(id, device)| {
            let name = device.description();
            let name = name.as_ref().map_or(id.id(), |desc| desc.name());
            (id.id().to_owned(), name.to_owned())
        })
        .collect())
}

fn select(host: &Host, microphone: Option<&str>) -> Result<Device, Error> {
    if let Some(wanted) = microphone {
        let mut message = String::from("unknown microphone. Available:");
        for (id, device) in microphones(host)? {
            if id.id() == wanted {
                return Ok(device);
            }
            let _ = write!(message, "\n  {}", id.id());
        }
        Err(Error::new(2, message))
    } else {
        host.default_input_device()
            .filter(|device| microphone_id(device).is_some())
            .ok_or_else(|| Error::new(1, "no usable default microphone"))
    }
}

pub(super) fn capture(
    microphone: Option<&str>,
    stop: &AtomicBool,
    on_ready: impl FnOnce(),
    mut on_pcm: impl FnMut(&[i16]) -> Result<ControlFlow<()>, Error>,
) -> Result<(), Error> {
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    let setup = (|| {
        let device = select(&host()?, microphone)?;
        let config = device
            .default_input_config()
            .map_err(|err| Error::context("could not configure microphone", err))?;
        Ok::<_, Error>((device, config))
    })();
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    let (device, config) = setup?;
    let rate = config.sample_rate() as usize;
    let mut converter = Converter::new(rate)?;
    let (producer, mut consumer) = HeapRb::<f32>::new(rate).split();
    let overflow = Arc::new(AtomicBool::new(false));
    let (error_tx, error_rx) = mpsc::sync_channel(1);
    let build = build_stream(
        &device,
        config.config(),
        config.sample_format(),
        producer,
        Arc::clone(&overflow),
        error_tx,
    );
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    let stream = build?;
    stream
        .play()
        .map_err(|err| Error::context("could not start microphone", err))?;
    on_ready();

    let check_errors = || {
        if overflow.load(Ordering::Relaxed) {
            return Err(Error::new(1, "microphone audio buffer overflow"));
        }
        if let Ok(err) = error_rx.try_recv() {
            return Err(Error::context("microphone stream failed", err));
        }
        Ok(())
    };
    let mut scratch = [0.0; SCRATCH_FRAMES];
    while !stop.load(Ordering::Acquire) {
        check_errors()?;
        let count = consumer.pop_slice(&mut scratch);
        if count == 0 {
            thread::park_timeout(Duration::from_millis(20));
        } else if converter.push(&scratch[..count], &mut on_pcm)?.is_break() {
            drop(stream);
            return check_errors();
        }
    }
    drop(stream);
    check_errors()?;
    loop {
        let count = consumer.pop_slice(&mut scratch);
        if count == 0 {
            let _ = converter.finish(&mut on_pcm)?;
            return Ok(());
        }
        if converter.push(&scratch[..count], &mut on_pcm)?.is_break() {
            return Ok(());
        }
    }
}

fn build_stream(
    device: &Device,
    config: StreamConfig,
    format: SampleFormat,
    producer: HeapProd<f32>,
    overflow: Arc<AtomicBool>,
    error_tx: mpsc::SyncSender<cpal::Error>,
) -> Result<Stream, Error> {
    let channels = config.channels;
    let (audio_thread, error_thread) = (thread::current(), thread::current());
    let on_error = move |error| {
        let _ = error_tx.try_send(error);
        error_thread.unpark();
    };
    macro_rules! stream {
        ($ty:ty) => {{
            let mut producer = producer;
            device.build_input_stream::<$ty, _, _>(
                config,
                move |data, _| {
                    let frames = mono_frames(data, channels);
                    let count = frames.len();
                    if producer.push_iter(frames) != count {
                        overflow.store(true, Ordering::Relaxed);
                    }
                    audio_thread.unpark();
                },
                on_error,
                Some(Duration::from_secs(2)),
            )
        }};
    }
    match format {
        SampleFormat::I8 => stream!(i8),
        SampleFormat::I16 => stream!(i16),
        SampleFormat::I24 => stream!(I24),
        SampleFormat::I32 => stream!(i32),
        SampleFormat::I64 => stream!(i64),
        SampleFormat::U8 => stream!(u8),
        SampleFormat::U16 => stream!(u16),
        SampleFormat::U24 => stream!(U24),
        SampleFormat::U32 => stream!(u32),
        SampleFormat::U64 => stream!(u64),
        SampleFormat::F32 => stream!(f32),
        SampleFormat::F64 => stream!(f64),
        _ => {
            return Err(Error::new(
                1,
                format!("unsupported microphone sample format: {format}"),
            ));
        }
    }
    .map_err(|err| Error::context("could not build microphone stream", err))
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "the mean of finite f32 samples fits in f32"
)]
fn mono_frames<T: SizedSample>(data: &[T], channels: u16) -> impl ExactSizeIterator<Item = f32>
where
    f32: FromSample<T>,
{
    data.chunks_exact(usize::from(channels)).map(move |frame| {
        let sum: f64 = frame
            .iter()
            .map(|sample| sample.to_sample::<f32>())
            .filter(|sample| sample.is_finite())
            .map(f64::from)
            .sum();
        (sum / f64::from(channels)) as f32
    })
}

struct Converter {
    fft: Option<Resampling>,
    pcm: Vec<i16>,
}

impl Converter {
    fn new(rate: usize) -> Result<Self, Error> {
        let fft = (rate != SAMPLE_RATE)
            .then(|| Resampling::new(rate))
            .transpose()?;
        let capacity = fft.as_ref().map_or(SCRATCH_FRAMES, |fft| fft.output.len());
        Ok(Self {
            fft,
            pcm: Vec::with_capacity(capacity),
        })
    }

    fn push(
        &mut self,
        mut input: &[f32],
        sink: &mut impl FnMut(&[i16]) -> Result<ControlFlow<()>, Error>,
    ) -> Result<ControlFlow<()>, Error> {
        let Some(fft) = &mut self.fft else {
            return emit(input, &mut self.pcm, sink);
        };
        while !input.is_empty() {
            let count = input.len().min(fft.input.len() - fft.pending);
            fft.input[fft.pending..fft.pending + count].copy_from_slice(&input[..count]);
            fft.pending += count;
            fft.real_frames += count as u64;
            input = &input[count..];
            if fft.pending == fft.input.len() && fft.process(&mut self.pcm, sink)?.is_break() {
                return Ok(Break(()));
            }
        }
        Ok(Continue(()))
    }

    fn finish(
        &mut self,
        sink: &mut impl FnMut(&[i16]) -> Result<ControlFlow<()>, Error>,
    ) -> Result<ControlFlow<()>, Error> {
        if let Some(fft) = &mut self.fft {
            let budget = fft.budget();
            while u128::from(fft.delivered) < budget {
                fft.input[fft.pending..].fill(0.0);
                if fft.process(&mut self.pcm, sink)?.is_break() {
                    return Ok(Break(()));
                }
            }
        }
        Ok(Continue(()))
    }
}

struct Resampling {
    fft: Fft<f32>,
    rate: usize,
    input: Vec<f32>,
    output: Vec<f32>,
    pending: usize,
    delay: usize,
    real_frames: u64,
    delivered: u64,
}

impl Resampling {
    fn new(rate: usize) -> Result<Self, Error> {
        let fft = Fft::new(rate, SAMPLE_RATE, (rate / 100).max(1), 1, FixedSync::Both)
            .map_err(|err| Error::context("could not configure microphone resampling", err))?;
        Ok(Self {
            rate,
            input: vec![0.0; fft.input_frames_next()],
            output: vec![0.0; fft.output_frames_max()],
            pending: 0,
            delay: fft.output_delay(),
            real_frames: 0,
            delivered: 0,
            fft,
        })
    }

    fn budget(&self) -> u128 {
        u128::from(self.real_frames) * SAMPLE_RATE as u128 / self.rate as u128
    }

    fn process(
        &mut self,
        pcm: &mut Vec<i16>,
        sink: &mut impl FnMut(&[i16]) -> Result<ControlFlow<()>, Error>,
    ) -> Result<ControlFlow<()>, Error> {
        let input = InterleavedSlice::new(&self.input, 1, self.input.len());
        let frames = self.output.len();
        let output = InterleavedSlice::new_mut(&mut self.output, 1, frames);
        let (_, count) = self
            .fft
            .process_into_buffer(
                &input.map_err(|err| Error::context("invalid resampling input", err))?,
                &mut output.map_err(|err| Error::context("invalid resampling output", err))?,
                None,
            )
            .map_err(|err| Error::context("could not resample microphone audio", err))?;
        self.pending = 0;
        let start = self.delay.min(count);
        self.delay -= start;
        let remaining = self.budget() - u128::from(self.delivered);
        let emit_count = (count - start).min(usize::try_from(remaining).unwrap_or(usize::MAX));
        self.delivered += emit_count as u64;
        emit(&self.output[start..start + emit_count], pcm, sink)
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "rounded samples saturate to i16"
)]
fn emit(
    samples: &[f32],
    pcm: &mut Vec<i16>,
    sink: &mut impl FnMut(&[i16]) -> Result<ControlFlow<()>, Error>,
) -> Result<ControlFlow<()>, Error> {
    if samples.is_empty() {
        return Ok(Continue(()));
    }
    pcm.clear();
    pcm.extend(
        samples
            .iter()
            .map(|sample| (sample * 32768.0).round() as i16),
    );
    sink(pcm)
}

#[cfg(test)]
mod tests {
    use std::f32::consts::TAU;

    use super::{Break, Continue, Converter, mono_frames};

    #[cfg(target_os = "linux")]
    #[test]
    fn monitor_suffix_excludes_pulse_sources_only() {
        use cpal::{DeviceId, HostId};

        assert!(!super::is_microphone(&DeviceId::new(
            HostId::PulseAudio,
            "speaker.monitor"
        )));
        assert!(super::is_microphone(&DeviceId::new(
            HostId::PulseAudio,
            "usb-mic"
        )));
        assert!(super::is_microphone(&DeviceId::new(
            HostId::Alsa,
            "alsa.monitor"
        )));
    }

    fn convert_stereo(rate: usize, frames: usize) -> Vec<i16> {
        let rate_hz = u16::try_from(rate).unwrap();
        let stereo: Vec<_> = (0..u16::try_from(frames).unwrap())
            .flat_map(|index| {
                let tone = (f32::from(index) * TAU * 1000.0 / f32::from(rate_hz)).sin();
                [tone * 0.75, tone * 0.25]
            })
            .collect();
        let mut converter = Converter::new(rate).unwrap();
        let mut output = Vec::new();
        let mut sink = |pcm: &[i16]| {
            assert_ne!(pcm, []);
            output.extend_from_slice(pcm);
            Ok(Continue(()))
        };
        let mut offset = 0;
        for size in [37, 511, 5, 1021, 19].into_iter().cycle() {
            if offset == frames {
                break;
            }
            let end = (offset + size).min(frames);
            let mono: Vec<_> = mono_frames(&stereo[offset * 2..end * 2], 2).collect();
            assert!(converter.push(&mono, &mut sink).unwrap().is_continue());
            offset = end;
        }
        assert!(converter.finish(&mut sink).unwrap().is_continue());
        output
    }

    #[test]
    fn resampling_preserves_stereo_mean_and_alignment_through_tail() {
        // The 441-frame sinc is centered at frame 220, half an input frame
        // before the nominal delay. The 480-frame sinc has no such offset.
        for (rate, phase) in [(44_100, TAU * 500.0 / 44_100.0), (48_000, 0.0)] {
            let frames = rate * 7 / 100 + 17;
            let output = convert_stereo(rate, frames);
            assert_eq!(output.len(), frames * 16_000 / rate);
            for (index, &sample) in (0u16..).zip(&output) {
                let expected = 0.5 * (f32::from(index % 16) * TAU / 16.0 + phase).sin();
                let index = usize::from(index);
                let transient = index < 48 || output.len() - index <= 48;
                let tolerance = if transient { 0.10 } else { 0.005 };
                let actual = f32::from(sample) / 32768.0;
                assert!(
                    (actual - expected).abs() < tolerance,
                    "{rate} Hz, frame {index}: {actual} vs {expected}"
                );
            }
        }
    }

    #[test]
    fn sub_block_tail_uses_exact_output_budget_including_zero() {
        for rate in [44_100, 48_000] {
            assert_eq!(convert_stereo(rate, 1), [] as [i16; 0]);
            assert_eq!(convert_stereo(rate, 97).len(), 97 * 16_000 / rate);
        }
    }

    #[test]
    fn native_rate_has_no_delay_and_clips_and_mixes_pcm() {
        let mut converter = Converter::new(16_000).unwrap();
        let signed: Vec<_> = mono_frames(
            &[
                -2.0_f32,
                -1.0,
                0.5,
                0.25,
                2.0,
                1.0,
                f32::NAN,
                0.5,
                f32::INFINITY,
                -0.5,
            ],
            2,
        )
        .collect();
        let unsigned: Vec<_> = mono_frames(&[32_768_u16, 32_768], 2).collect();
        let mut output = Vec::new();
        let mut sink = |pcm: &[i16]| {
            output.extend_from_slice(pcm);
            Ok(Continue(()))
        };
        assert!(converter.push(&signed, &mut sink).unwrap().is_continue());
        assert!(converter.push(&unsigned, &mut sink).unwrap().is_continue());
        assert!(converter.finish(&mut sink).unwrap().is_continue());
        assert_eq!(output, [i16::MIN, 12_288, i16::MAX, 8192, -8192, 0]);
    }

    #[test]
    fn first_sink_break_stops_conversion_of_remaining_blocks() {
        let mut converter = Converter::new(48_000).unwrap();
        let mut calls = 0;
        assert!(
            converter
                .push(&[0.25; 1920], &mut |_| {
                    calls += 1;
                    Ok(Break(()))
                })
                .unwrap()
                .is_break()
        );
        assert_eq!(calls, 1);
    }
}
