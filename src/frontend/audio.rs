//! Native desktop audio playback.

use super::diagnostics::Section;
use std::collections::VecDeque;
use std::error::Error;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use cpal::{FromSample, Sample, SampleFormat, SampleRate, SizedSample};

use zerogb::{AUDIO_BUFFER_CAPACITY, AUDIO_SAMPLE_RATE, StereoSample};

const PRIME_FRAMES: usize = 1600;

const DEFAULT_VOLUME: u8 = 5;

/// Holds audio frames awaiting playback.
struct PlaybackQueue {
    samples: VecDeque<StereoSample>,

    primed: bool,

    volume: u8,

    muted: bool,

    underruns: u64,

    dropped_frames: u64,
}

impl PlaybackQueue {
    fn new() -> Self {
        Self {
            samples: VecDeque::with_capacity(AUDIO_BUFFER_CAPACITY),

            primed: false,

            volume: DEFAULT_VOLUME,

            muted: false,

            underruns: 0,

            dropped_frames: 0,
        }
    }

    /// Queues frames without allowing unbounded growth.
    fn enqueue(&mut self, samples: &[StereoSample]) {
        for &sample in samples {
            if self.samples.len() == AUDIO_BUFFER_CAPACITY {
                self.samples.pop_front();

                self.dropped_frames += 1;
            }

            self.samples.push_back(sample);
        }
    }

    /// Applies frontend volume and mute settings.
    fn scale(&self, sample: i16) -> i16 {
        if self.muted {
            return 0;
        }

        (i32::from(sample) * i32::from(self.volume) / 100) as i16
    }

    /// Delivers interleaved stereo samples to the device.
    fn render<T>(&mut self, output: &mut [T])
    where
        T: Sample + FromSample<i16>,
    {
        // Silence also handles unused output during
        // startup and buffer underruns.
        output.fill(T::EQUILIBRIUM);

        let requested_frames = output.len() / 2;

        let required_frames = PRIME_FRAMES
            .max(requested_frames)
            .min(AUDIO_BUFFER_CAPACITY);

        if !self.primed {
            if self.samples.len() < required_frames {
                return;
            }

            self.primed = true;
        }

        for frame in output.as_chunks_mut::<2>().0 {
            let Some(sample) = self.samples.pop_front() else {
                self.underruns += 1;

                self.primed = false;

                break;
            };

            frame[0] = T::from_sample(self.scale(sample[0]));

            frame[1] = T::from_sample(self.scale(sample[1]));
        }
    }
}

/// Owns the native audio stream and its shared buffer.
pub(super) struct AudioPlayer {
    _stream: cpal::Stream,

    queue: Arc<Mutex<PlaybackQueue>>,

    failed: Arc<AtomicBool>,
}

impl AudioPlayer {
    /// Opens the default native output device.
    pub(super) fn new() -> Result<Self, Box<dyn Error>> {
        let host = cpal::default_host();

        let device = host
            .default_output_device()
            .ok_or_else(|| io::Error::other("No default audio output device available"))?;

        let supported = device
            .supported_output_configs()?
            .filter(|config| {
                config.channels() == 2
                    && config.min_sample_rate().0 <= AUDIO_SAMPLE_RATE
                    && config.max_sample_rate().0 >= AUDIO_SAMPLE_RATE
                    && matches!(
                        config.sample_format(),
                        SampleFormat::F32 | SampleFormat::I16 | SampleFormat::U16
                    )
            })
            .min_by_key(|config| match config.sample_format() {
                SampleFormat::F32 => 0,
                SampleFormat::I16 => 1,
                SampleFormat::U16 => 2,
                _ => 3,
            })
            .ok_or_else(|| io::Error::other("Device does not support 48 kHz stereo output"))?
            .with_sample_rate(SampleRate(AUDIO_SAMPLE_RATE));

        let sample_format = supported.sample_format();

        let config = supported.config();

        let queue = Arc::new(Mutex::new(PlaybackQueue::new()));

        let failed = Arc::new(AtomicBool::new(false));

        let stream = match sample_format {
            SampleFormat::F32 => Self::build_stream::<f32>(&device, &config, &queue, &failed)?,

            SampleFormat::I16 => Self::build_stream::<i16>(&device, &config, &queue, &failed)?,

            SampleFormat::U16 => Self::build_stream::<u16>(&device, &config, &queue, &failed)?,

            _ => {
                return Err(io::Error::other("Unsupported output sample format").into());
            }
        };

        stream.play()?;

        let device_name = device
            .name()
            .unwrap_or_else(|_| String::from("Default audio device"));

        println!("Audio Device:  {device_name}");

        println!(
            "Audio Output:  {} Hz, stereo, {:?}",
            AUDIO_SAMPLE_RATE, sample_format,
        );

        println!("Audio Status:  Enabled");

        Ok(Self {
            _stream: stream,
            queue,
            failed,
        })
    }

