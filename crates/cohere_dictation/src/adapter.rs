//! Audio capture and voice activity detection.

mod capture;
mod model;

use std::fs::File;
use std::io::BufWriter;
use std::ops::ControlFlow::{self, Break, Continue};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc::Sender};
use std::thread::{self, JoinHandle};

use hound::{SampleFormat, WavSpec, WavWriter};
use indexmap::IndexMap;
use signal_hook::consts::SIGINT;
use signal_hook::iterator::{Handle, Signals};
use tempfile::{NamedTempFile, TempPath};
use webrtc_vad::{SampleRate, Vad, VadMode};

use crate::domain::Error;
use crate::service::{FRAME_SIZE, SAMPLE_RATE, Utterances};

pub(crate) use self::model::default_model;

const MAX_WAV_SAMPLES: u32 = (u32::MAX - 36) / 2;
#[expect(
    clippy::cast_possible_truncation,
    reason = "the fixed PCM rate fits in u32"
)]
const WAV_RATE: u32 = SAMPLE_RATE as u32;

/// List microphone IDs and their descriptions.
///
/// # Errors
///
/// Returns an error if the audio host cannot open or enumerate devices.
pub fn list_microphones() -> Result<IndexMap<String, String>, Error> {
    capture::list_microphones()
}

/// Record a mono, 16 kHz, signed 16-bit WAV until the duration expires or Ctrl-C arrives.
///
/// # Errors
///
/// Returns an error for invalid arguments, an unknown microphone, or a failed recording.
pub fn record(output: &Path, microphone: Option<&str>, duration: Option<f64>) -> Result<(), Error> {
    if output
        .extension()
        .is_some_and(|ext| !ext.eq_ignore_ascii_case("wav"))
    {
        return Err(Error::new(
            2,
            "record writes WAV files; use a .wav output path",
        ));
    }
    let limit = duration
        .map(output_samples)
        .transpose()?
        .unwrap_or(MAX_WAV_SAMPLES as usize);
    let mut wav = WavRecording::create(output, limit)?;
    let stop = Arc::new(AtomicBool::new(false));
    let signal_stop = Arc::clone(&stop);
    let _interrupt = Interrupt::new(move || signal_stop.store(true, Ordering::Release))?;
    capture::capture(microphone, &stop, || {}, |pcm| wav.push(pcm))?;
    wav.finish(output)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "validated WAV sample count"
)]
fn output_samples(seconds: f64) -> Result<usize, Error> {
    let samples = (seconds * f64::from(WAV_RATE)).round_ties_even();
    if seconds.is_finite() && seconds >= 0.1 && samples <= f64::from(MAX_WAV_SAMPLES) {
        Ok(samples as usize)
    } else {
        Err(Error::new(
            2,
            "duration must be finite and at least 0.1 seconds, and fit in a 16 kHz mono WAV file",
        ))
    }
}

struct WavRecording {
    writer: WavWriter<BufWriter<File>>,
    path: TempPath,
    remaining: usize,
}

impl WavRecording {
    fn create(output: &Path, limit: usize) -> Result<Self, Error> {
        let parent = output.parent().filter(|path| !path.as_os_str().is_empty());
        let (file, path) = NamedTempFile::new_in(parent.unwrap_or(Path::new(".")))
            .map_err(|err| Error::context("could not create temporary WAV file", err))?
            .into_parts();
        let writer = WavWriter::new(
            BufWriter::new(file),
            WavSpec {
                channels: 1,
                sample_rate: WAV_RATE,
                bits_per_sample: 16,
                sample_format: SampleFormat::Int,
            },
        )
        .map_err(|err| Error::context("could not write WAV header", err))?;
        Ok(Self {
            writer,
            path,
            remaining: limit,
        })
    }

    fn push(&mut self, pcm: &[i16]) -> Result<ControlFlow<()>, Error> {
        let count = pcm.len().min(self.remaining);
        for &sample in &pcm[..count] {
            self.writer
                .write_sample(sample)
                .map_err(|err| Error::context("could not write WAV samples", err))?;
        }
        self.remaining -= count;
        Ok(if self.remaining == 0 {
            Break(())
        } else {
            Continue(())
        })
    }

