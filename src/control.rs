//! Controle do celular via Shizuku: o Rust decide tudo e chama as
//! primitivas do serviço privilegiado (ISkyShell) por JNI.
//! Sem serviço de acessibilidade — era ele que o Play Protect bloqueava.

use crate::jni_util::*;
use crate::platform;
use crate::state::{lock_state, ActionKind, ActionResult, Confirmation, ShizukuState};
use crate::tools::{self, Element, Gate};
use base64::{engine::general_purpose::STANDARD, Engine};
use jni::objects::{GlobalRef, JValue};
use serde_json::{json, Value};
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

static SHELL: Mutex<Option<GlobalRef>> = Mutex::new(None);
static CONNECTION: Mutex<Option<GlobalRef>> = Mutex::new(None);
static BINDING: Mutex<bool> = Mutex::new(false);
static BINDING_SINCE: Mutex<Option<Instant>> = Mutex::new(None);
static LAST_ELEMENTS: Mutex<Vec<Element>> = Mutex::new(Vec::new());
static LAST_PACKAGE: Mutex<String> = Mutex::new(String::new());

const DUMP_PATH: &str = "/data/local/tmp/skyrust_dump.xml";
const SCREEN_PATH: &str = "/data/local/tmp/skyrust_screen.png";

/// Liga no serviço privilegiado se o Shizuku estiver pronto e ainda não
/// estivermos ligados. Chamado pela atualização de estado da interface.
pub fn maybe_bind() {
    if crate::state::lock(&SHELL).is_some() {
        return;
    }
    {
        let mut binding = crate::state::lock(&BINDING);
        if *binding {
            // Ligação que nunca completou não pode travar para sempre:
            // depois de 10 s, tenta de novo.
            let stale = crate::state::lock(&BINDING_SINCE)
                .map(|since| since.elapsed() > Duration::from_secs(10))
                .unwrap_or(true);
            if !stale {
                return;
            }
        }
        *binding = true;
        *crate::state::lock(&BINDING_SINCE) = Some(Instant::now());
    }
    platform::init_shizuku();
    let result = with_env(|env| -> Result<(), String> {
        // Solte a trava antes do match: a primeira conexão precisa gravar no mesmo mutex.
        let existing = crate::state::lock(&CONNECTION).clone();
        let connection = match existing {
            Some(existing) => existing,
            None => {
                let created =
                    new_cached_object(env, "com/amocoelhos/skyrust/Shell$SkyConnection", "()V", &[])?;
                *crate::state::lock(&CONNECTION) = Some(created.clone());
                created
            }
        };
        let pkg = new_jstring(env, "com.amocoelhos.skyrust")?;
        let cls = new_jstring(env, "com.amocoelhos.skyrust.SkyShellService")?;
        let component = new_object(
            env,
            "android/content/ComponentName",
            "(Ljava/lang/String;Ljava/lang/String;)V",
            &[JValue::Object(&pkg), JValue::Object(&cls)],
        )?;
        let args = new_cached_object(
            env,
            "rikka/shizuku/Shizuku$UserServiceArgs",
            "(Landroid/content/ComponentName;)V",
            &[JValue::Object(component.as_obj())],
        )?;
        // daemon(false) é obrigatório: serviço sob demanda, morre com o app.
        for (method, sig, value) in [
            ("daemon", "(Z)Lrikka/shizuku/Shizuku$UserServiceArgs;", JValue::Bool(false.into())),
            ("version", "(I)Lrikka/shizuku/Shizuku$UserServiceArgs;", JValue::Int(3)),
        ] {
            call_obj(env, args.as_obj(), method, sig, &[value])?;
        }
        let suffix = new_jstring(env, "shell")?;
        call_obj(
            env,
            args.as_obj(),
            "processNameSuffix",
            "(Ljava/lang/String;)Lrikka/shizuku/Shizuku$UserServiceArgs;",
            &[JValue::Object(&suffix)],
        )?;
        static_void(
            env,
            "rikka/shizuku/Shizuku",
            "bindUserService",
            "(Lrikka/shizuku/Shizuku$UserServiceArgs;Landroid/content/ServiceConnection;)V",
            &[
                JValue::Object(args.as_obj()),
                JValue::Object(connection.as_obj()),
            ],
        )
    });
    match result {
        Some(Ok(())) => {}
        _ => {
            *crate::state::lock(&BINDING) = false;
        }
    }
}

