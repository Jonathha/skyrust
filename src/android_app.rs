//! Entrada Android: janela nativa, toque, desenho da interface e as
//! respostas JNI que a casca chama (Shizuku e botão Parar).
//!
//! Ciclo de vida levado a sério: só desenha com janela válida e app
//! retomado, reconfigura a geometria a cada janela nova, segura a
//! referência da janela durante o uso e redesenha no máximo a ~30fps
//! e só quando algo mudou ou há animação viva.

use crate::control;
use crate::jni_util;
use crate::platform;
use crate::session;
use crate::state::{
    buffer_size, frame_due, lock_state, map_touch, snapshot, ActionKind, ActionResult,
    SessionCmd, Status, SwipeSpeed, Tab, UiAction,
};
use crate::ui::{Frame, Renderer};
use android_activity::input::{InputEvent, KeyAction, Keycode, MotionAction};
use android_activity::{AndroidApp, InputStatus, MainEvent, PollEvent};
use jni::objects::{JClass, JObject};
use jni::sys::{jboolean, jint, jobject, JavaVM as RawJavaVM};
use jni::JNIEnv;
use std::ffi::{c_char, c_int, c_void, CString};
use std::time::{Duration, Instant};

/// Espelho exato de ANativeWindow_Buffer do NDK
/// (android/native_window.h): width, height, stride, format, bits,
/// reserved[6]. NÃO existe campo "usage" — um campo a mais desloca
/// `bits` e a tela nunca desenha (tela preta).
#[repr(C)]
struct ANativeWindowBuffer {
    width: i32,
    height: i32,
    stride: i32,
    format: i32,
    bits: *mut c_void,
    reserved: [u32; 6],
}

#[cfg(test)]
mod buffer_layout_tests {
    use super::ANativeWindowBuffer;
    use std::mem::{offset_of, size_of};

    #[test]
    fn layout_bate_com_o_ndk() {
        assert_eq!(offset_of!(ANativeWindowBuffer, width), 0);
        assert_eq!(offset_of!(ANativeWindowBuffer, height), 4);
        assert_eq!(offset_of!(ANativeWindowBuffer, stride), 8);
        assert_eq!(offset_of!(ANativeWindowBuffer, format), 12);
        assert_eq!(offset_of!(ANativeWindowBuffer, bits), 16);
        assert_eq!(offset_of!(ANativeWindowBuffer, reserved), 24);
        assert_eq!(size_of::<ANativeWindowBuffer>(), 48);
    }
}

#[link(name = "android")]
extern "C" {
    fn ANativeWindow_lock(
        window: *mut c_void,
        buffer: *mut ANativeWindowBuffer,
        dirty: *mut c_void,
    ) -> i32;
    fn ANativeWindow_unlockAndPost(window: *mut c_void) -> i32;
    fn ANativeWindow_setBuffersGeometry(
        window: *mut c_void,
        width: i32,
        height: i32,
        format: i32,
    ) -> i32;
    fn ANativeWindow_acquire(window: *mut c_void);
    fn ANativeWindow_release(window: *mut c_void);
    fn ANativeWindow_getWidth(window: *mut c_void) -> i32;
    fn ANativeWindow_getHeight(window: *mut c_void) -> i32;
}

#[link(name = "log")]
extern "C" {
    fn __android_log_print(prio: c_int, tag: *const c_char, fmt: *const c_char, ...) -> c_int;
}

const WINDOW_FORMAT_RGBA_8888: i32 = 1;
const WINDOW_FORMAT_RGBX_8888: i32 = 2;

/// Log no logcat (tag SkyRust) para diagnóstico por evidência.
pub fn log_info(message: &str) {
    if let (Ok(tag), Ok(fmt), Ok(text)) = (
        CString::new("SkyRust"),
        CString::new("%s"),
        CString::new(message),
    ) {
        unsafe {
            __android_log_print(4, tag.as_ptr(), fmt.as_ptr(), text.as_ptr());
        }
    }
}

