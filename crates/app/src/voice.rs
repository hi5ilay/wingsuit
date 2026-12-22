//! Listening and speaking, all on this PC.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc as std_mpsc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use sherpa_onnx::{
    GenerationConfig, LinearResampler, OfflineRecognizer, OfflineRecognizerConfig, OfflineTts, OfflineTtsConfig, VadModelConfig,
    VoiceActivityDetector,
};
use tokio::sync::mpsc;
use wingsuit_core::download::Package;

const RATE: i32 = 16_000;
const VAD_WINDOW: usize = 512;
const PAUSE_THAT_ENDS_SPEECH: f32 = 0.7;
const LONGEST_SPEECH: f32 = 30.0;
const NOBODY_SPOKE: Duration = Duration::from_secs(8);
const THREADS: i32 = 4;

pub const LISTENING: &[Package] = &[
    Package {
        label: "Listening",
        url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/sherpa-onnx-moonshine-base-en-quantized-2026-02-27.tar.bz2",
        bytes: 111_266_225,
        sha256: "43232c1d13013d37317163baec3135bd771a186a4356f28c889bab453bb0e891",
        installs: "sherpa-onnx-moonshine-base-en-quantized-2026-02-27",
    },
    Package {
        label: "Speech detection",
        url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx",
        bytes: 643_854,
        sha256: "9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6",
        installs: "silero_vad.onnx",
    },
];
pub const SPEAKING: &[Package] = &[Package {
    label: "Natural voice",
    url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/tts-models/sherpa-onnx-supertonic-tts-int8-2026-03-06.tar.bz2",
    bytes: 84_692_981,
    sha256: "8c74359f63edd5045d47747f65331f0f6dbcbc91d7e898dd756d631295fe3259",
    installs: "sherpa-onnx-supertonic-tts-int8-2026-03-06",
}];

pub fn has(packages: &[Package], dir: &Path) -> bool {
    packages.iter().all(|p| p.is_installed(dir))
}

pub enum Heard {
    Level(f32),
    Words(String),
    Nothing,
    Failed(String),
}

struct Listen {
    stop: Arc<AtomicBool>,
    events: mpsc::UnboundedSender<Heard>,
}

pub struct Voice {
    dir: PathBuf,
    listen: std_mpsc::Sender<Listen>,
    speak: std_mpsc::Sender<(u64, String)>,
    /// Raised to silence anything older.
    utterance: Arc<AtomicU64>,
}

impl Voice {
    pub fn start(dir: PathBuf) -> Result<Self> {
        let (listen, listen_inbox) = std_mpsc::channel::<Listen>();
        let (speak, speak_inbox) = std_mpsc::channel::<(u64, String)>();
        let utterance = Arc::new(AtomicU64::new(0));
        let ears_dir = dir.clone();
        std::thread::Builder::new().name("wingsuit-ears".into()).spawn(move || {
            let mut ears: Option<Ears> = None;
            for request in listen_inbox {
                let outcome = match &ears {
                    Some(ears) => ears.hear(&request),
                    None => Ears::load(&ears_dir).and_then(|loaded| ears.insert(loaded).hear(&request)),
                };
                let last = match outcome {
                    Ok(words) if words.is_empty() => Heard::Nothing,
                    Ok(words) => Heard::Words(words),
                    Err(error) => Heard::Failed(format!("{error:#}")),
                };
                let _ = request.events.send(last);
            }
        })?;
        let (mouth_dir, latest) = (dir.clone(), utterance.clone());
        std::thread::Builder::new().name("wingsuit-mouth".into()).spawn(move || {
            let mut natural: Option<OfflineTts> = None;
            for (id, text) in speak_inbox {
                if natural.is_none() && has(SPEAKING, &mouth_dir) {
                    natural = natural_voice(&mouth_dir);
                }
                // Speech is a bonus: the reply is already on screen if this fails.
                if let Err(error) = say(&text, natural.as_ref(), || latest.load(Ordering::Relaxed) != id) {
                    eprintln!("speech failed: {error:#}");
                }
            }
        })?;
        Ok(Self { dir, listen, speak, utterance })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Hear one sentence. Set the returned flag to finish early.
    pub fn listen(&self) -> (Arc<AtomicBool>, mpsc::UnboundedReceiver<Heard>) {
        self.hush();
        let stop = Arc::new(AtomicBool::new(false));
        let (events, inbox) = mpsc::unbounded_channel();
        let _ = self.listen.send(Listen { stop: stop.clone(), events });
        (stop, inbox)
    }

    pub fn say(&self, text: &str) {
        let id = self.utterance.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = self.speak.send((id, text.to_owned()));
    }

    pub fn hush(&self) {
        self.utterance.fetch_add(1, Ordering::Relaxed);
    }
}

struct Ears {
    recognizer: OfflineRecognizer,
    detector: VoiceActivityDetector,
}

fn file_in(dir: &Path, part: &str) -> Result<String> {
    let found = std::fs::read_dir(dir)?.filter_map(Result::ok).map(|e| e.path())
        .find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().contains(part)));
    Ok(found.with_context(|| format!("the voice download is missing its {part} file"))?.to_string_lossy().into_owned())
}