    /// Creates a typed audio device callback.
    fn build_stream<T>(
        device: &cpal::Device,
        config: &cpal::StreamConfig,
        queue: &Arc<Mutex<PlaybackQueue>>,
        failed: &Arc<AtomicBool>,
    ) -> Result<cpal::Stream, cpal::BuildStreamError>
    where
        T: SizedSample + FromSample<i16>,
    {
        let queue = Arc::clone(queue);

        let failed = Arc::clone(failed);

        device.build_output_stream(
            config,
            move |output: &mut [T], _| {
                // Never wait for the emulation thread
                // inside the audio callback.
                if let Ok(mut queue) = queue.try_lock() {
                    queue.render(output);
                } else {
                    output.fill(T::EQUILIBRIUM);
                }
            },
            move |error| {
                eprintln!("Audio stream error: {error}");

                failed.store(true, Ordering::Relaxed);
            },
            None,
        )
    }

    /// Adds newly generated emulator audio.
    pub(super) fn enqueue(&self, samples: &[StereoSample]) {
        if let Ok(mut queue) = self.queue.lock() {
            queue.enqueue(samples);
        }
    }

    /// Returns whether the audio stream has failed.
    pub(super) fn has_failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    /// Toggles frontend mute.
    pub(super) fn toggle_mute(&self) {
        if let Ok(mut queue) = self.queue.lock() {
            queue.muted = !queue.muted;

            println!("Audio Muted:   {}", queue.muted,);
        }
    }

    /// Adjusts frontend volume in percentage points.
    pub(super) fn adjust_volume(&self, amount: i16) {
        if let Ok(mut queue) = self.queue.lock() {
            queue.volume = (i16::from(queue.volume) + amount).clamp(0, 100) as u8;

            println!("Audio Volume:  {}%", queue.volume,);
        }
    }

    /// Collects playback diagnostics without waiting
    /// for the audio callback to release the queue.
    pub(super) fn diagnostics(&self) -> Section {
        let mut section = Section::new("Audio");

        section.row("Sample Rate", format!("{} Hz", AUDIO_SAMPLE_RATE));
        section.row("Stream Failed", self.has_failed());

        let fields = match self.queue.try_lock() {
            Ok(queue) => (
                queue.samples.len(),
                queue.primed,
                queue.underruns,
                queue.dropped_frames,
                queue.volume,
                queue.muted,
            ),

            Err(error) => {
                section.row("Queue Status", error.to_string());

                return section;
            }
        };

        let (queued, primed, underruns, dropped, volume, muted) = fields;

        section.row(
            "Queued Frames",
            format!("{queued} / {AUDIO_BUFFER_CAPACITY}"),
        );

        section.row("Primed", primed);
        section.row("Underruns", underruns);
        section.row("Dropped Frames", dropped);
        section.row("Volume", format!("{volume}%"));
        section.row("Muted", muted);

        section
    }

