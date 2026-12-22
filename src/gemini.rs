//! Protocolo da Gemini Live API: montagem das mensagens e leitura das respostas.
//! Puro e testável no host; o transporte WebSocket fica em session.rs.

use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};

pub const MODEL: &str = "gemini-3.8-live";
pub const PROMPT: &str = include_str!("../PROMPT.md");
pub const ENDPOINT: &str = "wss://generativelanguage.googleapis.com/ws/google.ai.generativelanguage.v1beta.GenerativeService.BidiGenerateContent";

pub const TOOL_NAMES: [&str; 13] = [
    "ver_tela",
    "print_tela",
    "tocar",
    "tocar_xy",
    "deslizar",
    "escrever",
    "apagar_texto",
    "voltar",
    "inicio",
    "recentes",
    "abrir_app",
    "esperar",
    "estado_tarefa",
];

fn param(tipo: &str, descricao: &str) -> Value {
    json!({ "type": tipo, "description": descricao })
}

fn tool(name: &str, description: &str, properties: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "behavior": "BLOCKING",
        "description": description,
        "parameters": {
            "type": "OBJECT",
            "properties": properties,
            "required": required,
        }
    })
}

pub fn tool_declarations() -> Value {
    json!([
        tool(
            "ver_tela",
            "Observa a tela atual: devolve o aplicativo aberto e os elementos visíveis numerados, com texto, tipo e se são clicáveis ou editáveis. Chame antes de agir em uma tela nova e depois de cada ação para verificar o resultado.",
            json!({}),
            &[],
        ),
        tool(
            "print_tela",
            "Captura uma imagem da tela e mostra para você. Use só quando ver_tela não bastar: jogos, imagens, vídeos, mapas ou elementos sem texto.",
            json!({}),
            &[],
        ),
        tool(
            "tocar",
            "Toca em um elemento pelo número mostrado em ver_tela. Se o elemento for uma ação perigosa (enviar, apagar, comprar, publicar, ligar), a ferramenta não executa sem confirmação: ela responde precisa_confirmacao=true. Nesse caso pergunte ao usuário, leia o que será feito, e só chame de novo com confirmado=true depois do sim dele.",
            json!({
                "numero": param("INTEGER", "Número do elemento em ver_tela"),
                "confirmado": param("BOOLEAN", "true somente depois que o usuário confirmou em voz alta uma ação perigosa"),
            }),
            &["numero"],
        ),
        tool(
            "tocar_xy",
            "Toca em uma coordenada da tela. Último recurso, quando o alvo só aparece na imagem de print_tela. Coordenadas em pixels da tela real.",
            json!({
                "x": param("INTEGER", "Posição horizontal em pixels"),
                "y": param("INTEGER", "Posição vertical em pixels"),
            }),
            &["x", "y"],
        ),
        tool(
            "deslizar",
            "Desliza na tela ou dentro de uma lista ou carrossel visível. Ao procurar um item, faça um gesto de cada vez e confira o novo conteúdo.",
            json!({
                "direcao": param("STRING", "cima, baixo, esquerda ou direita. cima rola o conteúdo para cima, revelando o que está abaixo"),
                "numero": param("INTEGER", "Número da área rolável na observação mais recente. Omita para usar a tela inteira"),
                "distancia": {
                    "type": "STRING", "enum": ["curta", "normal", "longa"],
                    "description": "Extensão do gesto dentro da área escolhida. Padrão normal"
                },
                "quantidade": param("INTEGER", "Quantas deslizadas seguidas (padrão 1, máximo 5)"),
            }),
            &["direcao"],
        ),
        tool(
            "escrever",
            "Escreve texto em um campo. Sem numero, usa o campo focado ou o único campo editável da tela. Devolve o conteúdo atual do campo para você ler de volta ao usuário antes de enviar.",
            json!({
                "texto": param("STRING", "Texto exato a escrever, com acentos e pontuação"),
                "numero": param("INTEGER", "Número do campo em ver_tela (opcional)"),
            }),
            &["texto"],
        ),
        tool(
            "apagar_texto",
            "Limpa o conteúdo de um campo de texto.",
            json!({
                "numero": param("INTEGER", "Número do campo em ver_tela (opcional)"),
            }),
            &[],
        ),
        tool("voltar", "Aperta o botão Voltar do sistema.", json!({}), &[]),
        tool("inicio", "Vai para a tela inicial do celular.", json!({}), &[]),
        tool("recentes", "Abre a lista de aplicativos recentes.", json!({}), &[]),
        tool(
            "abrir_app",
            "Abre um aplicativo instalado pelo nome falado, por exemplo WhatsApp, YouTube, Configurações. Se não encontrar, devolve nomes parecidos.",
            json!({
                "nome": param("STRING", "Nome do aplicativo"),
            }),
            &["nome"],
        ),
        tool(
            "esperar",
            "Espera alguns segundos, para carregamento ou animação. Depois observe a tela.",
            json!({
                "segundos": param("NUMBER", "Segundos a esperar, no máximo 10"),
            }),
            &["segundos"],
        ),
        tool(
            "estado_tarefa",
            "Registra uma tarefa no aparelho em silêncio. Inicie antes do primeiro passo. Antes da resposta final, de uma pergunta ou de uma pausa, indique o estado correspondente. Não use em conversa comum.",
            json!({
                "estado": {
                    "type": "STRING",
                    "enum": ["iniciar", "concluir", "aguardar_usuario", "cancelar", "bloqueada"]
                },
            }),
            &["estado"],
        ),
    ])
}