/// Chamado pela casca quando o serviço privilegiado conecta.
pub fn on_shell_connected(binder: GlobalRef) {
    let shell = with_env(|env| {
        static_obj(
            env,
            "com/amocoelhos/skyrust/ISkyShell$Stub",
            "asInterface",
            "(Landroid/os/IBinder;)Lcom/amocoelhos/skyrust/ISkyShell;",
            &[JValue::Object(binder.as_obj())],
        )
        .ok()
    })
    .flatten();
    *crate::state::lock(&BINDING) = false;
    if let Some(shell) = shell {
        *crate::state::lock(&SHELL) = Some(shell);
        platform::log_action(
            ActionKind::Sistema,
            "Shizuku conectado",
            "Controle do celular pronto",
            ActionResult::Ok,
        );
    }
    platform::refresh_setup_async();
}

pub fn on_shell_disconnected() {
    *crate::state::lock(&SHELL) = None;
    *crate::state::lock(&BINDING) = false;
    platform::refresh_setup_async();
}

fn shell_error() -> String {
    match platform::shizuku_state() {
        ShizukuState::NaoInstalado => {
            "o Shizuku não está instalado neste celular".to_string()
        }
        ShizukuState::Desligado => {
            "o Shizuku desligou. Abra o Shizuku, ligue o serviço dele e tente de novo"
                .to_string()
        }
        ShizukuState::SemPermissao => {
            "falta sua permissão no Shizuku. Toque em Permitir na aba Ajustes".to_string()
        }
        ShizukuState::Pronto => {
            "o serviço de controle ainda está conectando; tente de novo em instantes".to_string()
        }
    }
}

// A mesma ferramenta pode chamar o Shizuku várias vezes. Cada chamada
// consulta o cancelamento da sua própria execução, inclusive após uma espera.
tokio::task_local! {
    pub static CANCELLED: Arc<AtomicBool>;
}

/// Espera o serviço privilegiado ficar pronto (a ligação é assíncrona).
fn shell() -> Result<GlobalRef, String> {
    for attempt in 0..30 {
        if CANCELLED.try_with(|flag| flag.load(Ordering::Acquire)).unwrap_or(false) {
            return Err("ação cancelada".into());
        }
        if let Some(shell) = crate::state::lock(&SHELL).clone() {
            return Ok(shell);
        }
        if platform::shizuku_state() != ShizukuState::Pronto {
            return Err(shell_error());
        }
        maybe_bind();
        if attempt < 29 {
            std::thread::sleep(Duration::from_millis(120));
        }
    }
    Err(shell_error())
}

fn executar(comando: &str) -> Result<String, String> {
    let shell = shell()?;
    with_env(|env| -> Result<String, String> {
        let cmd = new_jstring(env, comando)?;
        let out = call_obj(
            env,
            shell.as_obj(),
            "executar",
            "(Ljava/lang/String;)Ljava/lang/String;",
            &[JValue::Object(&cmd)],
        )
        .map_err(|_| shell_error())?;
        Ok(jstring(env, out.as_obj()))
    })
    .ok_or_else(|| "sem JavaVM".to_string())?
}

fn primitiva_bool(
    method: &str,
    sig: &str,
    args: &[JValue],
) -> Result<bool, String> {
    let shell = shell()?;
    with_env(|env| {
        call_bool(env, shell.as_obj(), method, sig, args).map_err(|_| shell_error())
    })
    .ok_or_else(|| "sem JavaVM".to_string())?
}

fn toque_xy(x: f32, y: f32) -> Result<bool, String> {
    primitiva_bool(
        "toque",
        "(FF)Z",
        &[JValue::Float(x), JValue::Float(y)],
    )
}

