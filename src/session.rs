//! Sessão Gemini Live: WebSocket, voz nos dois sentidos, ferramentas,
//! reconexão com retomada e proteção contra loop de ações.

use crate::audio::{self, Playback};
use crate::control;
use crate::gemini::{self, ServerEvent};
use crate::platform;
use crate::state::{lock_state, ActionKind, ActionResult, SessionCmd, ShizukuState, Status};
use crate::task::Task;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc::{channel, unbounded_channel, Receiver, UnboundedReceiver};
use tokio::time::{timeout_at, Duration, Instant};
use tokio_tungstenite::tungstenite::Message;

/// Geração da sessão: parar e começar de novo rápido não pode deixar a
/// sessão velha desligar o estado da nova ao terminar.
static GENERATION: AtomicU64 = AtomicU64::new(0);

pub fn start_session() {
    start_session_with(None);
}

/// Começa a sessão e, assim que conectar, envia um comando em texto
/// (chips de comando rápido da interface).
pub fn start_session_with(initial_text: Option<String>) {
    let (cmd_tx, cmd_rx) = unbounded_channel();
    let generation = {
        let mut state = lock_state();
        if state.session_active {
            return;
        }
        state.session_cmd = Some(cmd_tx);
        state.session_active = true;
        state.set_status(Status::Conectando, "Conectando na Gemini…");
        state.confirmation = None;
        GENERATION.fetch_add(1, Ordering::SeqCst) + 1
    };
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build();
        match runtime {
            Ok(runtime) => runtime.block_on(run(generation, initial_text, cmd_rx)),
            Err(e) => finish_with_error(generation, format!("Não consegui iniciar: {e}")),
        }
    });
}

pub fn stop_session() {
    let cmd = lock_state().session_cmd.clone();
    if let Some(cmd) = cmd {
        let _ = cmd.send(SessionCmd::Stop);
    }
}

fn finish_with_error(generation: u64, message: String) {
    if GENERATION.load(Ordering::SeqCst) != generation {
        return;
    }
    let mut state = lock_state();
    state.session_active = false;
    state.session_cmd = None;
    state.confirmation = None;
    state.set_status(Status::Erro, message);
}

fn finish_clean(generation: u64, detail: &str) {
    if GENERATION.load(Ordering::SeqCst) != generation {
        return;
    }
    let mut state = lock_state();
    state.session_active = false;
    state.session_cmd = None;
    state.confirmation = None;
    state.set_status(Status::Pronto, detail.to_string());
}

fn check_setup() -> Result<String, String> {
    let key = platform::read_key().ok_or("Cole sua chave da Gemini para começar")?;
    match platform::shizuku_state() {
        ShizukuState::Pronto => {}
        ShizukuState::NaoInstalado => {
            return Err("Instale o Shizuku para eu controlar o celular".into());
        }
        ShizukuState::Desligado => {
            return Err("O Shizuku está desligado. Abra o Shizuku, ligue o serviço dele e toque em Falar de novo".into());
        }
        ShizukuState::SemPermissao => {
            return Err("Falta sua permissão no Shizuku. Toque em Permitir na aba Ajustes".into());
        }
    }
    crate::control::maybe_bind();
    let permission = platform::mic_permission();
    lock_state().mic_on = permission.is_ok();
    permission?;
    Ok(key)
}