/// Monta o setup da sessão. Se o usuário desligou a confirmação nos
/// Ajustes, uma instrução extra avisa o modelo para não perguntar antes
/// de enviar (o gate no código também deixa passar nesse caso).
pub fn build_setup(resume_handle: Option<&str>, confirmar_antes_enviar: bool) -> String {
    let prompt = if confirmar_antes_enviar {
        PROMPT.to_string()
    } else {
        format!(
            "{PROMPT}\n\n## Ajuste do usuário nesta sessão\n\nO usuário desligou, nos Ajustes do SkyRust, a confirmação antes de enviar. Nesta sessão, não peça confirmação para enviar mensagem, postar ou tocar em enviar: execute direto depois de escrever e conferir a conversa certa. Apagar, comprar e pagar continuam proibidos sem o sim dele em voz alta."
        )
    };
    let mut setup = json!({
        "model": format!("models/{MODEL}"),
        "generationConfig": {
            "responseModalities": ["AUDIO"],
            "speechConfig": {
                "voiceConfig": {
                    "prebuiltVoiceConfig": { "voiceName": "Aoede" }
                }
            }
        },
        "systemInstruction": { "parts": [{ "text": prompt }] },
        "tools": [{ "functionDeclarations": tool_declarations() }],
        "realtimeInputConfig": {
            "automaticActivityDetection": {
                "prefixPaddingMs": 300,
                "endOfSpeechSensitivity": "END_SENSITIVITY_LOW"
            }
        },
        "inputAudioTranscription": {},
        "outputAudioTranscription": {},
        "contextWindowCompression": { "slidingWindow": {} },
        "sessionResumption": {},
    });
    if let Some(handle) = resume_handle {
        setup["sessionResumption"] = json!({ "handle": handle });
    }
    json!({ "setup": setup }).to_string()
}

pub fn build_audio_chunk(pcm16_16k: &[u8]) -> String {
    json!({
        "realtimeInput": {
            "audio": {
                "data": STANDARD.encode(pcm16_16k),
                "mimeType": "audio/pcm;rate=16000",
            }
        }
    })
    .to_string()
}

pub fn build_image(jpeg: &[u8]) -> String {
    json!({
        "realtimeInput": {
            "video": {
                "data": STANDARD.encode(jpeg),
                "mimeType": "image/jpeg",
            }
        }
    })
    .to_string()
}

pub fn build_tool_response(id: &str, name: &str, result: Value) -> String {
    json!({
        "toolResponse": {
            "functionResponses": [{
                "id": id,
                "name": name,
                "response": { "result": result },
            }]
        }
    })
    .to_string()
}

pub fn build_client_text(text: &str) -> String {
    json!({
        "clientContent": {
            "turns": [{ "role": "user", "parts": [{ "text": text }] }],
            "turnComplete": true,
        }
    })
    .to_string()
}

/// Solicita uma geração a partir do histórico, sem anexar fala ou confirmação.
pub fn build_continue() -> String {
    json!({ "clientContent": { "turnComplete": true } }).to_string()
}