/// Observa a tela: uiautomator dump pelo Shizuku, XML parseado no Rust.
/// Leva ~1-2s; é o preço de não usar acessibilidade.
pub fn observe() -> Result<Value, String> {
    observe_inner(true)
}

fn observe_inner(log: bool) -> Result<Value, String> {
    let mut xml = String::new();
    let mut last_error = String::new();
    for attempt in 0..2 {
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(500));
        }
        let dump = executar(&format!("rm -f {DUMP_PATH}; uiautomator dump {DUMP_PATH}"))?;
        if !dump.contains("dumped to") {
            last_error = dump.trim().chars().take(160).collect();
            continue;
        }
        // Gzip + base64: o XML cru pode passar do limite do binder.
        let encoded = executar(&format!("gzip -c {DUMP_PATH} | base64"))?;
        let cleaned: String = encoded.chars().filter(|c| !c.is_whitespace()).collect();
        let Ok(gz) = STANDARD.decode(&cleaned) else {
            last_error = "leitura da tela veio corrompida".to_string();
            continue;
        };
        let mut text = String::new();
        let mut decoder = flate2::read::GzDecoder::new(&gz[..]);
        if decoder.read_to_string(&mut text).is_err() || !text.contains("<hierarchy") {
            last_error = "leitura da tela veio incompleta".to_string();
            continue;
        }
        xml = text;
        break;
    }
    if xml.is_empty() {
        platform::log_action(
            ActionKind::Olhar,
            "Não consegui ler a tela",
            &last_error,
            ActionResult::Erro,
        );
        return Err(format!(
            "não consegui ler a tela agora ({last_error}). Tente print_tela para enxergar a imagem"
        ));
    }

    let (package, elements) = tools::parse_uiautomator(&xml);
    let compacted = tools::compact_elements(elements, 120);
    let mut json_elements = Vec::with_capacity(compacted.len());
    for (numero, el) in compacted.iter().enumerate() {
        let tipo = el.class.rsplit('.').next().unwrap_or("").to_string();
        let texto = if el.password {
            "campo de senha".to_string()
        } else {
            el.label().chars().take(120).collect::<String>()
        };
        json_elements.push(json!({
            "numero": numero,
            "texto": texto,
            "tipo": tipo,
            "clicavel": el.clickable,
            "editavel": el.editable,
            "rolavel": el.scrollable,
            "focado": el.focused,
            "posicao": el.bounds,
        }));
    }
    *crate::state::lock(&LAST_PACKAGE) = package.clone();
    *crate::state::lock(&LAST_ELEMENTS) = compacted;
    {
        let mut state = lock_state();
        state.current_app = package.clone();
    }
    if log {
        platform::log_action(
            ActionKind::Olhar,
            "Leu a tela",
            format!("{} elementos em {}", json_elements.len(), package),
            ActionResult::Ok,
        );
    }
    Ok(json!({
        "ok": true,
        "aplicativo": package,
        "elementos": json_elements,
    }))
}

fn element_for(numero: i64) -> Result<Element, String> {
    let elements = crate::state::lock(&LAST_ELEMENTS);
    let idx = usize::try_from(numero).map_err(|_| "número inválido".to_string())?;
    elements
        .get(idx)
        .cloned()
        .ok_or_else(|| {
            "elemento não existe na última observação; chame ver_tela de novo".to_string()
        })
}

fn center(el: &Element) -> (f32, f32) {
    (
        (el.bounds[0] + el.bounds[2]) as f32 / 2.0,
        (el.bounds[1] + el.bounds[3]) as f32 / 2.0,
    )
}