async fn run(
    generation: u64,
    initial_text: Option<String>,
    mut cmd_rx: UnboundedReceiver<SessionCmd>,
) {
    // Parar precisa interromper também a preparação, os envios e a reconexão.
    // Só os textos aguardam a confirmação de setup da Gemini.
    let (text_tx, text_rx) = unbounded_channel();
    let stopped = async {
        while let Some(cmd) = cmd_rx.recv().await {
            match cmd {
                SessionCmd::Stop => break,
                SessionCmd::Text(text) => {
                    if text_tx.send(text).is_err() {
                        break;
                    }
                }
            }
        }
    };
    tokio::pin!(stopped);
    let key = tokio::select! {
        biased;
        _ = &mut stopped => return finish_clean(generation, "Toque em Falar quando quiser"),
        result = tokio::task::spawn_blocking(check_setup) => match result {
            Ok(Ok(key)) => key,
            Ok(Err(message)) => return finish_with_error(generation, message),
            Err(e) => return finish_with_error(generation, format!("Não consegui iniciar: {e}")),
        }
    };

    if !platform::start_mic_service() {
        platform::log_action(
            ActionKind::Sistema,
            "Serviço de microfone não iniciou",
            "A conversa pode parar ao trocar de aplicativo",
            ActionResult::Erro,
        );
    }
    platform::set_communication_mode(true);

    let stop = Arc::new(AtomicBool::new(false));
    // Mantenha o limite de quatro segundos mesmo com blocos de áudio menores.
    let (mic_tx, mic_rx) = channel::<Vec<u8>>(4000 / audio::FRAME_MS);
    let (play_tx, play_rx) = std::sync::mpsc::channel::<Playback>();
    let mic_failure = audio::spawn_capture(stop.clone(), mic_tx);
    audio::spawn_playback(stop.clone(), play_rx);

    let outcome = tokio::select! {
        biased;
        _ = &mut stopped => Ok(()),
        failure = mic_failure => {
            let message = failure.unwrap_or("A captura de áudio foi interrompida");
            let permission = platform::mic_permission();
            lock_state().mic_on = permission.is_ok();
            let detail = permission.err().unwrap_or("Permissão de microfone concedida");
            platform::log_action(ActionKind::Sistema, message, detail, ActionResult::Erro);
            Err(permission.err().unwrap_or(message).into())
        }
        result = exchange(key, initial_text, text_rx, mic_rx, play_tx) => result,
    };
    stop.store(true, Ordering::Relaxed);
    platform::stop_mic_service();
    platform::set_communication_mode(false);
    match outcome {
        Ok(()) => finish_clean(generation, "Toque em Falar quando quiser"),
        Err(message) => finish_with_error(generation, message),
    }
}

