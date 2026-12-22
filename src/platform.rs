//! Serviços do Android acessados do Rust via JNI: chave e ajustes guardados
//! no aparelho, área de transferência, permissões, Shizuku e microfone.

use crate::jni_util::*;
use crate::state::{lock_state, ActionKind, ActionResult, ShizukuState, Status, SwipeSpeed};
use jni::objects::JValue;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::OnceLock;

static FILES_DIR: OnceLock<PathBuf> = OnceLock::new();

fn files_dir() -> Option<PathBuf> {
    if let Some(dir) = FILES_DIR.get() {
        return Some(dir.clone());
    }
    let activity = activity()?;
    let path = with_env(|env| -> Option<String> {
        let dir = call_obj(env, activity.as_obj(), "getFilesDir", "()Ljava/io/File;", &[]).ok()?;
        let path = call_obj(
            env,
            dir.as_obj(),
            "getAbsolutePath",
            "()Ljava/lang/String;",
            &[],
        )
        .ok()?;
        Some(jstring(env, path.as_obj()))
    })??;
    let path = PathBuf::from(path);
    let _ = FILES_DIR.set(path.clone());
    Some(path)
}

fn key_path() -> Option<PathBuf> {
    files_dir().map(|d| d.join("gemini_key.txt"))
}

pub fn read_key() -> Option<String> {
    let key = std::fs::read_to_string(key_path()?).ok()?;
    let key = key.trim().to_string();
    if key.len() >= 20 {
        Some(key)
    } else {
        None
    }
}

pub fn save_key(key: &str) -> Result<(), String> {
    let path = key_path().ok_or("sem pasta do aplicativo")?;
    std::fs::write(&path, key.trim()).map_err(|e| e.to_string())
}

pub fn delete_key() {
    if let Some(path) = key_path() {
        let _ = std::fs::remove_file(path);
    }
}

pub fn mask_key(key: &str) -> String {
    let tail: String = key.chars().rev().take(4).collect::<String>().chars().rev().collect();
    format!("••••{tail}")
}

static SHIZUKU_INIT: AtomicU8 = AtomicU8::new(0);

/// Sui.init + ouvintes do Shizuku, uma vez, antes de qualquer uso da API.
/// Não bloqueia quem chama: com OnceLock, um callback do Shizuku que
/// chamasse de volta para cá durante a inicialização travava para sempre.
pub fn init_shizuku() {
    if SHIZUKU_INIT
        .compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    {
        with_env(|env| {
            if let Ok(pkg) = new_jstring(env, "com.amocoelhos.skyrust") {
                let _ = static_bool(
                    env,
                    "rikka/sui/Sui",
                    "init",
                    "(Ljava/lang/String;)Z",
                    &[JValue::Object(&pkg)],
                );
            }
            let _ = static_void(
                env,
                "com/amocoelhos/skyrust/Shell",
                "registerShizukuListeners",
                "()V",
                &[],
            );
        });
    }
    SHIZUKU_INIT.store(2, Ordering::SeqCst);
}

pub fn shizuku_installed() -> bool {
    let Some(activity) = activity() else { return false };
    with_env(|env| -> Option<bool> {
        let pm = call_obj(
            env,
            activity.as_obj(),
            "getPackageManager",
            "()Landroid/content/pm/PackageManager;",
            &[],
        )
        .ok()?;
        let pkg = new_jstring(env, "moe.shizuku.privileged.api").ok()?;
        let info = call_obj(
            env,
            pm.as_obj(),
            "getPackageInfo",
            "(Ljava/lang/String;I)Landroid/content/pm/PackageInfo;",
            &[JValue::Object(&pkg), JValue::Int(0)],
        );
        Some(info.is_ok())
    })
    .flatten()
    .unwrap_or(false)
}

/// Estado real do Shizuku: instalado, ligado (binder vivo) e permissão.
pub fn shizuku_state() -> ShizukuState {
    init_shizuku();
    let installed = shizuku_installed();
    if !installed {
        return ShizukuState::NaoInstalado;
    }
    let (alive, granted) = with_env(|env| {
        let alive = static_bool(env, "rikka/shizuku/Shizuku", "pingBinder", "()Z", &[])
            .unwrap_or(false);
        let granted = alive
            && static_int(env, "rikka/shizuku/Shizuku", "checkSelfPermission", "()I", &[])
                .map(|v| v == 0)
                .unwrap_or(false);
        (alive, granted)
    })
    .unwrap_or((false, false));
    ShizukuState::from_signals(installed, alive, granted)
}