/// Registra panics no logcat em vez de morrer sem rastro.
fn install_panic_hook() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        std::panic::set_hook(Box::new(|info| {
            let location = info
                .location()
                .map(|l| format!("{}:{}", l.file(), l.line()))
                .unwrap_or_default();
            let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
                s.to_string()
            } else if let Some(s) = info.payload().downcast_ref::<String>() {
                s.clone()
            } else {
                "panic sem mensagem".to_string()
            };
            log_info(&format!("PANIC em {location}: {payload}"));
        }));
    });
}

/// Executa um callback sem deixar panic atravessar a fronteira JNI
/// (panic atravessando JNI aborta o processo).
fn guard(name: &str, f: impl FnOnce()) {
    install_panic_hook();
    if std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).is_err() {
        log_info(&format!("panic contido em {name}; seguindo vivo"));
    }
}

#[no_mangle]
pub extern "system" fn JNI_OnLoad(vm: *mut RawJavaVM, _reserved: *mut c_void) -> jint {
    install_panic_hook();
    jni_util::set_vm(vm as *mut c_void);
    guard("JNI_OnLoad", || {
        if let Ok(java_vm) = unsafe { jni::JavaVM::from_raw(vm) } {
            if let Ok(mut env) = java_vm.get_env() {
                jni_util::cache_shell_classes(&mut env);
            }
        }
    });
    log_info("biblioteca carregada");
    0x0001_0006 // JNI_VERSION_1_6
}

// ---- Chamadas da casca (Shell.java) ----
// Nenhuma delas bloqueia a thread principal do Android: a atualização
// de estado roda em thread separada, com coalescência.

#[no_mangle]
pub extern "system" fn Java_com_amocoelhos_skyrust_Shell_nativeShizukuBinder(
    _env: JNIEnv,
    _this: JClass,
    alive: jboolean,
) {
    guard("nativeShizukuBinder", || {
        log_info(if alive == 0 {
            "binder do Shizuku morreu"
        } else {
            "binder do Shizuku recebido"
        });
        if alive == 0 {
            control::on_shell_disconnected();
        }
        platform::refresh_setup_async();
    });
}

#[no_mangle]
pub extern "system" fn Java_com_amocoelhos_skyrust_Shell_nativeShizukuPermission(
    _env: JNIEnv,
    _this: JClass,
    _request_code: jint,
    grant_result: jint,
) {
    guard("nativeShizukuPermission", || {
        if grant_result == 0 {
            platform::log_action(
                ActionKind::Sistema,
                "Permissão do Shizuku aceita",
                "Controle do celular liberado",
                ActionResult::Ok,
            );
        }
        platform::refresh_setup_async();
    });
}

#[no_mangle]
pub extern "system" fn Java_com_amocoelhos_skyrust_Shell_00024SkyConnection_nativeShellConnected(
    env: JNIEnv,
    _this: JClass,
    binder: jobject,
) {
    guard("nativeShellConnected", || {
        let obj = unsafe { JObject::from_raw(binder) };
        match env.new_global_ref(&obj) {
            Ok(global_ref) => control::on_shell_connected(global_ref),
            Err(_) => {
                let _ = env.exception_clear();
                log_info("falha ao guardar o binder do serviço de controle");
            }
        }
    });
}

#[no_mangle]
pub extern "system" fn Java_com_amocoelhos_skyrust_Shell_00024SkyConnection_nativeShellDisconnected(
    _env: JNIEnv,
    _this: JClass,
) {
    guard("nativeShellDisconnected", control::on_shell_disconnected);
}

#[no_mangle]
pub extern "system" fn Java_com_amocoelhos_skyrust_Shell_00024MicService_nativeStopRequested(
    _env: JNIEnv,
    _this: JClass,
) {
    guard("nativeStopRequested", session::stop_session);
}

// ---- Ações da interface ----

const QUICK_COMMANDS: [&str; 4] = [
    "Abre o WhatsApp",
    "Resume o que está nesta tela",
    "Quero escrever uma mensagem, me pergunta para quem e o quê",
    "Abre o YouTube",
];