async fn exchange(
    key: String,
    mut initial_text: Option<String>,
    mut text_rx: UnboundedReceiver<String>,
    mut mic_rx: Receiver<Vec<u8>>,
    play_tx: std::sync::mpsc::Sender<Playback>,
) -> Result<(), String> {
    let mut mic_ready = false;
    let mut resume_handle: Option<String> = None;
    let mut interrupted = Arc::new(AtomicBool::new(false));
    let mut reconnect_attempts = 0u32;
    let mut actions_since_speech = 0u32;
    let mut task = Task::default();
    let mut outcome: Result<(), String> = Ok(());

    'reconnect: loop {
        // O prazo de abertura cobre o WebSocket, o envio e o setupComplete.
        let deadline = Instant::now() + Duration::from_secs(15);
        let timeout_error = "A Gemini demorou demais para iniciar a sessão. Tente de novo.";
        let url = format!("{}?key={}", gemini::ENDPOINT, key);
        let (ws, _) = timeout_at(deadline, tokio_tungstenite::connect_async(&url))
            .await
            .map_err(|_| timeout_error)?
            .map_err(|e| {
                let text = e.to_string();
                if text.contains("401") || text.contains("403") {
                    "A Gemini recusou a chave. Confira se colou a chave inteira do AI Studio."
                } else {
                    "Sem conexão com a Gemini. Confira a internet e tente de novo."
                }
            })?;
        let (mut write, mut read) = ws.split();
        let confirm = lock_state().confirmar_antes_enviar;
        let setup = gemini::build_setup(resume_handle.as_deref(), confirm);
        timeout_at(deadline, write.send(Message::Text(setup.into())))
            .await
            .map_err(|_| timeout_error)?
            .map_err(|_| "A conexão caiu ao começar. Tente de novo.")?;

        let setup_timer = tokio::time::sleep_until(deadline);
        tokio::pin!(setup_timer);
        let mut setup_done = false;
        let mut reconnect = false;
        let mut queue: VecDeque<(String, String, Value)> = VecDeque::new();
        let mut running: Option<RunningTool> = None;
        loop {
            // Uma ferramenta de cada vez, sem interromper o áudio ou a leitura do socket.
            if running.is_none() {
                if let Some((id, name, mut args)) = queue.pop_front() {
                    if name == "estado_tarefa" {
                        let state = args["estado"].as_str().unwrap_or("");
                        let result = json!({ "ok": task.update(state), "estado": state });
                        let response = gemini::build_tool_response(&id, &name, result);
                        let _ = write.send(Message::Text(response.into())).await;
                        continue;
                    }
                    // Retomada automática nunca vale como o sim do usuário.
                    if task.automatic() && name == "tocar" && args["confirmado"] == true {
                        args["confirmado"] = json!(false);
                    }
                    task.before_tool(&name);
                    running = Some(RunningTool::start(id, name, args));
                }
            }
            tokio::select! {
                _ = &mut setup_timer, if !setup_done || !mic_ready => {
                    return Err(if setup_done {
                        "O microfone não entregou áudio ao iniciar a sessão.".into()
                    } else {
                        timeout_error.into()
                    });
                }
                // Preserve o começo da fala na fila até a confirmação do servidor.
                Some(pcm) = mic_rx.recv(), if setup_done => {
                    // A autorização e o setupComplete não garantem que a gravação começou.
                    if !mic_ready {
                        let mut state = lock_state();
                        if state.status == Status::Conectando {
                            state.set_status(Status::Ouvindo, "Fale o que você quer fazer no celular");
                        }
                    }
                    mic_ready = true;
                    let _ = write.send(Message::Text(gemini::build_audio_chunk(&pcm).into())).await;
                }
                Some(text) = text_rx.recv(), if setup_done => {
                    task = Task::default();
                    let _ = write.send(Message::Text(gemini::build_client_text(&text).into())).await;
                }
                done = async { (&mut running.as_mut().unwrap().handle).await }, if running.is_some() => {
                    let tool = running.take().unwrap();
                    if !tool.cancelled.load(Ordering::Acquire) {
                        let (result, image) = done.unwrap_or_else(|_| {
                            (json!({ "ok": false, "erro": "a ferramenta falhou" }), None)
                        });
                        if result["ok"] != true || result["precisa_confirmacao"] == true {
                            task.pause();
                        }
                        let response = gemini::build_tool_response(&tool.id, &tool.name, result);
                        let _ = write.send(Message::Text(response.into())).await;
                        if let Some(jpeg) = image {
                            let _ = write.send(Message::Text(gemini::build_image(&jpeg).into())).await;
                        }
                    }
                    let mut state = lock_state();
                    if state.confirmation.is_some() {
                        state.set_status(Status::Agindo, "Aguardando sua confirmação");
                    } else if state.status == Status::Agindo {
                        state.set_status(Status::Ouvindo, "");
                    }
                }
                message = read.next() => {
                    let Some(message) = message else {
                        // Conexão fechou: tenta retomar uma vez com o handle.
                        reconnect = resume_handle.is_some();
                        if !reconnect {
                            outcome = Err("A Gemini encerrou a sessão. Toque em Falar para voltar.".into());
                        }
                        break;
                    };
                    let message = match message {
                        Ok(m) => m,
                        Err(_) => {
                            reconnect = resume_handle.is_some();
                            if !reconnect {
                                outcome = Err("A conexão com a Gemini caiu.".into());
                            }
                            break;
                        }
                    };
                    let text = match message {
                        Message::Text(t) => t.to_string(),
                        Message::Binary(b) => String::from_utf8_lossy(&b).into_owned(),
                        Message::Close(_) => {
                            reconnect = resume_handle.is_some();
                            if !reconnect {
                                outcome = Err("A Gemini encerrou a sessão. Toque em Falar para voltar.".into());
                            }
                            break;
                        }
                        _ => continue,
                    };
                    for event in gemini::parse_server(&text) {
                        match event {
                            ServerEvent::SetupComplete => {
                                setup_done = true;
                                reconnect_attempts = 0;
                                if mic_ready {
                                    let mut state = lock_state();
                                    state.set_status(Status::Ouvindo, "Fale o que você quer fazer no celular");
                                }
                                if let Some(text) = initial_text.take() {
                                    lock_state().say(true, &text);
                                    let _ = write
                                        .send(Message::Text(gemini::build_client_text(&text).into()))
                                        .await;
                                }
                            }
                            ServerEvent::Audio(bytes) => {
                                {
                                    let mut state = lock_state();
                                    if state.status != Status::Agindo {
                                        state.set_status(Status::Falando, "");
                                    }
                                }
                                let _ = play_tx.send(Playback::Audio(bytes, interrupted.clone()));
                            }
                            ServerEvent::InputTranscript(t) => {
                                task = Task::default();
                                actions_since_speech = 0;
                                let mut state = lock_state();
                                state.say(true, &t);
                                if state.status != Status::Agindo {
                                    state.set_status(Status::Ouvindo, "");
                                }
                            }
                            ServerEvent::OutputTranscript(t) => {
                                if t.contains('?') {
                                    task.pause();
                                }
                                lock_state().say(false, &t);
                            }
                            ServerEvent::Interrupted => {
                                task.pause();
                                // O Flush fica atrás dos blocos antigos na fila. O sinal
                                // compartilhado invalida esses blocos imediatamente.
                                interrupted.store(true, Ordering::Release);
                                let _ = play_tx.send(Playback::Flush);
                                interrupted = Arc::new(AtomicBool::new(false));
                                lock_state().set_status(Status::Ouvindo, "");
                            }
                            ServerEvent::WaitingForInput => task.pause(),
                            ServerEvent::TurnComplete { idle } => {
                                let confirming = {
                                    let mut state = lock_state();
                                    if state.status == Status::Falando {
                                        state.set_status(Status::Ouvindo, "Fale o que você quer fazer no celular");
                                    }
                                    state.confirmation.is_some()
                                };
                                if idle && setup_done && !reconnect && !confirming
                                    && running.is_none() && queue.is_empty() && task.resume_if_pending()
                                {
                                    let _ = write.send(Message::Text(gemini::build_continue().into())).await;
                                }
                            }
                            ServerEvent::ResumeHandle(handle) => {
                                resume_handle = Some(handle);
                            }
                            ServerEvent::GoAway => {
                                reconnect = true;
                            }
                            ServerEvent::ToolCallCancelled(ids) => {
                                task.pause();
                                queue.retain(|(id, _, _)| !ids.contains(id));
                                if let Some(tool) = &running {
                                    if ids.contains(&tool.id) {
                                        tool.cancel();
                                    }
                                }
                            }
                            ServerEvent::Error(message) => {
                                outcome = Err(format!("A Gemini respondeu um erro: {message}"));
                                break 'reconnect;
                            }
                            ServerEvent::ToolCall { id, name, args } => {
                                actions_since_speech += 1;
                                if actions_since_speech > 60 {
                                    outcome = Err(
                                        "Pausei por segurança: muitas ações seguidas sem você falar. Toque em Falar para continuar."
                                            .into(),
                                    );
                                    break 'reconnect;
                                }
                                queue.push_back((id, name, args));
                            }
                        }
                    }
                    if reconnect {
                        break;
                    }
                }
            }
        }
        if !reconnect {
            break;
        }
        // Teto de retomadas seguidas: handle vencido não pode virar
        // loop infinito de reconexão queimando bateria e cota.
        reconnect_attempts += 1;
        if reconnect_attempts > 5 {
            outcome = Err(
                "A conexão com a Gemini caiu várias vezes. Toque em Falar para tentar de novo."
                    .to_string(),
            );
            break;
        }
        // O histórico volta com o handle, mas uma ação sem resultado
        // confirmado não deve disparar outro turno na nova conexão.
        if running.is_some() || !queue.is_empty() {
            task.pause();
        }
        drop(running);
        // Reconecta com o handle de retomada, sem perder a tarefa.
        tokio::time::sleep(std::time::Duration::from_millis(
            250 * reconnect_attempts as u64,
        ))
        .await;
    }

    outcome
}