pub fn request_shizuku_permission() {
    init_shizuku();
    with_env(|env| {
        let _ = static_void(
            env,
            "rikka/shizuku/Shizuku",
            "requestPermission",
            "(I)V",
            &[JValue::Int(1001)],
        );
    });
}

pub fn open_shizuku() -> bool {
    let Some(activity) = activity() else { return false };
    with_env(|env| -> Option<()> {
        let pm = call_obj(
            env,
            activity.as_obj(),
            "getPackageManager",
            "()Landroid/content/pm/PackageManager;",
            &[],
        )
        .ok()?;
        let pkg = new_jstring(env, "moe.shizuku.privileged.api").ok()?;
        let intent = call_obj(
            env,
            pm.as_obj(),
            "getLaunchIntentForPackage",
            "(Ljava/lang/String;)Landroid/content/Intent;",
            &[JValue::Object(&pkg)],
        )
        .ok()?;
        if is_null(intent.as_obj()) {
            return None;
        }
        call_void(
            env,
            activity.as_obj(),
            "startActivity",
            "(Landroid/content/Intent;)V",
            &[JValue::Object(intent.as_obj())],
        )
        .ok()?;
        Some(())
    })
    .flatten()
    .is_some()
}

fn settings_path() -> Option<PathBuf> {
    files_dir().map(|d| d.join("settings.json"))
}

/// Carrega os ajustes salvos para o estado (uma vez, na abertura).
pub fn load_settings() {
    let Some(path) = settings_path() else { return };
    let Ok(text) = std::fs::read_to_string(path) else { return };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) else { return };
    let mut state = lock_state();
    if let Some(v) = value.get("confirmar_antes_enviar").and_then(|v| v.as_bool()) {
        state.confirmar_antes_enviar = v;
    }
    if let Some(v) = value.get("velocidade").and_then(|v| v.as_u64()) {
        state.velocidade = SwipeSpeed::from_index(v as u8);
    }
    if let Some(v) = value.get("mostrar_transcricao").and_then(|v| v.as_bool()) {
        state.mostrar_transcricao = v;
    }
}

pub fn save_settings() {
    let Some(path) = settings_path() else { return };
    let value = {
        let state = lock_state();
        serde_json::json!({
            "confirmar_antes_enviar": state.confirmar_antes_enviar,
            "velocidade": state.velocidade.index(),
            "mostrar_transcricao": state.mostrar_transcricao,
        })
    };
    let _ = std::fs::write(path, value.to_string());
}

/// Horário local "14:42" para a linha do tempo de ações.
pub fn now_label() -> String {
    with_env(|env| -> Option<String> {
        let cal = call_static_obj(
            env,
            "java/util/Calendar",
            "getInstance",
            "()Ljava/util/Calendar;",
            &[],
        )
        .ok()?;
        // Calendar.HOUR_OF_DAY = 11, Calendar.MINUTE = 12.
        let hour = call_int(env, cal.as_obj(), "get", "(I)I", &[JValue::Int(11)]).ok()?;
        let minute = call_int(env, cal.as_obj(), "get", "(I)I", &[JValue::Int(12)]).ok()?;
        Some(format!("{hour:02}:{minute:02}"))
    })
    .flatten()
    .unwrap_or_default()
}

/// Registra uma ação na linha do tempo com o horário real.
pub fn log_action(
    kind: ActionKind,
    title: impl Into<String>,
    detail: impl Into<String>,
    result: ActionResult,
) {
    let time = now_label();
    lock_state().log_action(kind, title, detail, result, time);
}

/// Tamanho real da tela em pixels.
pub fn screen_size() -> (f32, f32) {
    let fallback = (720.0, 1600.0);
    let Some(activity) = activity() else { return fallback };
    with_env(|env| -> Option<(f32, f32)> {
        let resources = call_obj(
            env,
            activity.as_obj(),
            "getResources",
            "()Landroid/content/res/Resources;",
            &[],
        )
        .ok()?;
        let metrics = call_obj(
            env,
            resources.as_obj(),
            "getDisplayMetrics",
            "()Landroid/util/DisplayMetrics;",
            &[],
        )
        .ok()?;
        let w = env.get_field(metrics.as_obj(), "widthPixels", "I").ok()?.i().ok()?;
        let h = env.get_field(metrics.as_obj(), "heightPixels", "I").ok()?.i().ok()?;
        if w > 0 && h > 0 {
            Some((w as f32, h as f32))
        } else {
            None
        }
    })
    .flatten()
    .unwrap_or(fallback)
}

