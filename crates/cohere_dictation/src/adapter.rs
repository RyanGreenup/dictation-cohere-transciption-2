//! Audio capture and voice activity detection.

mod model;

use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::{self, ErrorKind, PipeReader, Read};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{ExitStatus, Output};
use std::sync::mpsc::Sender;
use std::thread::{self, JoinHandle};

use duct::{Expression, cmd};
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
/// Currently only supports `PulseAudio`.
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
    let output = cmd("pactl", ["list", "sources"])
        .env("LC_ALL", "C")
        .stdin_null()
        .stdout_capture()
        .stderr_capture()
        .unchecked()
        .run()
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
    let mut args: Vec<OsString> = Vec::new();
    if let Some(name) = microphone {
        let sources = list_microphones()?;
        if !sources.contains_key(name) {
            let mut message = String::from("unknown microphone. Available:");
            for source in sources.keys() {
                let _ = write!(message, "\n  {source}");
            }
            return Err(Error::new(2, message));
        }
        args.extend(["--target".into(), name.into()]);
    }
    if let Some(samples) = sample_count {
        args.extend([
            "--rate".into(),
            RECORD_RATE.to_string().into(),
            "--sample-count".into(),
            samples.into(),
        ]);
    }
    args.extend(["--".into(), output.as_os_str().into()]);

    let recorder = Recorder::start(&cmd("pw-record", args).stderr_capture(), || {})?;
    let result = recorder.wait()?;
    let status = result.status;
    // PipeWire 1.6.9 can exit with status 1 after a normal stop.
    if output
        .metadata()
        .is_ok_and(|file| file.is_file() && file.len() > 0)
    {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&result.stderr);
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
    child: duct::Handle,
    signal_handle: Handle,
    signal_thread: Option<JoinHandle<()>>,
}

impl Recorder {
    fn start(
        command: &Expression,
        on_interrupt: impl FnOnce() + Send + 'static,
    ) -> Result<Self, Error> {
        let mut signals = Signals::new([SIGINT])
            .map_err(|err| Error::context("could not listen for Ctrl-C", err))?;
        // Only the parent handles terminal Ctrl-C. Forward it once to finish the recording.
        let child = command
            .unchecked()
            .before_spawn(|command| {
                command.process_group(0);
                Ok(())
            })
            .start()
            .map_err(|err| Error::command("pw-record", &err))?;
        let mut recorder = Self {
            child,
            signal_handle: signals.handle(),
            signal_thread: None,
        };
        let pid = i32::try_from(recorder.child.pids()[0])
            .ok()
            .and_then(Pid::from_raw)
            .expect("the single child has a positive Linux PID");
        let pidfd = pidfd_open(pid, PidfdFlags::empty())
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

    pub(crate) fn capture(
        on_interrupt: impl FnOnce() + Send + 'static,
    ) -> Result<(Self, PipeReader), Error> {
        let (audio, writer) = io::pipe()
            .map_err(|err| Error::context("could not open microphone audio pipe", err))?;
        let recorder = Self::start(
            &cmd(
                "pw-record",
                [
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
                ],
            )
            .stdout_file(writer),
            on_interrupt,
        )?;
        Ok((recorder, audio))
    }

    pub(crate) fn wait(&self) -> Result<&Output, Error> {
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