fn tool_detail(name: &str) -> &'static str {
    match name {
        "ver_tela" => "Olhando a tela",
        "print_tela" => "Capturando a tela",
        "tocar" | "tocar_xy" => "Tocando",
        "deslizar" => "Deslizando",
        "escrever" => "Escrevendo",
        "apagar_texto" => "Apagando o texto",
        "abrir_app" => "Abrindo aplicativo",
        "voltar" => "Voltando",
        "inicio" => "Indo para a tela inicial",
        "recentes" => "Abrindo recentes",
        "esperar" => "Esperando carregar",
        _ => "Agindo",
    }
}

struct RunningTool {
    id: String,
    name: String,
    handle: tokio::task::JoinHandle<(Value, Option<Vec<u8>>)>,
    cancelled: Arc<AtomicBool>,
}

impl RunningTool {
    fn start(id: String, name: String, args: Value) -> Self {
        lock_state().set_status(Status::Agindo, tool_detail(&name));
        let cancelled = Arc::new(AtomicBool::new(false));
        let handle = if name == "esperar" {
            tokio::spawn(async move {
                let seconds = args["segundos"].as_f64().unwrap_or(1.0).clamp(0.0, 10.0);
                tokio::time::sleep(Duration::from_secs_f64(seconds)).await;
                platform::log_action(
                    ActionKind::Esperar,
                    "Esperou carregar",
                    format!("{seconds:.0} segundos"),
                    ActionResult::Ok,
                );
                (json!({ "ok": true, "esperou_segundos": seconds }), None)
            })
        } else {
            let flag = cancelled.clone();
            let action = name.clone();
            tokio::task::spawn_blocking(move || {
                control::CANCELLED.sync_scope(flag, || execute_tool_blocking(&action, &args))
            })
        };
        Self { id, name, handle, cancelled }
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        // abort interrompe a espera assíncrona. Se o JNI já começou, o sinal
        // acima impede a próxima chamada ao aparelho.
        self.handle.abort();
    }
}