pub fn tap(numero: i64, confirmado: bool) -> Result<Value, String> {
    let el = element_for(numero)?;
    let label = el.label().to_string();
    let confirmar_ativo = lock_state().confirmar_antes_enviar;
    if tools::gate(&label, confirmado, confirmar_ativo) == Gate::NeedsConfirmation {
        {
            let mut state = lock_state();
            state.confirmation = Some(Confirmation {
                title: format!("Confirmar: {label}?"),
                detail: "Essa ação é difícil de desfazer. Só executo depois do seu sim, por voz ou no botão.".to_string(),
            });
        }
        platform::log_action(
            ActionKind::Enviar,
            format!("Aguardando confirmação: {label}"),
            "Nada foi executado ainda",
            ActionResult::Aguardando,
        );
        return Ok(json!({
            "ok": false,
            "precisa_confirmacao": true,
            "elemento": label,
            "instrucao": "Pergunte ao usuário e leia o que será feito. Se ele disser sim, chame tocar de novo com o mesmo numero e confirmado=true. Se disser não, não execute.",
        }));
    }
    {
        let mut state = lock_state();
        state.confirmation = None;
    }
    let (x, y) = center(&el);
    let ok = toque_xy(x, y)?;
    let kind = if tools::is_dangerous(&label) {
        ActionKind::Enviar
    } else {
        ActionKind::Tocar
    };
    platform::log_action(
        kind,
        if label.is_empty() {
            "Tocou na tela".to_string()
        } else {
            format!("Tocou em {label}")
        },
        if ok { "Feito" } else { "O toque não foi aceito" },
        if ok { ActionResult::Ok } else { ActionResult::Erro },
    );
    Ok(json!({ "ok": ok, "elemento": label }))
}

pub fn tap_xy(x: i64, y: i64) -> Result<Value, String> {
    let (w, h) = platform::screen_size();
    if x < 0 || y < 0 || x as f32 > w || y as f32 > h {
        return Err(format!("coordenada fora da tela ({x}, {y})"));
    }
    // O gate vale também por coordenada: se o ponto cai num botão de
    // enviar/apagar/comprar conhecido, pede confirmação em vez de tocar.
    let label = {
        let elements = crate::state::lock(&LAST_ELEMENTS);
        tools::element_at(&elements, x as f32, y as f32)
            .map(|e| e.label().to_string())
            .unwrap_or_default()
    };
    let confirmar_ativo = lock_state().confirmar_antes_enviar;
    if tools::gate(&label, false, confirmar_ativo) == Gate::NeedsConfirmation {
        {
            let mut state = lock_state();
            state.confirmation = Some(Confirmation {
                title: format!("Confirmar: {label}?"),
                detail: "Essa ação é difícil de desfazer. Só executo depois do seu sim, por voz ou no botão.".to_string(),
            });
        }
        platform::log_action(
            ActionKind::Enviar,
            format!("Aguardando confirmação: {label}"),
            "Nada foi executado ainda",
            ActionResult::Aguardando,
        );
        return Ok(json!({
            "ok": false,
            "precisa_confirmacao": true,
            "elemento": label,
            "instrucao": "Pergunte ao usuário e leia o que será feito. Se ele disser sim, chame ver_tela e use tocar com o numero do elemento e confirmado=true. Se disser não, não execute.",
        }));
    }
    let ok = toque_xy(x as f32, y as f32)?;
    platform::log_action(
        ActionKind::Tocar,
        "Tocou na tela",
        format!("Posição {x}, {y}"),
        if ok { ActionResult::Ok } else { ActionResult::Erro },
    );
    Ok(json!({ "ok": ok }))
}