    /// Prints playback queue diagnostics.
    pub(super) fn print_diagnostics(&self) {
        println!("\n{}", self.diagnostics());
    }

    /// Discards queued audio and requires playback to rebuffer.
    pub(super) fn clear_pending(&self) {
        if let Ok(mut queue) = self.queue.lock() {
            queue.samples.clear();

            queue.primed = false;
        }
    }

    /// Applies persistent frontend audio preferences.
    #[cfg(feature = "desktop-ui")]
    pub(super) fn apply_preferences(&self, volume: u8, muted: bool) {
        if let Ok(mut queue) = self.queue.lock() {
            queue.volume = volume.min(100);

            queue.muted = muted;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn waits_for_startup_prebuffer() {
        let mut queue = PlaybackQueue::new();

        queue.volume = 100;

        queue.enqueue(&[[1000, -1000]; PRIME_FRAMES - 1]);

        let mut output = [0i16; 2];

        queue.render(&mut output);

        assert_eq!(output, [0, 0]);

        assert!(!queue.primed);

        assert_eq!(queue.samples.len(), PRIME_FRAMES - 1,);

        queue.enqueue(&[[1000, -1000]]);

        queue.render(&mut output);

        assert_eq!(output, [1000, -1000]);

        assert!(queue.primed);
    }

    #[test]
    fn preserves_stereo_sample_order() {
        let mut queue = PlaybackQueue::new();

        queue.volume = 100;

        queue.primed = true;

        queue.enqueue(&[[100, -100], [200, -200], [300, -300]]);

        let mut output = [0i16; 6];

        queue.render(&mut output);

        assert_eq!(output, [100, -100, 200, -200, 300, -300],);

        assert!(queue.samples.is_empty());
    }

    #[test]
    fn underrun_outputs_silence_and_requires_rebuffering() {
        let mut queue = PlaybackQueue::new();

        queue.volume = 100;

        queue.primed = true;

        queue.enqueue(&[[1000, -1000]]);

        let mut output = [0i16; 4];

        queue.render(&mut output);

        assert_eq!(output, [1000, -1000, 0, 0],);

        assert_eq!(queue.underruns, 1);

        assert!(!queue.primed);

        // Playback must wait for the queue to refill.
        queue.enqueue(&[[2000, -2000]; PRIME_FRAMES - 1]);

        queue.render(&mut output);

        assert_eq!(output, [0; 4]);

        assert!(!queue.primed);
    }

    #[test]
    fn playback_queue_discards_oldest_frames() {
        let mut queue = PlaybackQueue::new();

        for index in 0..=AUDIO_BUFFER_CAPACITY {
            queue.enqueue(&[[index as i16, 0]]);
        }

        assert_eq!(queue.samples.len(), AUDIO_BUFFER_CAPACITY,);

        assert_eq!(queue.dropped_frames, 1);

        assert_eq!(queue.samples.front().copied(), Some([1, 0]),);
    }

    #[test]
    fn mute_preserves_audio_consumption() {
        let mut queue = PlaybackQueue::new();

        queue.volume = 100;

        queue.muted = true;

        queue.primed = true;

        queue.enqueue(&[[1000, -1000], [2000, -2000]]);

        let mut output = [0i16; 2];

        queue.render(&mut output);

        assert_eq!(output, [0, 0]);

        assert_eq!(queue.samples.len(), 1);

        queue.muted = false;

        queue.render(&mut output);

        assert_eq!(output, [2000, -2000]);

        assert!(queue.samples.is_empty());
    }

    #[test]
    fn applies_volume_and_unsigned_audio_silence() {
        let mut queue = PlaybackQueue::new();

        queue.volume = 50;

        assert_eq!(queue.scale(10000), 5000);

        assert_eq!(queue.scale(-10000), -5000);

        // Unsigned PCM silence is the midpoint
        // of the sample range, not numeric zero.
        let mut output = [0u16; 2];

        queue.render(&mut output);

        assert_eq!(output, [32768, 32768]);
    }
}
