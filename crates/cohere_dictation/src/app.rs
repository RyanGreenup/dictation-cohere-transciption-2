//! Resolve the speech model and transcribe captured utterances.

use std::borrow::Cow;
use std::io;
use std::ops::ControlFlow::{Break, Continue};
use std::path::Path;
use std::sync::mpsc;
use std::thread;

use transcribe_cpp::{CancelToken, Model, RunOptions, TimestampKind, TranscriptStyle};

use crate::adapter::{Recorder, default_model, read_utterances};
use crate::domain::Error;

/// Listen to the default microphone and emit each non-empty transcript
///
/// Runs until Ctrl-C.
///
/// If `model` is absent, reuse or download the default model from Hugging Face.
///
/// # Errors
///
/// Returns an error if the model, capture stream, recognition, or transcript output fails.
pub fn dictate(
    model: Option<&Path>,
    language: String,
    transcript_style: TranscriptStyle,
    on_listen: impl FnOnce(),
    mut on_text: impl FnMut(&str) -> io::Result<()>,
) -> Result<(), Error> {
    let path = model_path(model)?;
    let mut session = Model::load(&path)
        .and_then(|model| model.session())
        .map_err(|err| Error::context("could not open transcription session", err))?;
    let cancel = CancelToken::new();
    session.set_cancel_token(&cancel);
    let stop = cancel.clone();
    let mut recorder = Recorder::capture(move || stop.cancel())?;
    let audio = recorder
        .child
        .stdout
        .take()
        .ok_or_else(|| Error::new(1, "pw-record did not open an audio pipe"))?;
    let (tx, rx) = mpsc::channel();
    let reader = thread::Builder::new()
        .spawn(move || read_utterances(audio, &tx))
        .map_err(|err| Error::context("could not start microphone reader", err))?;
    let options = RunOptions {
        language: Some(language),
        transcript_style,
        timestamps: TimestampKind::None,
        ..RunOptions::default()
    };

    on_listen();
    let result = rx.into_iter().try_for_each(|pcm| {
        if cancel.is_cancelled() {
            return Break(Ok(()));
        }
        let transcript = match session.run(&pcm, &options) {
            Ok(transcript) => transcript,
            Err(transcribe_cpp::Error::Aborted { .. }) => return Break(Ok(())),
            Err(err) => return Break(Err(Error::context("transcription failed", err))),
        };
        let text = transcript.text.trim();
        if !text.is_empty()
            && let Err(err) = on_text(text)
        {
            return Break(Err(Error::context("could not write transcript", err)));
        }
        Continue(())
    });

    if let Break(result) = result {
        // The reader may still be blocked in the pipe. Close the recorder before joining.
        drop(recorder);
        let _ = reader.join();
        return result;
    }

    reader
        .join()
        .map_err(|_| Error::new(1, "microphone reader failed"))??;
    let status = recorder.wait()?;
    if cancel.is_cancelled() {
        Ok(())
    } else {
        Err(Error::new(
            1,
            format!("microphone capture stopped: {status}"),
        ))
    }
}

fn model_path(model: Option<&Path>) -> Result<Cow<'_, Path>, Error> {
    if let Some(path) = model {
        if !path.is_file() {
            return Err(Error::new(
                2,
                format!("model file not found: {}", path.display()),
            ));
        }
        return Ok(Cow::Borrowed(path));
    }
    default_model().map(Cow::Owned)
}