impl Ears {
    fn load(dir: &Path) -> Result<Self> {
        if !has(LISTENING, dir) {
            bail!("Listening is not set up yet. Turn it on in Settings.");
        }
        let model = dir.join(LISTENING[0].installs);
        let mut config = OfflineRecognizerConfig::default();
        config.model_config.moonshine.encoder = Some(file_in(&model, "encoder")?);
        config.model_config.moonshine.merged_decoder = Some(file_in(&model, "decoder")?);
        config.model_config.tokens = Some(file_in(&model, "tokens")?);
        config.model_config.num_threads = THREADS;
        let recognizer = OfflineRecognizer::create(&config).context("The listening model would not load")?;

        let mut vad = VadModelConfig { sample_rate: RATE, num_threads: 1, ..Default::default() };
        vad.silero_vad.model = Some(dir.join(LISTENING[1].installs).to_string_lossy().into_owned());
        vad.silero_vad.threshold = 0.5;
        vad.silero_vad.min_silence_duration = PAUSE_THAT_ENDS_SPEECH;
        vad.silero_vad.min_speech_duration = 0.25;
        vad.silero_vad.max_speech_duration = LONGEST_SPEECH;
        vad.silero_vad.window_size = VAD_WINDOW as i32;
        let detector = VoiceActivityDetector::create(&vad, LONGEST_SPEECH * 2.0).context("Speech detection would not load")?;
        Ok(Self { recognizer, detector })
    }

    fn hear(&self, request: &Listen) -> Result<String> {
        let (_microphone, audio, rate) = open_microphone()?;
        let resampler = LinearResampler::create(rate, RATE).context("This microphone's sample rate is not supported")?;
        self.detector.reset();
        let started = Instant::now();
        let mut pending: Vec<f32> = Vec::new();
        loop {
            let chunk = audio.recv_timeout(Duration::from_secs(3)).context("The microphone stopped sending sound")?;
            let _ = request.events.send(Heard::Level(loudness(&chunk)));
            pending.extend(resampler.resample(&chunk, false));
            while pending.len() >= VAD_WINDOW {
                let window: Vec<f32> = pending.drain(..VAD_WINDOW).collect();
                self.detector.accept_waveform(&window);
            }
            let asked_to_stop = request.stop.load(Ordering::Relaxed);
            if asked_to_stop {
                self.detector.flush();
            }
            if let Some(speech) = self.detector.front() {
                let words = self.transcribe(speech.samples());
                self.detector.clear();
                return Ok(words);
            }
            if asked_to_stop || (started.elapsed() > NOBODY_SPOKE && !self.detector.detected()) {
                return Ok(String::new());
            }
        }
    }

    fn transcribe(&self, samples: &[f32]) -> String {
        let stream = self.recognizer.create_stream();
        stream.accept_waveform(RATE, samples);
        self.recognizer.decode(&stream);
        stream.get_result().map(|r| r.text.trim().to_owned()).unwrap_or_default()
    }
}

/// 0 for silence, near 1 for a raised voice.
fn loudness(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let power = samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32;
    (power.sqrt() * 8.0).min(1.0)
}

type Microphone = (cpal::Stream, std_mpsc::Receiver<Vec<f32>>, i32);

