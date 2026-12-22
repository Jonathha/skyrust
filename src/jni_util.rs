//! Ponte JNI: guarda a JavaVM, a Activity e as classes da casca,
//! e oferece chamadas curtas com limpeza de exceção.

use jni::objects::{GlobalRef, JObject, JString, JValue};
use jni::{JNIEnv, JavaVM};
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

static VM_PTR: OnceLock<usize> = OnceLock::new();
static ACTIVITY: Mutex<Option<GlobalRef>> = Mutex::new(None);
static CLASSES: Mutex<Option<std::collections::HashMap<&'static str, GlobalRef>>> =
    Mutex::new(None);

/// Classes do aplicativo e do Shizuku que o Rust precisa enxergar.
/// FindClass em thread nativa usa o classloader do sistema e não acha
/// essas classes; por isso elas são guardadas no JNI_OnLoad.
const CACHED_CLASSES: &[&str] = &[
    "com/amocoelhos/skyrust/GpuCanvas",
    "com/amocoelhos/skyrust/Shell",
    "com/amocoelhos/skyrust/Shell$MicService",
    "com/amocoelhos/skyrust/Shell$SkyConnection",
    "com/amocoelhos/skyrust/ISkyShell$Stub",
    "rikka/shizuku/Shizuku",
    "rikka/shizuku/Shizuku$UserServiceArgs",
    "rikka/sui/Sui",
];

pub fn set_vm(ptr: *mut c_void) {
    let _ = VM_PTR.set(ptr as usize);
}

pub fn with_env<R>(f: impl FnOnce(&mut JNIEnv) -> R) -> Option<R> {
    let ptr = *VM_PTR.get()? as *mut jni::sys::JavaVM;
    let vm = unsafe { JavaVM::from_raw(ptr).ok()? };
    let mut guard = vm.attach_current_thread().ok()?;
    // Quadro de referências locais: sem isto, cada chamada JNI deixava
    // referências locais vivas na thread do loop principal (que nunca
    // desanexa da JVM) até estourar a tabela local e derrubar o app.
    // Referências globais criadas dentro sobrevivem ao quadro.
    let result = guard.with_local_frame(96, |env| -> Result<R, jni::errors::Error> {
        Ok(f(env))
    });
    match result {
        Ok(value) => Some(value),
        Err(_) => {
            let _ = guard.exception_clear();
            None
        }
    }
}

pub fn set_activity(env: &mut JNIEnv, activity: &JObject) {
    if let Ok(global) = env.new_global_ref(activity) {
        *crate::state::lock(&ACTIVITY) = Some(global);
    }
    cache_from_activity(env, activity);
}

pub fn activity() -> Option<GlobalRef> {
    crate::state::lock(&ACTIVITY).clone()
}

/// A NativeActivity abre a biblioteca sem chamar o JNI_OnLoad, então as
/// classes são buscadas pelo classloader da própria Activity.
fn cache_from_activity(env: &mut JNIEnv, activity: &JObject) {
    let Ok(loader) = env
        .call_method(activity, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])
        .and_then(|v| v.l())
    else {
        let _ = env.exception_clear();
        return;
    };
    let mut map = std::collections::HashMap::new();
    for name in CACHED_CLASSES {
        let Ok(java_name) = env.new_string(name.replace('/', ".")) else {
            let _ = env.exception_clear();
            continue;
        };
        let class = env
            .call_method(
                &loader,
                "loadClass",
                "(Ljava/lang/String;)Ljava/lang/Class;",
                &[JValue::Object(&java_name)],
            )
            .and_then(|v| v.l());
        match class {
            Ok(class) => {
                if let Ok(global) = env.new_global_ref(&class) {
                    map.insert(*name, global);
                }
            }
            Err(_) => {
                let _ = env.exception_clear();
            }
        }
    }
    let mut guard = crate::state::lock(&CLASSES);
    guard.get_or_insert_with(Default::default).extend(map);
}

/// Chamado no JNI_OnLoad, quando o classloader do aplicativo ainda enxerga
/// as classes da casca. Depois, threads nativas não conseguiriam achá-las.
pub fn cache_shell_classes(env: &mut JNIEnv) {
    let mut map = std::collections::HashMap::new();
    for name in CACHED_CLASSES {
        if let Ok(class) = env.find_class(name) {
            if let Ok(global) = env.new_global_ref(&class) {
                map.insert(*name, global);
            }
        }
        let _ = env.exception_clear();
    }
    // Nunca apague um cache bom com um vazio: em thread nativa o
    // FindClass pode não enxergar as classes do aplicativo.
    if !map.is_empty() {
        let mut guard = crate::state::lock(&CLASSES);
        match guard.as_mut() {
            Some(existing) => existing.extend(map),
            None => *guard = Some(map),
        }
    }
}