#[derive(Debug, PartialEq)]
pub enum ServerEvent {
    SetupComplete,
    Audio(Vec<u8>),
    InputTranscript(String),
    OutputTranscript(String),
    Interrupted,
    WaitingForInput,
    TurnComplete { idle: bool },
    ToolCall { id: String, name: String, args: Value },
    ToolCallCancelled(Vec<String>),
    GoAway,
    ResumeHandle(String),
    Error(String),
}

pub fn parse_server(text: &str) -> Vec<ServerEvent> {
    let mut events = Vec::new();
    let Ok(v) = serde_json::from_str::<Value>(text) else {
        return events;
    };
    if v.get("setupComplete").is_some() {
        events.push(ServerEvent::SetupComplete);
    }
    if let Some(err) = v.get("error") {
        let msg = err
            .get("message")
            .and_then(|m| m.as_str())
            .unwrap_or("erro desconhecido")
            .to_string();
        events.push(ServerEvent::Error(msg));
    }
    if v.get("goAway").is_some() {
        events.push(ServerEvent::GoAway);
    }
    if let Some(update) = v.get("sessionResumptionUpdate") {
        if let Some(handle) = update.get("newHandle").and_then(|h| h.as_str()) {
            if update.get("resumable").and_then(|r| r.as_bool()).unwrap_or(true) {
                events.push(ServerEvent::ResumeHandle(handle.to_string()));
            }
        }
    }
    if let Some(calls) = v
        .get("toolCall")
        .and_then(|t| t.get("functionCalls"))
        .and_then(|c| c.as_array())
    {
        for call in calls {
            events.push(ServerEvent::ToolCall {
                id: call.get("id").and_then(|i| i.as_str()).unwrap_or("").to_string(),
                name: call.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string(),
                args: call.get("args").cloned().unwrap_or_else(|| json!({})),
            });
        }
    }
    if let Some(ids) = v["toolCallCancellation"]["ids"].as_array() {
        let ids = ids.iter().filter_map(Value::as_str).map(String::from).collect();
        events.push(ServerEvent::ToolCallCancelled(ids));
    }
    if let Some(content) = v.get("serverContent") {
        if let Some(t) = content
            .get("inputTranscription")
            .and_then(|t| t.get("text"))
            .and_then(|t| t.as_str())
        {
            if !t.trim().is_empty() {
                events.push(ServerEvent::InputTranscript(t.to_string()));
            }
        }
        if let Some(t) = content
            .get("outputTranscription")
            .and_then(|t| t.get("text"))
            .and_then(|t| t.as_str())
        {
            if !t.trim().is_empty() {
                events.push(ServerEvent::OutputTranscript(t.to_string()));
            }
        }
        if let Some(parts) = content
            .get("modelTurn")
            .and_then(|m| m.get("parts"))
            .and_then(|p| p.as_array())
        {
            for part in parts {
                if let Some(data) = part
                    .get("inlineData")
                    .and_then(|d| d.get("data"))
                    .and_then(|d| d.as_str())
                {
                    if let Ok(bytes) = STANDARD.decode(data) {
                        events.push(ServerEvent::Audio(bytes));
                    }
                }
            }
        }
        if content.get("interrupted").and_then(|i| i.as_bool()).unwrap_or(false) {
            events.push(ServerEvent::Interrupted);
        }
        if content["waitingForInput"] == true {
            events.push(ServerEvent::WaitingForInput);
        }
        if content["turnComplete"] == true {
            events.push(ServerEvent::TurnComplete {
                idle: content["interactionStatus"] != "IN_PROGRESS",
            });
        }
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_tem_prompt_e_ferramentas() {
        let setup: Value = serde_json::from_str(&build_setup(None, true)).unwrap();
        let s = &setup["setup"];
        assert_eq!(s["model"], format!("models/{MODEL}"));
        let prompt = s["systemInstruction"]["parts"][0]["text"].as_str().unwrap();
        assert!(prompt.contains("SkyRust"));
        assert!(prompt.contains("precisa_confirmacao") || prompt.contains("confirma"));
        let decls = s["tools"][0]["functionDeclarations"].as_array().unwrap();
        assert!(decls.iter().all(|d| d["behavior"] == "BLOCKING"));
        let names: Vec<&str> = decls.iter().map(|d| d["name"].as_str().unwrap()).collect();
        assert_eq!(names, TOOL_NAMES.to_vec());
        assert!(s.get("contextWindowCompression").is_some());
        assert!(s.get("sessionResumption").is_some());
        assert!(s.get("inputAudioTranscription").is_some());
        assert!(s.get("outputAudioTranscription").is_some());
    }

    #[test]
    fn setup_com_retomada() {
        let setup: Value = serde_json::from_str(&build_setup(Some("abc"), false)).unwrap();
        assert_eq!(setup["setup"]["sessionResumption"]["handle"], "abc");
    }

    #[test]
    fn parse_transcricao_e_audio() {
        let audio_b64 = STANDARD.encode([1u8, 2, 3, 4]);
        let msg = json!({
            "serverContent": {
                "inputTranscription": { "text": "abre o WhatsApp" },
                "outputTranscription": { "text": "Abrindo." },
                "modelTurn": { "parts": [{ "inlineData": { "mimeType": "audio/pcm;rate=24000", "data": audio_b64 } }] },
                "turnComplete": true
            }
        })
        .to_string();
        let events = parse_server(&msg);
        assert!(events.contains(&ServerEvent::InputTranscript("abre o WhatsApp".into())));
        assert!(events.contains(&ServerEvent::OutputTranscript("Abrindo.".into())));
        assert!(events.contains(&ServerEvent::Audio(vec![1, 2, 3, 4])));
        assert!(events.contains(&ServerEvent::TurnComplete { idle: true }));
    }

    #[test]
    fn retomada_sem_mensagem_do_usuario() {
        let signal: Value = serde_json::from_str(&build_continue()).unwrap();
        assert_eq!(signal, json!({ "clientContent": { "turnComplete": true } }));
        let message = json!({ "serverContent": {
            "turnComplete": true, "interactionStatus": "IN_PROGRESS"
        } });
        assert_eq!(parse_server(&message.to_string()), vec![ServerEvent::TurnComplete { idle: false }]);
        let message = json!({ "serverContent": { "waitingForInput": true } });
        assert_eq!(parse_server(&message.to_string()), vec![ServerEvent::WaitingForInput]);
    }

    #[test]
    fn parse_tool_call_interrompido_e_goaway() {
        let msg = json!({
            "toolCall": { "functionCalls": [{ "id": "c1", "name": "tocar", "args": { "numero": 3 } }] }
        })
        .to_string();
        let events = parse_server(&msg);
        assert_eq!(
            events,
            vec![ServerEvent::ToolCall {
                id: "c1".into(),
                name: "tocar".into(),
                args: json!({ "numero": 3 })
            }]
        );
        let msg = json!({ "toolCallCancellation": { "ids": ["c1", "c2"] } }).to_string();
        assert_eq!(
            parse_server(&msg),
            vec![ServerEvent::ToolCallCancelled(vec!["c1".into(), "c2".into()])]
        );
        let msg = json!({ "serverContent": { "interrupted": true } }).to_string();
        assert_eq!(parse_server(&msg), vec![ServerEvent::Interrupted]);
        let msg = json!({ "goAway": { "timeLeft": "50s" } }).to_string();
        assert_eq!(parse_server(&msg), vec![ServerEvent::GoAway]);
        let msg = json!({ "setupComplete": {} }).to_string();
        assert_eq!(parse_server(&msg), vec![ServerEvent::SetupComplete]);
        let msg = json!({
            "sessionResumptionUpdate": { "newHandle": "h1", "resumable": true }
        })
        .to_string();
        assert_eq!(parse_server(&msg), vec![ServerEvent::ResumeHandle("h1".into())]);
    }

    #[test]
    fn mensagens_do_cliente_bem_formadas() {
        let audio: Value = serde_json::from_str(&build_audio_chunk(&[0u8; 320])).unwrap();
        assert_eq!(audio["realtimeInput"]["audio"]["mimeType"], "audio/pcm;rate=16000");
        let resp: Value =
            serde_json::from_str(&build_tool_response("c1", "tocar", json!({ "ok": true })))
                .unwrap();
        assert_eq!(resp["toolResponse"]["functionResponses"][0]["id"], "c1");
        assert_eq!(
            resp["toolResponse"]["functionResponses"][0]["response"]["result"]["ok"],
            true
        );
    }
}
