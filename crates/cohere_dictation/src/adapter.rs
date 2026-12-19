//! Audio capture and voice activity detection.

mod model;

use std::fmt::Write as _;
use std::io::{ErrorKind, Read};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::Sender;
use std::thread::{self, JoinHandle};

use indexmap::IndexMap;
use rustix::process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal};
use signal_hook::consts::SIGINT;
use signal_hook::iterator::{Handle, Signals};
use webrtc_vad::{SampleRate, Vad, VadMode};

use crate::domain::Error;
use crate::service::{FRAME_MS, FRAME_SIZE, SAMPLE_RATE, Utterances};

pub(crate) use self::model::default_model;

const RECORD_RATE: u32 = 48_000;

/// List microphone names and descriptions.
///
/// Currently only supports PulseAudio.
///
/// # TODO
///
/// In priority order:
///
/// - [ ] Generalize
///   - [ ] Linux
///     - [ ] Pipewiere
///       - Maybe
///         - [ ] Alsa
///         - [ ] Jack
///   - [ ] Mac
///   - [ ] Maybe but not very interested
///     - [ ] Windows
///     
/// # Errors
///
/// Returns an error if `pactl` cannot list sources.
pub fn list_microphones() -> Result<IndexMap<String, String>, Error> {
    let output = Command::new("pactl")
        .args(["list", "sources"])
        .env("LC_ALL", "C")
        .output()
        .map_err(|err| Error::command("pactl", &err))?;
    if !output.status.success() {
        return Err(Error::new(
            failure_code(output.status),
            format!(
                "pactl failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        ));
    }
    Ok(parse_sources(&String::from_utf8_lossy(&output.stdout)))
}

fn parse_sources(list: &str) -> IndexMap<String, String> {
    let mut microphones = IndexMap::new();
    let mut name = None;
    for line in list.lines().map(str::trim_end) {
        if line.starts_with("Source #") {
            name = None;
        } else if let Some(value) = line.strip_prefix("\tName: ") {
            name = Some(value);
        } else if let Some(description) = line.strip_prefix("\tDescription: ")
            && let Some(name) = name.take()
            && !name.ends_with(".monitor")
        {
            microphones.insert(name.to_owned(), description.to_owned());
        }
    }
    microphones
}

/// Record from a named or default microphone until the duration expires or Ctrl-C arrives.
///
/// # Errors
///
/// Returns an error for an invalid duration, an unknown microphone, or a failed recording.
pub fn record(output: &Path, microphone: Option<&str>, duration: Option<f64>) -> Result<(), Error> {
    let sample_count = duration.map(recording_samples).transpose()?;
    let mut command = Command::new("pw-record");
    if let Some(name) = microphone {
        let sources = list_microphones()?;
        if !sources.contains_key(name) {
            let mut message = String::from("unknown microphone. Available:");
            for source in sources.keys() {
                let _ = write!(message, "\n  {source}");
            }
            return Err(Error::new(2, message));
        }
        command.arg("--target").arg(name);
    }
    if let Some(samples) = sample_count {
        command.args([
            "--rate",
            &RECORD_RATE.to_string(),
            "--sample-count",
            &samples,
        ]);
    }
    command.arg("--").arg(output).stderr(Stdio::piped());

    let mut recorder = Recorder::start(&mut command, || {})?;
    let mut stderr = Vec::new();
    if let Some(mut pipe) = recorder.child.stderr.take() {
        pipe.read_to_end(&mut stderr)
            .map_err(|err| Error::context("could not read pw-record errors", err))?;
    }
    let status = recorder.wait()?;
    // PipeWire 1.6.9 can exit with status 1 after a normal stop.
    if output
        .metadata()
        .is_ok_and(|file| file.is_file() && file.len() > 0)
    {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&stderr);
    let detail = stderr.trim();
    let message = if detail.is_empty() {
        format!("recording failed: {status}")
    } else {
        format!("recording failed: {detail}")
    };
    Err(Error::new(failure_code(status), message))
}

fn recording_samples(seconds: f64) -> Result<String, Error> {
    let samples = seconds * f64::from(RECORD_RATE);
    if seconds >= 0.1 && samples < 2_f64.powi(64) {
        Ok(format!("{:.0}", samples.round_ties_even()))
    } else {
        Err(Error::new(
            2,
            "duration must be finite and at least 0.1 seconds, and fit in a 48 kHz sample count",
        ))
    }
}

fn failure_code(status: ExitStatus) -> u8 {
    status
        .code()
        .and_then(|code| u8::try_from(code).ok())
        .filter(|&code| code != 0)
        .unwrap_or(1)
}

pub(crate) struct Recorder {
    pub(crate) child: Child,
    signal_handle: Handle,
    signal_thread: Option<JoinHandle<()>>,
}

impl Recorder {
    fn start(
        command: &mut Command,
        on_interrupt: impl FnOnce() + Send + 'static,
    ) -> Result<Self, Error> {
        let mut signals = Signals::new([SIGINT])
            .map_err(|err| Error::context("could not listen for Ctrl-C", err))?;
        // Only the parent handles terminal Ctrl-C. Forward it once to finish the recording.
        let child = command
            .process_group(0)
            .spawn()
            .map_err(|err| Error::command("pw-record", &err))?;
        let mut recorder = Self {
            child,
            signal_handle: signals.handle(),
            signal_thread: None,
        };
        let pidfd = pidfd_open(Pid::from_child(&recorder.child), PidfdFlags::empty())
            .map_err(|err| Error::context("could not track pw-record", err))?;
        recorder.signal_thread = Some(
            thread::Builder::new()
                .spawn(move || {
                    if signals.forever().next().is_some() {
                        on_interrupt();
                        let _ = pidfd_send_signal(&pidfd, Signal::INT);
                    }
                })
                .map_err(|err| Error::context("could not start Ctrl-C listener", err))?,
        );
        Ok(recorder)
    }

    pub(crate) fn capture(on_interrupt: impl FnOnce() + Send + 'static) -> Result<Self, Error> {
        Self::start(
            Command::new("pw-record")
                .args([
                    "--raw",
                    "--format",
                    "s16",
                    "--channels",
                    "1",
                    "--channel-map",
                    "mono",
                    "--rate",
                    &SAMPLE_RATE.to_string(),
                    "--latency",
                    &format!("{FRAME_MS}ms"),
                    "-",
                ])
                .stdout(Stdio::piped()),
            on_interrupt,
        )
    }

    pub(crate) fn wait(&mut self) -> Result<ExitStatus, Error> {
        self.child
            .wait()
            .map_err(|err| Error::context("could not wait for pw-record", err))
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.signal_handle.close();
        if let Some(thread) = self.signal_thread.take() {
            let _ = thread.join();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(crate) fn read_utterances(mut audio: impl Read, tx: &Sender<Vec<f32>>) -> Result<(), Error> {
    let mut vad = Vad::new_with_rate_and_mode(SampleRate::Rate16kHz, VadMode::Aggressive);
    let mut utterances = Utterances::default();
    let mut bytes = [0; FRAME_SIZE * size_of::<i16>()];
    let mut frame = [0; FRAME_SIZE];
    loop {
        match audio.read_exact(&mut bytes) {
            Ok(()) => {}
            Err(err) if err.kind() == ErrorKind::UnexpectedEof => return Ok(()),
            Err(err) => return Err(Error::context("could not read microphone audio", err)),
        }
        for (sample, bytes) in frame.iter_mut().zip(bytes.as_chunks::<2>().0) {
            *sample = i16::from_ne_bytes(*bytes);
        }
        let speech = vad
            .is_voice_segment(&frame)
            .map_err(|()| Error::new(1, "voice activity detection rejected a microphone frame"))?;
        if let Some(pcm) = utterances.push(&frame, speech)
            && tx.send(pcm).is_err()
        {
            return Ok(());
        }
    }
}