pub fn cached_class(name: &str) -> Option<GlobalRef> {
    CLASSES
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|map| map.get(name).cloned())
}

pub fn mic_class() -> Option<GlobalRef> {
    cached_class("com/amocoelhos/skyrust/Shell$MicService")
}

fn check(env: &mut JNIEnv) -> Result<(), String> {
    if env.exception_check().unwrap_or(false) {
        // Exceção pendente não limpa contamina a próxima chamada JNI.
        let _ = env.exception_clear();
        return Err("exceção no Android".to_string());
    }
    Ok(())
}

pub fn call_obj(
    env: &mut JNIEnv,
    obj: &JObject,
    name: &str,
    sig: &str,
    args: &[JValue],
) -> Result<GlobalRef, String> {
    let value = env.call_method(obj, name, sig, args);
    check(env)?;
    let value = value.map_err(|e| format!("{name}: {e}"))?;
    let obj = value.l().map_err(|e| format!("{name}: {e}"))?;
    // Promove para global para atravessar chamadas sem brigar com lifetimes.
    let global = env.new_global_ref(&obj).map_err(|e| e.to_string());
    let _ = env.delete_local_ref(obj);
    global
}

pub fn call_bool(
    env: &mut JNIEnv,
    obj: &JObject,
    name: &str,
    sig: &str,
    args: &[JValue],
) -> Result<bool, String> {
    let value = env.call_method(obj, name, sig, args);
    check(env)?;
    let value = value.map_err(|e| format!("{name}: {e}"))?;
    value.z().map_err(|e| format!("{name}: {e}"))
}

pub fn call_int(
    env: &mut JNIEnv,
    obj: &JObject,
    name: &str,
    sig: &str,
    args: &[JValue],
) -> Result<i32, String> {
    let value = env.call_method(obj, name, sig, args);
    check(env)?;
    let value = value.map_err(|e| format!("{name}: {e}"))?;
    value.i().map_err(|e| format!("{name}: {e}"))
}

pub fn call_void(
    env: &mut JNIEnv,
    obj: &JObject,
    name: &str,
    sig: &str,
    args: &[JValue],
) -> Result<(), String> {
    let result = env.call_method(obj, name, sig, args);
    check(env)?;
    result.map_err(|e| format!("{name}: {e}"))?;
    Ok(())
}

pub fn call_static_obj(
    env: &mut JNIEnv,
    class: &str,
    name: &str,
    sig: &str,
    args: &[JValue],
) -> Result<GlobalRef, String> {
    let cls = match env.find_class(class) {
        Ok(cls) => cls,
        Err(e) => {
            let _ = env.exception_clear();
            return Err(e.to_string());
        }
    };
    let value = env.call_static_method(&cls, name, sig, args);
    check(env)?;
    let value = value.map_err(|e| format!("{name}: {e}"))?;
    let obj = value.l().map_err(|e| format!("{name}: {e}"))?;
    env.new_global_ref(&obj).map_err(|e| e.to_string())
}

pub fn call_static_int(
    env: &mut JNIEnv,
    class: &str,
    name: &str,
    sig: &str,
    args: &[JValue],
) -> Result<i32, String> {
    let cls = match env.find_class(class) {
        Ok(cls) => cls,
        Err(e) => {
            let _ = env.exception_clear();
            return Err(e.to_string());
        }
    };
    let value = env.call_static_method(&cls, name, sig, args);
    check(env)?;
    let value = value.map_err(|e| format!("{name}: {e}"))?;
    value.i().map_err(|e| format!("{name}: {e}"))
}

pub fn call_static_bool(
    env: &mut JNIEnv,
    class: &str,
    name: &str,
    sig: &str,
    args: &[JValue],
) -> Result<bool, String> {
    let cls = match env.find_class(class) {
        Ok(cls) => cls,
        Err(e) => {
            let _ = env.exception_clear();
            return Err(e.to_string());
        }
    };
    let value = env.call_static_method(&cls, name, sig, args);
    check(env)?;
    let value = value.map_err(|e| format!("{name}: {e}"))?;
    value.z().map_err(|e| format!("{name}: {e}"))
}

