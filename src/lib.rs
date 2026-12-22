//! SkyRust — agente de voz que controla o celular Android.
//! Toda a lógica vive em Rust; a única casca Java é a que o Android exige
//! para o microfone em primeiro plano e os ouvintes do Shizuku.
//! O controle do celular é via Shizuku, sem acessibilidade.

pub mod gemini;
pub mod state;
pub mod tools;
pub mod ui;

#[cfg(target_os = "android")]
mod android_app;
#[cfg(target_os = "android")]
mod audio;
#[cfg(target_os = "android")]
mod control;
#[cfg(target_os = "android")]
mod jni_util;
#[cfg(target_os = "android")]
mod platform;
#[cfg(target_os = "android")]
mod session;
#[cfg(any(test, target_os = "android"))]
mod task;