fn handle_action(action: UiAction) {
    match action {
        UiAction::Aba(index) => {
            lock_state().tab = match index {
                1 => Tab::Acoes,
                2 => Tab::Ajustes,
                _ => Tab::Agente,
            };
        }
        UiAction::IrAjustes => {
            lock_state().tab = Tab::Ajustes;
        }
        UiAction::ComandoRapido(index) => {
            let Some(command) = QUICK_COMMANDS.get(index as usize) else {
                return;
            };
            let (active, cmd) = {
                let state = lock_state();
                (state.session_active, state.session_cmd.clone())
            };
            if active {
                if let Some(cmd) = cmd {
                    lock_state().say(true, command);
                    let _ = cmd.send(SessionCmd::Text(command.to_string()));
                }
            } else {
                session::start_session_with(Some(command.to_string()));
            }
        }
        UiAction::ShizukuPermitir => {
            platform::request_shizuku_permission();
        }
        UiAction::ShizukuAbrir => {
            platform::open_shizuku();
        }
        UiAction::ToggleConfirmar => {
            {
                let mut state = lock_state();
                state.confirmar_antes_enviar = !state.confirmar_antes_enviar;
            }
            platform::save_settings();
        }
        UiAction::Velocidade(index) => {
            lock_state().velocidade = SwipeSpeed::from_index(index);
            platform::save_settings();
        }
        UiAction::ToggleTranscricao => {
            {
                let mut state = lock_state();
                state.mostrar_transcricao = !state.mostrar_transcricao;
            }
            platform::save_settings();
        }
        UiAction::TentarDeNovo => {
            session::start_session();
        }
        UiAction::FalarParar => {
            if lock_state().session_active {
                session::stop_session();
            } else {
                session::start_session();
            }
        }
        UiAction::ColarChave => {
            // JNI e disco fora da trava do estado.
            let pasted = platform::clipboard_text();
            let time = platform::now_label();
            let mut state = lock_state();
            match pasted {
                Some(text) => {
                    let key = text.trim().to_string();
                    if key.len() >= 20 && !key.contains(char::is_whitespace) {
                        match platform::save_key(&key) {
                            Ok(()) => {
                                state.has_key = true;
                                state.key_masked = platform::mask_key(&key);
                                state.set_status(Status::Pronto, "Chave salva neste celular");
                                state.log_action(
                                    ActionKind::Sistema,
                                    "Chave da Gemini salva",
                                    "Guardada só neste celular",
                                    ActionResult::Ok,
                                    time,
                                );
                            }
                            Err(e) => {
                                state.set_status(Status::Erro, format!("Não salvei a chave: {e}"))
                            }
                        }
                    } else {
                        state.set_status(
                            Status::Erro,
                            "Não achei uma chave na área de transferência. Copie a chave no AI Studio e toque de novo.",
                        );
                    }
                }
                None => state.set_status(
                    Status::Erro,
                    "Área de transferência vazia. Copie a chave no AI Studio e toque de novo.",
                ),
            }
        }
        UiAction::PegarChave => {
            platform::open_url("https://aistudio.google.com/apikey");
        }
        UiAction::ApagarChave => {
            platform::delete_key();
            let time = platform::now_label();
            let mut state = lock_state();
            state.has_key = false;
            state.key_masked.clear();
            state.log_action(
                ActionKind::Sistema,
                "Chave apagada",
                "Removida deste celular",
                ActionResult::Ok,
                time,
            );
        }
        UiAction::Microfone => {
            platform::request_mic_permission();
        }
        UiAction::ConfirmarSim => {
            let cmd = {
                let mut state = lock_state();
                state.confirmation = None;
                state.session_cmd.clone()
            };
            if let Some(cmd) = cmd {
                let _ = cmd.send(SessionCmd::Text(
                    "O usuário confirmou na tela do SkyRust. Execute a ação pendente chamando a ferramenta de novo com confirmado=true."
                        .to_string(),
                ));
            }
        }
        UiAction::ConfirmarNao => {
            let time = platform::now_label();
            let cmd = {
                let mut state = lock_state();
                state.confirmation = None;
                state.log_action(
                    ActionKind::Sistema,
                    "Você cancelou a ação",
                    "Nada foi executado",
                    ActionResult::Erro,
                    time,
                );
                state.session_cmd.clone()
            };
            if let Some(cmd) = cmd {
                let _ = cmd.send(SessionCmd::Text(
                    "O usuário cancelou na tela do SkyRust. Não execute a ação pendente."
                        .to_string(),
                ));
            }
        }
    }
}