pub fn swipe(
    direction: &str,
    quantity: i64,
    numero: Option<i64>,
    distance: &str,
) -> Result<Value, String> {
    let target = numero.map(element_for).transpose()?;
    let touch_slop = if target.is_some() {
        let activity = activity().ok_or("sem Activity")?;
        with_env(|env| {
            let config = call_static_obj(
                env,
                "android/view/ViewConfiguration",
                "get",
                "(Landroid/content/Context;)Landroid/view/ViewConfiguration;",
                &[JValue::Object(activity.as_obj())],
            )?;
            call_int(env, config.as_obj(), "getScaledTouchSlop", "()I", &[])
        }).ok_or("sem JavaVM")?? as f32
    } else {
        0.0
    };
    let ((x1, y1), (x2, y2)) = tools::swipe_in_area(
        direction, platform::screen_size(), target.as_ref(), distance, touch_slop,
    )?;
    let duration = lock_state().velocidade.duration_ms();
    let times = quantity.clamp(1, 5);
    let mut completed = 0;
    for i in 0..times {
        if i > 0 {
            std::thread::sleep(Duration::from_millis(160));
        }
        if !primitiva_bool(
            "gesto",
            "(FFFFI)Z",
            &[
                JValue::Float(x1),
                JValue::Float(y1),
                JValue::Float(x2),
                JValue::Float(y2),
                JValue::Int(duration),
            ],
        )? {
            break;
        }
        completed += 1;
    }
    let ok = completed == times;
    let dir_label = match tools::normalize(direction).as_str() {
        "baixo" | "down" => "para baixo",
        "esquerda" | "left" => "para a esquerda",
        "direita" | "right" => "para a direita",
        _ => "para cima",
    };
    platform::log_action(
        ActionKind::Deslizar,
        format!("Deslizou {dir_label}"),
        if !ok {
            format!("{completed} de {times} gestos aceitos")
        } else if times > 1 {
            format!("{times} vezes")
        } else {
            "Uma vez".to_string()
        },
        if ok { ActionResult::Ok } else { ActionResult::Erro },
    );
    Ok(json!({ "ok": ok, "deslizadas": completed }))
}

fn editable_element(numero: Option<i64>) -> Result<Element, String> {
    if let Some(numero) = numero {
        return element_for(numero);
    }
    let elements = crate::state::lock(&LAST_ELEMENTS);
    if let Some(el) = elements.iter().find(|e| e.editable && e.focused) {
        return Ok(el.clone());
    }
    if let Some(el) = elements.iter().find(|e| e.editable) {
        return Ok(el.clone());
    }
    Err("nenhum campo de texto encontrado; chame ver_tela e indique o numero do campo".to_string())
}

/// Relê a tela e devolve o conteúdo do campo editável focado/primeiro.
fn field_content() -> String {
    if observe_inner(false).is_err() {
        return String::new();
    }
    let elements = crate::state::lock(&LAST_ELEMENTS);
    if let Some(el) = elements.iter().find(|e| e.editable && e.focused) {
        return el.text.clone();
    }
    elements
        .iter()
        .find(|e| e.editable)
        .map(|e| e.text.clone())
        .unwrap_or_default()
}

pub fn write_text(text: &str, numero: Option<i64>) -> Result<Value, String> {
    let el = editable_element(numero)?;
    if !el.editable {
        return Err("o elemento indicado não é um campo de texto".to_string());
    }
    if el.password {
        return Err("não escrevo em campo de senha".to_string());
    }
    let (x, y) = center(&el);
    toque_xy(x, y)?;
    std::thread::sleep(Duration::from_millis(380));

    let shell = shell()?;
    let injected = with_env(|env| -> Result<bool, String> {
        let value = new_jstring(env, text)?;
        call_bool(
            env,
            shell.as_obj(),
            "injetarTexto",
            "(Ljava/lang/String;)Z",
            &[JValue::Object(&value)],
        )
        .map_err(|_| shell_error())
    })
    .ok_or_else(|| "sem JavaVM".to_string())??;

    let mut ok = injected;
    if !ok && text.is_ascii() {
        // Reserva para texto simples: input text com espaços escapados.
        let escaped = text.replace('\\', "\\\\").replace(' ', "%s").replace('\'', "\\'");
        let out = executar(&format!("input text '{escaped}'"))?;
        ok = !out.contains("Exception") && !out.contains("Error");
    }
    std::thread::sleep(Duration::from_millis(300));
    let current = field_content();
    platform::log_action(
        ActionKind::Escrever,
        "Escreveu o texto",
        if ok {
            "Texto no campo, aguardando envio"
        } else {
            "Não consegui escrever no campo"
        },
        if ok { ActionResult::Ok } else { ActionResult::Erro },
    );
    Ok(json!({ "ok": ok, "conteudo_do_campo": current }))
}