const MIC_DENIED: &str = "Permita o microfone para eu ouvir você";
const MIC_CHECK_FAILED: &str = "Não consegui verificar a permissão do microfone";

pub fn mic_permission() -> Result<(), &'static str> {
    let activity = activity().ok_or(MIC_CHECK_FAILED)?;
    let result = with_env(|env| {
        let perm = new_jstring(env, "android.permission.RECORD_AUDIO")?;
        call_int(
            env,
            activity.as_obj(),
            "checkSelfPermission",
            "(Ljava/lang/String;)I",
            &[JValue::Object(&perm)],
        )
    });
    match result {
        Some(Ok(0)) => Ok(()),
        Some(Ok(-1)) => Err(MIC_DENIED),
        _ => Err(MIC_CHECK_FAILED),
    }
}

static REFRESH_RUNNING: AtomicBool = AtomicBool::new(false);
static REFRESH_PENDING: AtomicBool = AtomicBool::new(false);

/// Atualização de estado fora do caminho do quadro e da thread
/// principal: pedidos repetidos viram uma execução só.
pub fn refresh_setup_async() {
    if REFRESH_RUNNING.swap(true, Ordering::SeqCst) {
        REFRESH_PENDING.store(true, Ordering::SeqCst);
        return;
    }
    std::thread::spawn(|| loop {
        refresh_setup();
        if REFRESH_PENDING.swap(false, Ordering::SeqCst) {
            continue;
        }
        REFRESH_RUNNING.store(false, Ordering::SeqCst);
        // Pedido que chegou entre a checagem e a liberação não se perde.
        if REFRESH_PENDING.swap(false, Ordering::SeqCst)
            && !REFRESH_RUNNING.swap(true, Ordering::SeqCst)
        {
            continue;
        }
        break;
    });
}

/// Atualiza chave, Shizuku e microfone com o estado real do aparelho.
pub fn refresh_setup() {
    let key = read_key();
    let shizuku = shizuku_state();
    let mic = mic_permission();
    {
        let mut state = lock_state();
        state.has_key = key.is_some();
        state.key_masked = key.as_deref().map(mask_key).unwrap_or_default();
        state.shizuku = shizuku;
        state.mic_on = mic.is_ok();
        if state.mic_on && !state.session_active && state.status == Status::Erro
            && matches!(state.status_detail.as_str(), MIC_DENIED | MIC_CHECK_FAILED)
        {
            state.set_status(Status::Pronto, "");
        }
    }
    if shizuku == ShizukuState::Pronto {
        crate::control::maybe_bind();
    }
}

pub fn clipboard_text() -> Option<String> {
    let activity = activity()?;
    with_env(|env| -> Option<String> {
        let name = new_jstring(env, "clipboard").ok()?;
        let manager = call_obj(
            env,
            activity.as_obj(),
            "getSystemService",
            "(Ljava/lang/String;)Ljava/lang/Object;",
            &[JValue::Object(&name)],
        )
        .ok()?;
        let clip = call_obj(
            env,
            manager.as_obj(),
            "getPrimaryClip",
            "()Landroid/content/ClipData;",
            &[],
        )
        .ok()?;
        if is_null(clip.as_obj()) {
            return None;
        }
        let count = call_int(env, clip.as_obj(), "getItemCount", "()I", &[]).unwrap_or(0);
        if count <= 0 {
            return None;
        }
        let item = call_obj(
            env,
            clip.as_obj(),
            "getItemAt",
            "(I)Landroid/content/ClipData$Item;",
            &[JValue::Int(0)],
        )
        .ok()?;
        let text = call_obj(
            env,
            item.as_obj(),
            "getText",
            "()Ljava/lang/CharSequence;",
            &[],
        )
        .ok()?;
        if is_null(text.as_obj()) {
            return None;
        }
        let text = call_obj(env, text.as_obj(), "toString", "()Ljava/lang/String;", &[]).ok()?;
        Some(jstring(env, text.as_obj()))
    })?
}