/// Estado da janela nativa acompanhado pelo loop.
#[derive(Default)]
struct WindowState {
    /// InitWindow recebido e TerminateWindow ainda não.
    valid: bool,
    /// App retomado (Resume) e não pausado.
    resumed: bool,
    /// Precisa reconfigurar geometria/formato (janela nova ou resize).
    needs_configure: bool,
    /// Tamanho real da tela e do buffer de desenho, para mapear toque.
    native: (i32, i32),
    buffer: (i32, i32),
    lock_failures: u32,
}

/// Desenha um quadro. Devolve true se postou o quadro na janela.
fn draw(app: &AndroidApp, renderer: &mut Renderer, time: f32, window: &mut WindowState) -> bool {
    let Some(native_window) = app.native_window() else {
        return false;
    };
    let ptr = native_window.ptr().as_ptr() as *mut c_void;
    if ptr.is_null() {
        return false;
    }
    unsafe {
        ANativeWindow_acquire(ptr);
        let posted = draw_locked(ptr, renderer, time, window);
        ANativeWindow_release(ptr);
        posted
    }
}

fn draw_locked(
    ptr: *mut c_void,
    renderer: &mut Renderer,
    time: f32,
    window: &mut WindowState,
) -> bool {
    unsafe {
        if window.needs_configure {
            let native_w = ANativeWindow_getWidth(ptr);
            let native_h = ANativeWindow_getHeight(ptr);
            let (buffer_w, buffer_h) = buffer_size(native_w, native_h);
            let result =
                ANativeWindow_setBuffersGeometry(ptr, buffer_w, buffer_h, WINDOW_FORMAT_RGBA_8888);
            window.native = (native_w, native_h);
            window.buffer = (buffer_w, buffer_h);
            window.needs_configure = false;
            log_info(&format!(
                "janela {native_w}x{native_h}, buffer {buffer_w}x{buffer_h}, geometria={result}"
            ));
        }
        let mut buffer = ANativeWindowBuffer {
            width: 0,
            height: 0,
            stride: 0,
            format: 0,
            bits: std::ptr::null_mut(),
            reserved: [0; 6],
        };
        let lock_result = ANativeWindow_lock(ptr, &mut buffer, std::ptr::null_mut());
        if lock_result != 0
            || buffer.bits.is_null()
            || buffer.width <= 0
            || buffer.height <= 0
            || buffer.stride < buffer.width
            || (buffer.format != WINDOW_FORMAT_RGBA_8888
                && buffer.format != WINDOW_FORMAT_RGBX_8888)
        {
            window.lock_failures += 1;
            if window.lock_failures == 1 || window.lock_failures % 60 == 0 {
                log_info(&format!(
                    "lock da janela falhou ({lock_result}), formato {}, {}x{} stride {} ({}x)",
                    buffer.format, buffer.width, buffer.height, buffer.stride,
                    window.lock_failures
                ));
            }
            if lock_result == 0 {
                ANativeWindow_unlockAndPost(ptr);
            }
            return false;
        }
        window.lock_failures = 0;
        window.buffer = (buffer.width, buffer.height);
        let len = (buffer.stride as i64 * buffer.height as i64).max(0) as usize;
        let slice = std::slice::from_raw_parts_mut(buffer.bits as *mut u32, len);
        // Retrato do estado: a trava não fica segurada durante o desenho,
        // então callbacks e a sessão não esperam o quadro inteiro.
        let state = snapshot();
        let tab = state.tab;
        let mut frame = Frame::new(
            slice,
            buffer.width as usize,
            buffer.height as usize,
            buffer.stride as usize,
        );
        let drawn = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            renderer.draw(&mut frame, &state, time)
        }));
        let post_result = ANativeWindow_unlockAndPost(ptr);
        match drawn {
            Ok(hits) => {
                let mut current = lock_state();
                if current.tab == tab {
                    current.hits = hits;
                }
                post_result == 0
            }
            Err(_) => {
                log_info("panic contido no desenho; quadro descartado");
                false
            }
        }
    }
}