pub fn clear_text(numero: Option<i64>) -> Result<Value, String> {
    let el = editable_element(numero)?;
    if !el.editable {
        return Err("o elemento indicado não é um campo de texto".to_string());
    }
    let (x, y) = center(&el);
    toque_xy(x, y)?;
    std::thread::sleep(Duration::from_millis(380));
    // CTRL+A seleciona tudo, DEL apaga.
    executar("input keycombination 113 29")?;
    std::thread::sleep(Duration::from_millis(150));
    executar("input keyevent 67")?;
    std::thread::sleep(Duration::from_millis(250));
    let current = field_content();
    platform::log_action(
        ActionKind::Escrever,
        "Apagou o texto do campo",
        "Campo limpo",
        ActionResult::Ok,
    );
    Ok(json!({ "ok": true, "conteudo_do_campo": current }))
}

pub fn global_action(which: &str) -> Result<Value, String> {
    let (code, title) = match which {
        "voltar" => (4, "Voltou"),
        "inicio" => (3, "Foi para a tela inicial"),
        "recentes" => (187, "Abriu os recentes"),
        other => return Err(format!("ação desconhecida: {other}")),
    };
    executar(&format!("input keyevent {code}"))?;
    platform::log_action(ActionKind::Voltar, title, "Botão do sistema", ActionResult::Ok);
    Ok(json!({ "ok": true }))
}

fn launchable_apps() -> Result<Vec<(String, String)>, String> {
    let activity = activity().ok_or("sem Activity")?;
    with_env(|env| -> Result<Vec<(String, String)>, String> {
        let pm = call_obj(
            env,
            activity.as_obj(),
            "getPackageManager",
            "()Landroid/content/pm/PackageManager;",
            &[],
        )?;
        let action = new_jstring(env, "android.intent.action.MAIN")?;
        let intent = new_object(
            env,
            "android/content/Intent",
            "(Ljava/lang/String;)V",
            &[JValue::Object(&action)],
        )?;
        let category = new_jstring(env, "android.intent.category.LAUNCHER")?;
        call_obj(
            env,
            intent.as_obj(),
            "addCategory",
            "(Ljava/lang/String;)Landroid/content/Intent;",
            &[JValue::Object(&category)],
        )?;
        let list = call_obj(
            env,
            pm.as_obj(),
            "queryIntentActivities",
            "(Landroid/content/Intent;I)Ljava/util/List;",
            &[JValue::Object(intent.as_obj()), JValue::Int(0)],
        )?;
        let size = call_int(env, list.as_obj(), "size", "()I", &[]).unwrap_or(0);
        let mut apps: Vec<(String, String)> = Vec::new();
        for i in 0..size {
            let Ok(info) = call_obj(
                env,
                list.as_obj(),
                "get",
                "(I)Ljava/lang/Object;",
                &[JValue::Int(i)],
            ) else {
                continue;
            };
            let label = call_obj(
                env,
                info.as_obj(),
                "loadLabel",
                "(Landroid/content/pm/PackageManager;)Ljava/lang/CharSequence;",
                &[JValue::Object(pm.as_obj())],
            )
            .map(|v| {
                call_obj(env, v.as_obj(), "toString", "()Ljava/lang/String;", &[])
                    .map(|s| jstring(env, s.as_obj()))
                    .unwrap_or_default()
            })
            .unwrap_or_default();
            let pkg = env
                .get_field(info.as_obj(), "activityInfo", "Landroid/content/pm/ActivityInfo;")
                .ok()
                .and_then(|v| v.l().ok())
                .and_then(|activity_info| {
                    env.get_field(&activity_info, "packageName", "Ljava/lang/String;")
                        .ok()
                        .and_then(|v| v.l().ok())
                        .map(|s| jstring(env, &s))
                })
                .unwrap_or_default();
            if !label.is_empty() && !pkg.is_empty() && !apps.iter().any(|(_, p)| p == &pkg) {
                apps.push((label, pkg));
            }
        }
        Ok(apps)
    })
    .ok_or_else(|| "sem JavaVM".to_string())?
}

