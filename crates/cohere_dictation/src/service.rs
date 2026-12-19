//! Groups 16 kHz audio frames into utterances.

use std::collections::VecDeque;

pub(crate) const SAMPLE_RATE: usize = 16_000;
pub(crate) const FRAME_MS: usize = 30;
pub(crate) const FRAME_SIZE: usize = SAMPLE_RATE * FRAME_MS / 1_000;
const PREROLL_FRAMES: usize = 10;
const SILENCE_FRAMES: usize = 20;
const MAX_FRAMES: usize = 1_000;

type Frame = [i16; FRAME_SIZE];

#[derive(Default)]
pub(crate) struct Utterances {
    preroll: VecDeque<Frame>,
    pcm: Vec<f32>,
    silence: usize,
}

impl Utterances {
    pub(crate) fn push(&mut self, frame: &Frame, speech: bool) -> Option<Vec<f32>> {
        if self.pcm.is_empty() {
            if !speech {
                if self.preroll.len() == PREROLL_FRAMES - 1 {
                    self.preroll.pop_front();
                }
                self.preroll.push_back(*frame);
                return None;
            }
            for earlier in self.preroll.drain(..) {
                append_pcm(&mut self.pcm, &earlier);
            }
        }

        append_pcm(&mut self.pcm, frame);
        self.silence = if speech { 0 } else { self.silence + 1 };
        if self.silence == SILENCE_FRAMES || self.pcm.len() == MAX_FRAMES * FRAME_SIZE {
            self.silence = 0;
            Some(std::mem::take(&mut self.pcm))
        } else {
            None
        }
    }
}

fn append_pcm(pcm: &mut Vec<f32>, frame: &Frame) {
    pcm.extend(frame.iter().map(|&sample| f32::from(sample) / 32_768.0));
}

#[cfg(test)]
mod tests {
    use super::{FRAME_SIZE, Utterances};

    #[test]
    fn keeps_nine_frames_before_speech_and_requires_consecutive_silence() {
        let mut utterances = Utterances::default();
        for sample in 0..12 {
            assert!(utterances.push(&[sample; FRAME_SIZE], false).is_none());
        }
        assert!(utterances.push(&[i16::MIN; FRAME_SIZE], true).is_none());
        for _ in 0..19 {
            assert!(utterances.push(&[0; FRAME_SIZE], false).is_none());
        }
        assert!(utterances.push(&[i16::MAX; FRAME_SIZE], true).is_none());
        for _ in 0..19 {
            assert!(utterances.push(&[0; FRAME_SIZE], false).is_none());
        }
        let pcm = utterances.push(&[0; FRAME_SIZE], false).unwrap();
        let starts: Vec<_> = pcm.chunks_exact(FRAME_SIZE).map(|frame| frame[0]).collect();
        let expected: Vec<_> = (3..12)
            .chain([i16::MIN])
            .chain([0; 19])
            .chain([i16::MAX])
            .chain([0; 20])
            .map(|sample| f32::from(sample) / 32_768.0)
            .collect();
        assert_eq!(starts, expected);
    }

    #[test]
    fn splits_continuous_speech_at_thirty_seconds_without_reusing_frames() {
        let mut utterances = Utterances::default();
        for _ in 0..999 {
            assert!(utterances.push(&[1; FRAME_SIZE], true).is_none());
        }
        let first = utterances.push(&[1; FRAME_SIZE], true).unwrap();
        assert_eq!(first.len(), 1_000 * FRAME_SIZE);

        assert!(utterances.push(&[2; FRAME_SIZE], true).is_none());
        for _ in 0..19 {
            assert!(utterances.push(&[0; FRAME_SIZE], false).is_none());
        }
        let next = utterances.push(&[0; FRAME_SIZE], false).unwrap();
        assert_eq!(next.len(), 21 * FRAME_SIZE);
    }
}