impl Drop for RunningTool {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn arg_int(args: &Value, key: &str) -> Option<i64> {
    args.get(key).and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)))
}

fn execute_tool_blocking(name: &str, args: &Value) -> (Value, Option<Vec<u8>>) {
    let result: Result<Value, String> = match name {
        "ver_tela" => control::observe(),
        "print_tela" => {
            return match control::screenshot() {
                Ok(jpeg) => (
                    json!({ "ok": true, "detalhe": "imagem da tela enviada em seguida" }),
                    Some(jpeg),
                ),
                Err(e) => (json!({ "ok": false, "erro": e }), None),
            };
        }
        "tocar" => {
            let numero = arg_int(args, "numero").unwrap_or(-1);
            let confirmado = args
                .get("confirmado")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            control::tap(numero, confirmado)
        }
        "tocar_xy" => control::tap_xy(
            arg_int(args, "x").unwrap_or(0),
            arg_int(args, "y").unwrap_or(0),
        ),
        "deslizar" => {
            let direcao = args.get("direcao").and_then(|v| v.as_str()).unwrap_or("cima");
            let quantidade = arg_int(args, "quantidade").unwrap_or(1);
            let numero = args.get("numero").map(|v| {
                v.as_f64().filter(|n| n.fract() == 0.0).map(|n| n as i64).unwrap_or(-1)
            });
            let distancia = args["distancia"].as_str().unwrap_or("normal");
            control::swipe(direcao, quantidade, numero, distancia)
        }
        "escrever" => {
            let texto = args.get("texto").and_then(|v| v.as_str()).unwrap_or("");
            control::write_text(texto, arg_int(args, "numero"))
        }
        "apagar_texto" => control::clear_text(arg_int(args, "numero")),
        "voltar" | "inicio" | "recentes" => control::global_action(name),
        "abrir_app" => {
            let nome = args.get("nome").and_then(|v| v.as_str()).unwrap_or("");
            control::open_app(nome)
        }
        other => Err(format!("ferramenta desconhecida: {other}")),
    };
    match result {
        Ok(value) => (value, None),
        Err(e) => (json!({ "ok": false, "erro": e }), None),
    }
}