/// The microphone is open only while the returned stream lives.
fn open_microphone() -> Result<Microphone> {
    let device = cpal::default_host().default_input_device().context("No microphone was found")?;
    let supported = device.default_input_config().context("Could not open the microphone. Check Windows microphone privacy settings")?;
    let (sound, inbox) = std_mpsc::channel();
    let channels = usize::from(supported.channels());
    let config = supported.config();
    let rate = supported.sample_rate() as i32;
    macro_rules! record {
        ($sample:ty, $scale:expr) => {
            device.build_input_stream(
                config,
                move |data: &[$sample], _: &_| {
                    let mono = data.chunks(channels).map(|f| f.iter().map(|s| *s as f32 / $scale).sum::<f32>() / channels as f32).collect();
                    let _ = sound.send(mono);
                },
                |error| eprintln!("microphone: {error}"),
                None,
            )
        };
    }
    let stream = match supported.sample_format() {
        cpal::SampleFormat::F32 => record!(f32, 1.0f32),
        cpal::SampleFormat::I16 => record!(i16, f32::from(i16::MAX)),
        cpal::SampleFormat::I32 => record!(i32, i32::MAX as f32),
        other => bail!("This microphone's format ({other}) is not supported"),
    }.context("Could not open the microphone. Check Windows microphone privacy settings")?;
    stream.play()?;
    Ok((stream, inbox, rate))
}

fn natural_voice(dir: &Path) -> Option<OfflineTts> {
    let model = dir.join(SPEAKING[0].installs);
    let mut config = OfflineTtsConfig::default();
    let files = &mut config.model.supertonic;
    files.duration_predictor = Some(file_in(&model, "duration_predictor").ok()?);
    files.text_encoder = Some(file_in(&model, "text_encoder").ok()?);
    files.vector_estimator = Some(file_in(&model, "vector_estimator").ok()?);
    files.vocoder = Some(file_in(&model, "vocoder").ok()?);
    files.tts_json = Some(file_in(&model, "tts.json").ok()?);
    files.unicode_indexer = Some(file_in(&model, "unicode_indexer").ok()?);
    files.voice_style = Some(file_in(&model, "voice").ok()?);
    config.model.num_threads = THREADS;
    OfflineTts::create(&config)
}

fn say(text: &str, natural: Option<&OfflineTts>, cancelled: impl Fn() -> bool) -> Result<()> {
    if cancelled() || text.trim().is_empty() {
        return Ok(());
    }
    let mut output = rodio::DeviceSinkBuilder::open_default_sink().context("No speakers were found")?;
    output.log_on_drop(false);
    let player = rodio::Player::connect_new(output.mixer());
    let english = text.chars().all(|c| (c as u32) < 0x250 || !c.is_alphabetic());
    match natural.filter(|_| english).and_then(|voice| natural_speech(voice, text)) {
        Some(sound) => player.append(sound),
        None => player.append(rodio::Decoder::new(Cursor::new(windows_speech(text)?))?),
    }
    while !player.empty() {
        if cancelled() {
            player.stop();
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    Ok(())
}

fn natural_speech(voice: &OfflineTts, text: &str) -> Option<rodio::buffer::SamplesBuffer> {
    let config = GenerationConfig { speed: 1.1, ..Default::default() };
    let audio = voice.generate_with_config(text, &config, None::<fn(&[f32], f32) -> bool>)?;
    let rate = std::num::NonZero::new(audio.sample_rate() as u32)?;
    Some(rodio::buffer::SamplesBuffer::new(std::num::NonZero::<u16>::MIN, rate, audio.samples().to_vec()))
}

/// The voice that ships with Windows. Works offline with nothing to download.
pub fn windows_speech(text: &str) -> Result<Vec<u8>> {
    use windows::Media::SpeechSynthesis::SpeechSynthesizer;
    use windows::Storage::Streams::DataReader;
    let stream = SpeechSynthesizer::new()?.SynthesizeTextToStreamAsync(&text.into())?.join()?;
    let size = u32::try_from(stream.Size()?)?;
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    reader.LoadAsync(size)?.join()?;
    let mut wav = vec![0; size as usize];
    reader.ReadBytes(&mut wav)?;
    Ok(wav)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rodio::Source;

    #[test]
    fn the_built_in_voice_makes_real_sound() {
        let wav = windows_speech("Your music is playing.").unwrap();
        let sound = rodio::Decoder::new(Cursor::new(wav)).unwrap();
        assert!(sound.total_duration().unwrap() > Duration::from_millis(500));
        assert!(sound.map(|s| s.abs()).fold(0.0f32, f32::max) > 0.05, "it was silent");
    }

    #[test]
    fn loudness_stays_in_range() {
        assert_eq!(loudness(&[]), 0.0);
        assert_eq!(loudness(&[0.0; 10]), 0.0);
        assert_eq!(loudness(&[1.0; 10]), 1.0);
    }

    #[test]
    fn listening_explains_itself_when_not_installed() {
        let dir = std::env::temp_dir().join("wingsuit-no-voice");
        let error = Ears::load(&dir).err().unwrap();
        assert!(error.to_string().contains("Settings"));
    }
}