    fn finish(self, output: &Path) -> Result<(), Error> {
        if self.writer.len() == 0 {
            return Err(Error::new(1, "recording captured no audio samples"));
        }
        self.writer
            .finalize()
            .map_err(|err| Error::context("could not finalize WAV file", err))?;
        self.path
            .persist(output)
            .map_err(|err| Error::context("could not save WAV file", err))
    }
}

pub(crate) struct Interrupt {
    handle: Handle,
    listener: Option<JoinHandle<()>>,
}

impl Interrupt {
    pub(crate) fn new(on_interrupt: impl FnOnce() + Send + 'static) -> Result<Self, Error> {
        let mut signals = Signals::new([SIGINT])
            .map_err(|err| Error::context("could not listen for Ctrl-C", err))?;
        let handle = signals.handle();
        let listener = thread::Builder::new()
            .spawn(move || {
                if signals.forever().next().is_some() {
                    on_interrupt();
                }
            })
            .map_err(|err| Error::context("could not start Ctrl-C listener", err))?;
        Ok(Self {
            handle,
            listener: Some(listener),
        })
    }
}

impl Drop for Interrupt {
    fn drop(&mut self) {
        self.handle.close();
        if let Some(listener) = self.listener.take() {
            let _ = listener.join();
        }
    }
}

pub(crate) fn read_utterances(
    stop: &AtomicBool,
    on_ready: impl FnOnce(),
    tx: &Sender<Vec<f32>>,
) -> Result<(), Error> {
    let mut vad = Vad::new_with_rate_and_mode(SampleRate::Rate16kHz, VadMode::Aggressive);
    let mut utterances = Utterances::default();
    let mut frame = [0; FRAME_SIZE];
    let mut pending = 0;
    capture::capture(None, stop, on_ready, |mut pcm| {
        while !pcm.is_empty() {
            let count = pcm.len().min(FRAME_SIZE - pending);
            frame[pending..pending + count].copy_from_slice(&pcm[..count]);
            pending += count;
            pcm = &pcm[count..];
            if pending == FRAME_SIZE {
                pending = 0;
                let speech = vad.is_voice_segment(&frame).map_err(|()| {
                    Error::new(1, "voice activity detection rejected a microphone frame")
                })?;
                if let Some(pcm) = utterances.push(&frame, speech)
                    && tx.send(pcm).is_err()
                {
                    return Ok(Break(()));
                }
            }
        }
        Ok(Continue(()))
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{MAX_WAV_SAMPLES, WavRecording, output_samples};

    #[test]
    fn wav_stops_at_requested_sample_count() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("speech.wav");
        let pcm: Vec<i16> = (-800..900).collect();
        let mut recording = WavRecording::create(&path, output_samples(0.1).unwrap()).unwrap();
        assert!(recording.push(&pcm[..777]).unwrap().is_continue());
        assert!(recording.push(&pcm[777..]).unwrap().is_break());
        recording.finish(&path).unwrap();

        let mut wav = hound::WavReader::open(path).unwrap();
        assert_eq!(
            wav.spec(),
            hound::WavSpec {
                channels: 1,
                sample_rate: 16_000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            }
        );
        assert_eq!(
            wav.samples::<i16>().collect::<Result<Vec<_>, _>>().unwrap(),
            pcm[..1600]
        );
    }

    #[test]
    fn unfinished_or_empty_recording_preserves_destination() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("speech.wav");
        fs::write(&path, b"previous recording").unwrap();
        let mut recording = WavRecording::create(&path, 1600).unwrap();
        assert!(recording.push(&[42]).unwrap().is_continue());
        drop(recording);
        assert_eq!(fs::read(&path).unwrap(), b"previous recording");
        let empty = WavRecording::create(&path, 1600).unwrap();
        assert_eq!(empty.finish(&path).unwrap_err().exit_code(), 1);
        assert_eq!(fs::read(&path).unwrap(), b"previous recording");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn duration_rounds_ties_to_even_and_accepts_riff_limit() {
        assert_eq!(output_samples(27.0 / 256.0).unwrap(), 1688);
        assert_eq!(output_samples(29.0 / 256.0).unwrap(), 1812);
        assert_eq!(
            output_samples(f64::from(MAX_WAV_SAMPLES) / 16_000.0).unwrap(),
            MAX_WAV_SAMPLES as usize
        );
        assert_eq!(
            output_samples(f64::from(MAX_WAV_SAMPLES + 1) / 16_000.0)
                .unwrap_err()
                .exit_code(),
            2
        );
    }
}
