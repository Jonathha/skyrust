//! Áudio em Rust via JNI: captura do microfone (16 kHz) e reprodução da
//! voz da IA (24 kHz), com nível real para animar o orbe.

use crate::jni_util::*;
use crate::state::lock_state;
use jni::objects::JValue;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use tokio::sync::{mpsc::Sender, oneshot};

pub const FRAME_MS: usize = 40;
const FRAME_BYTES: usize = 16_000 * 2 * FRAME_MS / 1000;

pub enum Playback {
    /// Áudio com a geração da fala; geração velha é descartada.
    Audio(Vec<u8>, u64),
    /// Interrompe e passa a aceitar só a geração indicada.
    Flush(u64),
}

fn rms(pcm: &[u8]) -> f32 {
    if pcm.len() < 2 {
        return 0.0;
    }
    let mut sum = 0f64;
    let mut count = 0usize;
    for pair in pcm.chunks_exact(2) {
        let sample = i16::from_le_bytes([pair[0], pair[1]]) as f64 / 32768.0;
        sum += sample * sample;
        count += 1;
    }
    (sum / count.max(1) as f64).sqrt() as f32
}

fn rms_level(pcm: &[u8]) -> f32 {
    (rms(pcm) * 3.2).clamp(0.0, 1.0)
}

/// Só em aparelhos sem controle de ganho ativo na sessão de gravação.
struct MicGain {
    floor: f32,
    gain: f32,
}

impl MicGain {
    fn apply(&mut self, pcm: &mut [u8]) {
        let level = rms(pcm);
        // Um bloco zerado pelo Android não mede o ruído do ambiente.
        if level > 0.0 {
            self.floor = level.min(self.floor + (level - self.floor) * 0.01);
        }
        // Sem ganho no silêncio. Para a fala baixa, alvo de -20 dBFS e até +12 dB.
        let target = if level > (self.floor * 2.0).max(0.001) {
            (0.1 / level).clamp(1.0, 4.0)
        } else {
            1.0
        };
        let peak = pcm.chunks_exact(2)
            .map(|p| i16::from_le_bytes([p[0], p[1]]).unsigned_abs())
            .max().unwrap_or(0);
        // Limite a rampa inteira pelo pico do bloco, sem saturar as amostras.
        let ceiling = (i16::MAX as f32 / peak.max(1) as f32).max(1.0);
        let start = self.gain.min(ceiling);
        self.gain = (start + (target - start) * 0.5).min(ceiling);
        let step = (self.gain - start) / (pcm.len() / 2).max(1) as f32;
        for (i, pair) in pcm.chunks_exact_mut(2).enumerate() {
            let sample = i16::from_le_bytes([pair[0], pair[1]]) as f32;
            let scaled = (sample * (start + step * (i + 1) as f32)).round() as i16;
            pair.copy_from_slice(&scaled.to_le_bytes());
        }
    }
}

/// Thread de captura: envia blocos de PCM16 mono a 16 kHz.
pub fn spawn_capture(stop: Arc<AtomicBool>, tx: Sender<Vec<u8>>) -> oneshot::Receiver<&'static str> {
    let (failed, failure) = oneshot::channel();
    std::thread::spawn(move || {
        let result = with_env(|env| {
            // CHANNEL_IN_MONO = 16, ENCODING_PCM_16BIT = 2
            let min_buffer = call_static_int(
                env,
                "android/media/AudioRecord",
                "getMinBufferSize",
                "(III)I",
                &[JValue::Int(16000), JValue::Int(16), JValue::Int(2)],
            )
            .unwrap_or(6400)
            .max(6400);
            // VOICE_COMMUNICATION = 7 (com cancelamento de eco), MIC = 1.
            let mut recorder = None;
            for source in [7, 1] {
                if let Ok(candidate) = new_object(
                    env,
                    "android/media/AudioRecord",
                    "(IIIII)V",
                    &[
                        JValue::Int(source),
                        JValue::Int(16000),
                        JValue::Int(16),
                        JValue::Int(2),
                        JValue::Int(min_buffer * 2),
                    ],
                ) {
                    let state = call_int(env, candidate.as_obj(), "getState", "()I", &[])
                        .unwrap_or(0);
                    if state == 1 {
                        recorder = Some(candidate);
                        break;
                    }
                    let _ = call_void(env, candidate.as_obj(), "release", "()V", &[]);
                }
            }
            let recorder = recorder.ok_or("Microfone não abriu")?;
            // Cancelamento de eco e redução de ruído, se o aparelho tiver.
            let session = call_int(env, recorder.as_obj(), "getAudioSessionId", "()I", &[])
                .unwrap_or(0);
            // Efeitos ficam guardados até o fim da captura; soltar a
            // referência deixava o Android recolher e desligar o efeito.
            let mut effects: Vec<jni::objects::GlobalRef> = Vec::new();
            let mut native_gain = false;
            for class in [
                "android/media/audiofx/AcousticEchoCanceler",
                "android/media/audiofx/NoiseSuppressor",
                "android/media/audiofx/AutomaticGainControl",
            ] {
                let available =
                    call_static_bool(env, class, "isAvailable", "()Z", &[]).unwrap_or(false);
                if available {
                    if let Ok(effect) = call_static_obj(
                        env,
                        class,
                        "create",
                        &format!("(I)L{};", class),
                        &[JValue::Int(session)],
                    ) {
                        if !is_null(effect.as_obj()) {
                            let _ = call_int(
                                env,
                                effect.as_obj(),
                                "setEnabled",
                                "(Z)I",
                                &[JValue::Bool(true.into())],
                            );
                            if class.ends_with("/AutomaticGainControl") {
                                native_gain = call_bool(env, effect.as_obj(), "getEnabled", "()Z", &[])
                                    .unwrap_or(false);
                            }
                            effects.push(effect);
                        }
                    }
                }
            }

            // Libere o gravador e os efeitos também se o início da captura falhar.
            let result = record(env, recorder.as_obj(), &stop, &tx, native_gain);
            let _ = call_void(env, recorder.as_obj(), "stop", "()V", &[]);
            let _ = call_void(env, recorder.as_obj(), "release", "()V", &[]);
            for effect in &effects {
                let _ = call_void(env, effect.as_obj(), "release", "()V", &[]);
            }
            result
        });
        if let Err(message) = result.unwrap_or(Err("Não consegui acessar o microfone")) {
            let _ = failed.send(message);
        }
    });
    failure
}