pub fn new_object(
    env: &mut JNIEnv,
    class: &str,
    sig: &str,
    args: &[JValue],
) -> Result<GlobalRef, String> {
    let cls = match env.find_class(class) {
        Ok(cls) => cls,
        Err(e) => {
            let _ = env.exception_clear();
            return Err(e.to_string());
        }
    };
    let obj = env.new_object(&cls, sig, args);
    check(env)?;
    let obj = obj.map_err(|e| format!("new {class}: {e}"))?;
    env.new_global_ref(&obj).map_err(|e| e.to_string())
}

pub fn jstring(env: &mut JNIEnv, obj: &JObject) -> String {
    if obj.is_null() {
        return String::new();
    }
    let s = unsafe { JString::from_raw(obj.as_raw()) };
    let result = match env.get_string(&s) {
        Ok(java_str) => java_str.to_string_lossy().into_owned(),
        Err(_) => {
            let _ = env.exception_clear();
            String::new()
        }
    };
    result
}

pub fn new_jstring<'a>(env: &mut JNIEnv<'a>, text: &str) -> Result<JString<'a>, String> {
    match env.new_string(text) {
        Ok(s) => Ok(s),
        Err(e) => {
            let _ = env.exception_clear();
            Err(e.to_string())
        }
    }
}

pub fn is_null(obj: &JObject) -> bool {
    obj.is_null()
}

fn cached_jclass<'a>(class: &'a GlobalRef) -> jni::objects::JClass<'a> {
    unsafe { jni::objects::JClass::from_raw(class.as_obj().as_raw()) }
}

pub fn static_bool(env: &mut JNIEnv, class_name: &str, name: &str, sig: &str, args: &[JValue]) -> Result<bool, String> {
    let class = cached_class(class_name).ok_or_else(|| format!("classe {class_name} não carregada"))?;
    let value = env.call_static_method(cached_jclass(&class), name, sig, args);
    check(env)?;
    let value = value.map_err(|e| format!("{name}: {e}"))?;
    value.z().map_err(|e| e.to_string())
}

pub fn static_int(env: &mut JNIEnv, class_name: &str, name: &str, sig: &str, args: &[JValue]) -> Result<i32, String> {
    let class = cached_class(class_name).ok_or_else(|| format!("classe {class_name} não carregada"))?;
    let value = env.call_static_method(cached_jclass(&class), name, sig, args);
    check(env)?;
    let value = value.map_err(|e| format!("{name}: {e}"))?;
    value.i().map_err(|e| e.to_string())
}

pub fn static_void(env: &mut JNIEnv, class_name: &str, name: &str, sig: &str, args: &[JValue]) -> Result<(), String> {
    let class = cached_class(class_name).ok_or_else(|| format!("classe {class_name} não carregada"))?;
    let result = env.call_static_method(cached_jclass(&class), name, sig, args);
    check(env)?;
    result.map_err(|e| format!("{name}: {e}"))?;
    Ok(())
}

pub fn static_obj(env: &mut JNIEnv, class_name: &str, name: &str, sig: &str, args: &[JValue]) -> Result<GlobalRef, String> {
    let class = cached_class(class_name).ok_or_else(|| format!("classe {class_name} não carregada"))?;
    let value = env.call_static_method(cached_jclass(&class), name, sig, args);
    check(env)?;
    let value = value.map_err(|e| format!("{name}: {e}"))?;
    let obj = value.l().map_err(|e| e.to_string())?;
    env.new_global_ref(&obj).map_err(|e| e.to_string())
}

/// `new` numa classe guardada (UserServiceArgs, listeners da casca...).
pub fn new_cached_object(
    env: &mut JNIEnv,
    class_name: &str,
    sig: &str,
    args: &[JValue],
) -> Result<GlobalRef, String> {
    let class = cached_class(class_name).ok_or_else(|| format!("classe {class_name} não carregada"))?;
    let cls = unsafe { jni::objects::JClass::from_raw(class.as_obj().as_raw()) };
    let obj = env.new_object(&cls, sig, args);
    check(env)?;
    let obj = obj.map_err(|e| format!("new {class_name}: {e}"))?;
    env.new_global_ref(&obj).map_err(|e| e.to_string())
}

pub fn call_long(
    env: &mut JNIEnv,
    obj: &JObject,
    name: &str,
    sig: &str,
    args: &[JValue],
) -> Result<i64, String> {
    let value = env.call_method(obj, name, sig, args);
    check(env)?;
    let value = value.map_err(|e| format!("{name}: {e}"))?;
    value.j().map_err(|e| format!("{name}: {e}"))
}