fn start_intent(action: &str, data: Option<&str>) -> bool {
    let Some(activity) = activity() else { return false };
    with_env(|env| -> Option<()> {
        let action_str = new_jstring(env, action).ok()?;
        let intent = new_object(
            env,
            "android/content/Intent",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&action_str)],
        )
        .ok()?;
        if let Some(data) = data {
            let data_str = new_jstring(env, data).ok()?;
            let uri = call_static_obj(
                env,
                "android/net/Uri",
                "parse",
                "(Ljava/lang/String;)Landroid/net/Uri;",
                &[JValue::Object(&data_str)],
            )
            .ok()?;
            call_obj(
                env,
                intent.as_obj(),
                "setData",
                "(Landroid/net/Uri;)Landroid/content/Intent;",
                &[JValue::Object(uri.as_obj())],
            )
            .ok()?;
        }
        call_void(
            env,
            activity.as_obj(),
            "startActivity",
            "(Landroid/content/Intent;)V",
            &[JValue::Object(intent.as_obj())],
        )
        .ok()?;
        Some(())
    })
    .flatten()
    .is_some()
}

pub fn open_url(url: &str) -> bool {
    start_intent("android.intent.action.VIEW", Some(url))
}

pub fn request_mic_permission() {
    let Some(activity) = activity() else { return };
    with_env(|env| -> Option<()> {
        let string_class = env.find_class("java/lang/String").ok()?;
        let array = env.new_object_array(2, &string_class, jni::objects::JObject::null()).ok()?;
        let mic = new_jstring(env, "android.permission.RECORD_AUDIO").ok()?;
        let notif = new_jstring(env, "android.permission.POST_NOTIFICATIONS").ok()?;
        env.set_object_array_element(&array, 0, &mic).ok()?;
        env.set_object_array_element(&array, 1, &notif).ok()?;
        call_void(
            env,
            activity.as_obj(),
            "requestPermissions",
            "([Ljava/lang/String;I)V",
            &[JValue::Object(&array), JValue::Int(7)],
        )
        .ok()?;
        Some(())
    });
}

pub fn start_mic_service() -> bool {
    let (Some(activity), Some(mic_class)) = (activity(), mic_class()) else {
        return false;
    };
    with_env(|env| -> Option<()> {
        let intent = new_object(
            env,
            "android/content/Intent",
            "(Landroid/content/Context;Ljava/lang/Class;)V",
            &[
                JValue::Object(activity.as_obj()),
                JValue::Object(mic_class.as_obj()),
            ],
        )
        .ok()?;
        call_obj(
            env,
            activity.as_obj(),
            "startForegroundService",
            "(Landroid/content/Intent;)Landroid/content/ComponentName;",
            &[JValue::Object(intent.as_obj())],
        )
        .ok()?;
        Some(())
    })
    .flatten()
    .is_some()
}

pub fn stop_mic_service() {
    let (Some(activity), Some(mic_class)) = (activity(), mic_class()) else {
        return;
    };
    with_env(|env| -> Option<()> {
        let intent = new_object(
            env,
            "android/content/Intent",
            "(Landroid/content/Context;Ljava/lang/Class;)V",
            &[
                JValue::Object(activity.as_obj()),
                JValue::Object(mic_class.as_obj()),
            ],
        )
        .ok()?;
        call_bool(
            env,
            activity.as_obj(),
            "stopService",
            "(Landroid/content/Intent;)Z",
            &[JValue::Object(intent.as_obj())],
        )
        .ok()?;
        Some(())
    });
}

/// Modo de comunicação do áudio: ajuda o cancelamento de eco durante a conversa.
pub fn set_communication_mode(on: bool) {
    let Some(activity) = activity() else { return };
    with_env(|env| -> Option<()> {
        let name = new_jstring(env, "audio").ok()?;
        let manager = call_obj(
            env,
            activity.as_obj(),
            "getSystemService",
            "(Ljava/lang/String;)Ljava/lang/Object;",
            &[JValue::Object(&name)],
        )
        .ok()?;
        // MODE_IN_COMMUNICATION = 3, MODE_NORMAL = 0.
        // Alto-falante ligado para a voz não sair só no ouvido.
        let _ = call_void(
            env,
            manager.as_obj(),
            "setSpeakerphoneOn",
            "(Z)V",
            &[JValue::Bool(on.into())],
        );
        call_void(
            env,
            manager.as_obj(),
            "setMode",
            "(I)V",
            &[JValue::Int(if on { 3 } else { 0 })],
        )
        .ok()?;
        Some(())
    });
}
