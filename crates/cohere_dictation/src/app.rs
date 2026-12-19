//! Resolve the speech model and transcribe captured utterances.

use std::borrow::Cow;
use std::io;
use std::ops::ControlFlow::{Break, Continue};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;

use transcribe_cpp::{CancelToken, Model, RunOptions, TimestampKind, TranscriptStyle};

use crate::adapter::{Interrupt, default_model, read_utterances};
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
    let stop = Arc::new(AtomicBool::new(false));
    let (signal_stop, signal_cancel) = (Arc::clone(&stop), cancel.clone());
    let _interrupt = Interrupt::new(move || {
        signal_cancel.cancel();
        signal_stop.store(true, Ordering::Release);
    })?;
    let (tx, rx) = mpsc::channel();
    let (ready_tx, ready_rx) = mpsc::sync_channel(1);
    let reader_stop = Arc::clone(&stop);
    let reader = thread::Builder::new()
        .spawn(move || {
            read_utterances(
                &reader_stop,
                move || {
                    let _ = ready_tx.send(());
                },
                &tx,
            )
        })
        .map_err(|err| Error::context("could not start microphone reader", err))?;
    let join = || {
        reader
            .join()
            .map_err(|_| Error::new(1, "microphone reader failed"))?
    };
    if ready_rx.recv().is_err() {
        return join();
    }

    let options = RunOptions {
        language: Some(language),
        transcript_style,
        timestamps: TimestampKind::None,
        ..RunOptions::default()
    };

    on_listen();
    let result = rx.iter().try_for_each(|pcm| {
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

    let consumer_result = match result {
        Break(result) => {
            stop.store(true, Ordering::Release);
            result
        }
        Continue(()) => Ok(()),
    };
    drop(rx);
    consumer_result.and(join())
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