#[no_mangle]
fn android_main(app: AndroidApp) {
    install_panic_hook();
    log_info("android_main iniciado");
    jni_util::set_vm(app.vm_as_ptr());
    let activity_ptr = app.activity_as_ptr();
    jni_util::with_env(|env| {
        jni_util::cache_shell_classes(env);
        let activity = unsafe { JObject::from_raw(activity_ptr as jni::sys::jobject) };
        jni_util::set_activity(env, &activity);
    });
    platform::load_settings();
    platform::refresh_setup_async();

    let mut renderer = Renderer::new();
    let start = Instant::now();
    let mut window = WindowState {
        valid: false,
        resumed: true,
        needs_configure: true,
        ..Default::default()
    };
    let mut destroyed = false;
    let mut force_redraw = true;
    let mut last_draw = Instant::now() - Duration::from_secs(1);
    let mut last_fingerprint: u64 = 0;
    let mut last_refresh = Instant::now();
    let mut touch_down: Option<(f32, f32, Instant)> = None;
    let mut last_touch_y: Option<f32> = None;

    while !destroyed {
        // Ritmo: animando espera o próximo quadro (~30fps); parado,
        // acorda só para a atualização periódica ou por evento/toque.
        let animating = {
            let state = lock_state();
            renderer.animating(&state)
        };
        let timeout = if !window.valid || !window.resumed {
            Duration::from_millis(250)
        } else if animating {
            Duration::from_millis(33).saturating_sub(last_draw.elapsed())
        } else {
            Duration::from_millis(200)
        };
        app.poll_events(Some(timeout), |event| match event {
            PollEvent::Main(MainEvent::Destroy) => {
                destroyed = true;
                log_info("Destroy");
            }
            PollEvent::Main(MainEvent::InitWindow { .. }) => {
                window.valid = true;
                window.needs_configure = true;
                force_redraw = true;
                log_info("InitWindow");
            }
            PollEvent::Main(MainEvent::TerminateWindow { .. }) => {
                window.valid = false;
                touch_down = None;
                last_touch_y = None;
                log_info("TerminateWindow");
            }
            PollEvent::Main(MainEvent::WindowResized { .. })
            | PollEvent::Main(MainEvent::RedrawNeeded { .. })
            | PollEvent::Main(MainEvent::ConfigChanged { .. })
            | PollEvent::Main(MainEvent::ContentRectChanged { .. }) => {
                window.needs_configure = true;
                force_redraw = true;
            }
            PollEvent::Main(MainEvent::Resume { .. }) => {
                window.resumed = true;
                force_redraw = true;
                platform::refresh_setup_async();
                log_info("Resume");
            }
            PollEvent::Main(MainEvent::Pause) => {
                window.resumed = false;
                touch_down = None;
                last_touch_y = None;
                log_info("Pause");
            }
            PollEvent::Main(MainEvent::GainedFocus) => {
                force_redraw = true;
                platform::refresh_setup_async();
            }
            PollEvent::Main(MainEvent::LostFocus) => {
                touch_down = None;
                last_touch_y = None;
                lock_state().pressed = None;
            }
            PollEvent::Main(MainEvent::InputAvailable) => {
                if let Ok(mut iter) = app.input_events_iter() {
                    loop {
                        let mut handled = InputStatus::Unhandled;
                        let read = iter.next(|input| {
                            match input {
                                InputEvent::MotionEvent(motion) => {
                                    if let Some(pointer) = motion.pointers().next() {
                                        // Toque da tela real -> coordenadas do buffer.
                                        let (x, y) = map_touch(
                                            pointer.x(),
                                            pointer.y(),
                                            window.native,
                                            window.buffer,
                                        );
                                        match motion.action() {
                                            MotionAction::Down => {
                                                touch_down = Some((x, y, Instant::now()));
                                                last_touch_y = Some(y);
                                                let mut state = lock_state();
                                                state.pressed = state
                                                    .hits
                                                    .iter()
                                                    .rev()
                                                    .find(|hit| hit.rect.contains(x, y))
                                                    .map(|hit| hit.action);
                                                handled = InputStatus::Handled;
                                            }
                                            MotionAction::Move => {
                                                if let Some(prev_y) = last_touch_y {
                                                    let dy = y - prev_y;
                                                    if dy.abs() > 0.5 {
                                                        let mut state = lock_state();
                                                        let target = match state.tab {
                                                            Tab::Agente => {
                                                                &mut state.scroll_conversa
                                                            }
                                                            Tab::Acoes => &mut state.scroll_acoes,
                                                            Tab::Ajustes => {
                                                                &mut state.scroll_ajustes
                                                            }
                                                        };
                                                        *target =
                                                            (*target - dy).clamp(0.0, 6000.0);
                                                    }
                                                }
                                                last_touch_y = Some(y);
                                                handled = InputStatus::Handled;
                                            }
                                            MotionAction::Up => {
                                                last_touch_y = None;
                                                if let Some((dx, dy, when)) = touch_down.take() {
                                                    let moved = ((x - dx).powi(2)
                                                        + (y - dy).powi(2))
                                                    .sqrt();
                                                    if moved < 40.0
                                                        && when.elapsed()
                                                            < Duration::from_millis(700)
                                                    {
                                                        let action = {
                                                            let state = lock_state();
                                                            state
                                                                .hits
                                                                .iter()
                                                                .rev()
                                                                .find(|hit| {
                                                                    hit.rect.contains(x, y)
                                                                })
                                                                .map(|hit| hit.action)
                                                        };
                                                        if let Some(action) = action {
                                                            guard("handle_action", || {
                                                                handle_action(action)
                                                            });
                                                        }
                                                    }
                                                }
                                                lock_state().pressed = None;
                                                handled = InputStatus::Handled;
                                            }
                                            MotionAction::Cancel => {
                                                touch_down = None;
                                                last_touch_y = None;
                                                lock_state().pressed = None;
                                                handled = InputStatus::Handled;
                                            }
                                            _ => {}
                                        }
                                    }
                                }
                                InputEvent::KeyEvent(key) => {
                                    if key.action() == KeyAction::Down
                                        && key.key_code() == Keycode::Back
                                    {
                                        let (has_confirmation, active, tab) = {
                                            let state = lock_state();
                                            (
                                                state.confirmation.is_some(),
                                                state.session_active,
                                                state.tab,
                                            )
                                        };
                                        if has_confirmation {
                                            guard("handle_action", || {
                                                handle_action(UiAction::ConfirmarNao)
                                            });
                                            handled = InputStatus::Handled;
                                        } else if tab != Tab::Agente {
                                            lock_state().tab = Tab::Agente;
                                            handled = InputStatus::Handled;
                                        } else if active {
                                            session::stop_session();
                                            handled = InputStatus::Handled;
                                        }
                                    }
                                }
                                _ => {}
                            }
                            handled
                        });
                        if !read {
                            break;
                        }
                    }
                }
            }
            _ => {}
        });

        if last_refresh.elapsed() > Duration::from_secs(2) {
            last_refresh = Instant::now();
            platform::refresh_setup_async();
        }

        let (fingerprint, animating, session_active) = {
            let state = lock_state();
            (
                state.fingerprint(),
                renderer.animating(&state),
                state.session_active,
            )
        };
        let changed = fingerprint != last_fingerprint;
        if frame_due(
            window.valid,
            window.resumed,
            force_redraw,
            changed,
            animating,
            last_draw.elapsed().as_millis() as u64,
        ) {
            if session_active {
                let mut state = lock_state();
                state.mic_level *= 0.86;
                state.out_level *= 0.86;
            }
            if draw(&app, &mut renderer, start.elapsed().as_secs_f32(), &mut window) {
                last_draw = Instant::now();
                last_fingerprint = fingerprint;
                force_redraw = false;
            } else if window.valid && window.resumed {
                // Janela ainda não pronta: tenta de novo no ritmo normal,
                // sem girar em loop apertado.
                last_draw = Instant::now();
            }
        }
    }
    log_info("android_main encerrado");
}