fn record(
    env: &mut jni::JNIEnv,
    recorder: &jni::objects::JObject,
    stop: &AtomicBool,
    tx: &Sender<Vec<u8>>,
    native_gain: bool,
) -> Result<(), &'static str> {
    // AudioRecord.startRecording pode retornar sem entrar em RECORDSTATE_RECORDING.
    if call_void(env, recorder, "startRecording", "()V", &[]).is_err()
        || call_int(env, recorder, "getRecordingState", "()I", &[]) != Ok(3)
    {
        return Err("Não consegui iniciar a gravação do microfone");
    }
    let mut gain = MicGain { floor: 1.0, gain: 1.0 };
    let chunk = FRAME_BYTES;
    let buffer = env.new_byte_array(chunk as i32).map_err(|_| {
        let _ = env.exception_clear();
        "Não consegui preparar a captura de áudio"
    })?;
    let mut read_errors = 0u32;
    while !stop.load(Ordering::Relaxed) {
        let read = call_int(
            env,
            recorder,
            "read",
            "([BII)I",
            &[
                JValue::Object(&buffer),
                JValue::Int(0),
                JValue::Int(chunk as i32),
            ],
        )
        .unwrap_or(-1);
        if read <= 0 {
            read_errors += 1;
            if read_errors > 50 {
                return Err("Microfone parou de responder");
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
            continue;
        }
        read_errors = 0;
        let mut bytes = env.convert_byte_array(&buffer).map_err(|_| {
            let _ = env.exception_clear();
            "Não consegui ler o áudio do microfone"
        })?;
        bytes.truncate(read as usize);
        if !native_gain {
            gain.apply(&mut bytes);
        }
        let level = rms_level(&bytes);
        {
            let mut state = lock_state();
            state.mic_level = state.mic_level.max(level);
        }
        // Fila cheia (rede lenta): descarta o bloco em vez de
        // acumular áudio sem fim na memória.
        match tx.try_send(bytes) {
            Ok(()) => {}
            Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {}
            Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => break,
        }
    }
    Ok(())
}

/// Thread de reprodução: toca a voz da IA e limpa a fila quando interrompida.
pub fn spawn_playback(stop: Arc<AtomicBool>, rx: Receiver<Playback>) {
    std::thread::spawn(move || {
        let _ = with_env(|env| {
            // STREAM_MUSIC = 3, CHANNEL_OUT_MONO = 4, PCM16 = 2, MODE_STREAM = 1
            let min_buffer = call_static_int(
                env,
                "android/media/AudioTrack",
                "getMinBufferSize",
                "(III)I",
                &[JValue::Int(24000), JValue::Int(4), JValue::Int(2)],
            )
            .unwrap_or(9600)
            .max(9600);
            let Ok(track) = new_object(
                env,
                "android/media/AudioTrack",
                "(IIIIII)V",
                &[
                    JValue::Int(3),
                    JValue::Int(24000),
                    JValue::Int(4),
                    JValue::Int(2),
                    JValue::Int(min_buffer * 2),
                    JValue::Int(1),
                ],
            ) else {
                return;
            };
            let _ = call_void(env, track.as_obj(), "play", "()V", &[]);
            let mut current_generation: u64 = 0;
            while !stop.load(Ordering::Relaxed) {
                match rx.recv_timeout(std::time::Duration::from_millis(120)) {
                    Ok(Playback::Audio(bytes, generation)) => {
                        if generation != current_generation {
                            continue;
                        }
                        let level = rms_level(&bytes);
                        {
                            let mut state = lock_state();
                            state.out_level = state.out_level.max(level);
                        }
                        // Escrita em pedaços: um bloco gigante bloqueava
                        // a thread e o Parar demorava a fazer efeito.
                        for chunk in bytes.chunks(8192) {
                            if stop.load(Ordering::Relaxed) {
                                break;
                            }
                            if let Ok(array) = env.new_byte_array(chunk.len() as i32) {
                                let signed: Vec<i8> =
                                    chunk.iter().map(|b| *b as i8).collect();
                                if env.set_byte_array_region(&array, 0, &signed).is_ok() {
                                    let _ = call_int(
                                        env,
                                        track.as_obj(),
                                        "write",
                                        "([BII)I",
                                        &[
                                            JValue::Object(&array),
                                            JValue::Int(0),
                                            JValue::Int(chunk.len() as i32),
                                        ],
                                    );
                                }
                                let _ = env.delete_local_ref(array);
                            }
                        }
                    }
                    Ok(Playback::Flush(generation)) => {
                        current_generation = generation;
                        let _ = call_void(env, track.as_obj(), "pause", "()V", &[]);
                        let _ = call_void(env, track.as_obj(), "flush", "()V", &[]);
                        let _ = call_void(env, track.as_obj(), "play", "()V", &[]);
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                }
            }
            let _ = call_void(env, track.as_obj(), "stop", "()V", &[]);
            let _ = call_void(env, track.as_obj(), "release", "()V", &[]);
        });
    });
}