pub fn open_app(name: &str) -> Result<Value, String> {
    // Garante o Shizuku antes de prometer abrir qualquer coisa.
    shell()?;
    let apps = launchable_apps()?;
    match tools::match_app(name, &apps) {
        Ok(pkg) => {
            let label = apps
                .iter()
                .find(|(_, p)| p == &pkg)
                .map(|(l, _)| l.clone())
                .unwrap_or_else(|| name.to_string());
            let resolved = executar(&format!(
                "cmd package resolve-activity --brief -a android.intent.action.MAIN -c android.intent.category.LAUNCHER {pkg}"
            ))?;
            let component = resolved
                .lines()
                .map(|l| l.trim())
                .find(|l| {
                    l.contains('/')
                        && l.chars()
                            .all(|c| c.is_ascii_alphanumeric() || "._/$".contains(c))
                })
                .unwrap_or("")
                .to_string();
            let launched = if !component.is_empty() {
                let out = executar(&format!("am start -n {component}"))?;
                !out.contains("Error") && !out.contains("Exception")
            } else {
                let out = executar(&format!(
                    "monkey -p {pkg} -c android.intent.category.LAUNCHER 1"
                ))?;
                !out.contains("No activities found")
            };
            if launched {
                platform::log_action(
                    ActionKind::Abrir,
                    format!("Abriu {label}"),
                    "Aplicativo em primeiro plano",
                    ActionResult::Ok,
                );
                std::thread::sleep(Duration::from_millis(800));
            } else {
                platform::log_action(
                    ActionKind::Abrir,
                    format!("Não abriu {label}"),
                    "O Android recusou a abertura",
                    ActionResult::Erro,
                );
            }
            Ok(json!({ "ok": launched, "aplicativo": label, "pacote": pkg }))
        }
        Err(suggestions) => Ok(json!({
            "ok": false,
            "erro": format!("não achei um aplicativo chamado {name}"),
            "parecidos": suggestions,
        })),
    }
}

/// Print da tela: o serviço privilegiado captura o PNG, o Rust busca o
/// arquivo em pedaços (limite do binder), reduz e converte para JPEG.
pub fn screenshot() -> Result<Vec<u8>, String> {
    let shell = shell()?;
    let size = with_env(|env| {
        call_long(env, shell.as_obj(), "capturarTela", "()J", &[]).map_err(|_| shell_error())
    })
    .ok_or_else(|| "sem JavaVM".to_string())??;
    if size <= 0 {
        platform::log_action(
            ActionKind::Print,
            "Print bloqueado",
            "Este aplicativo protege a tela",
            ActionResult::Erro,
        );
        return Err(
            "não consegui capturar a tela; este aplicativo pode proteger o conteúdo".to_string(),
        );
    }
    if size > 24 * 1024 * 1024 {
        return Err("print grande demais".to_string());
    }
    let mut png = Vec::with_capacity(size as usize);
    let chunk = 480_000i64;
    let mut offset = 0i64;
    while offset < size {
        // Offset exato em bytes: dd com skip arredondava e duplicava
        // ou pulava pedaço quando a leitura vinha curta.
        let encoded = executar(&format!(
            "tail -c +{} {SCREEN_PATH} | head -c {chunk} | base64",
            offset + 1
        ))?;
        let cleaned: String = encoded.chars().filter(|c| !c.is_whitespace()).collect();
        let bytes = STANDARD
            .decode(&cleaned)
            .map_err(|_| "print veio corrompido".to_string())?;
        if bytes.is_empty() {
            break;
        }
        offset += bytes.len() as i64;
        png.extend_from_slice(&bytes);
    }
    if png.len() < 8 || &png[1..4] != b"PNG" {
        return Err("print veio corrompido".to_string());
    }
    let jpeg = png_to_jpeg(&png)?;
    platform::log_action(
        ActionKind::Print,
        "Capturou a tela",
        "Imagem enviada para a IA olhar",
        ActionResult::Ok,
    );
    Ok(jpeg)
}

fn png_to_jpeg(png: &[u8]) -> Result<Vec<u8>, String> {
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png)
        .map_err(|e| format!("não li o print: {e}"))?;
    let img = if img.width() > 768 {
        let height = (img.height() as u64 * 768 / img.width() as u64).max(1) as u32;
        img.resize(768, height, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Jpeg)
        .map_err(|e| format!("não converti o print: {e}"))?;
    Ok(out.into_inner())
}
