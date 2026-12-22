//! Prévia da interface no host, usando exatamente o mesmo desenho do celular.
//! Uso: cargo run --release --example preview
//! Gera ui-preview.png (Agente), ui-preview-acoes.png e ui-preview-ajustes.png.

use skyrust::state::{
    ActionKind, ActionResult, AppState, ShizukuState, Status, SwipeSpeed, Tab,
};
use skyrust::ui::{Frame, Renderer};

fn render(state: &AppState, path: &str) {
    let (w, h) = (720usize, 1600usize);
    let mut buf = vec![0u32; w * h];
    let mut renderer = Renderer::new();
    {
        let mut frame = Frame::new(&mut buf, w, h, w);
        renderer.draw(&mut frame, state, 2.35);
    }
    let mut bytes = Vec::with_capacity(w * h * 4);
    for p in &buf {
        bytes.push((p & 0xff) as u8);
        bytes.push(((p >> 8) & 0xff) as u8);
        bytes.push(((p >> 16) & 0xff) as u8);
        bytes.push(((p >> 24) & 0xff) as u8);
    }
    let file = std::fs::File::create(path).expect("criar png");
    let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("png header");
    writer.write_image_data(&bytes).expect("png data");
    println!("prévia escrita em {path}");
}

fn base() -> AppState {
    AppState {
        has_key: true,
        key_masked: "••••1234".into(),
        shizuku: ShizukuState::Pronto,
        mic_on: true,
        current_app: "com.whatsapp".into(),
        ..Default::default()
    }
}

fn main() {
    // Aba Agente: ouvindo, com conversa e comandos rápidos.
    let mut agente = base();
    agente.status = Status::Ouvindo;
    agente.session_active = true;
    agente.mic_level = 0.72;
    agente.say(true, "Abre o WhatsApp e escreve pro João: chego às sete");
    agente.say(false, "Abri a conversa do João e escrevi. Posso enviar?");
    agente.log_action(ActionKind::Abrir, "Abriu WhatsApp", "Aplicativo em primeiro plano", ActionResult::Ok, "14:42");
    agente.log_action(ActionKind::Escrever, "Escreveu o texto", "Texto no campo, aguardando envio", ActionResult::Ok, "14:42");
    agente.log_action(ActionKind::Enviar, "Aguardando confirmação: Enviar", "Nada foi executado ainda", ActionResult::Aguardando, "14:42");
    render(&agente, "ui-preview.png");

    // Aba Ações: linha do tempo.
    let mut acoes = base();
    acoes.tab = Tab::Acoes;
    acoes.session_active = true;
    acoes.status = Status::Agindo;
    acoes.log_action(ActionKind::Sistema, "Shizuku conectado", "Controle do celular pronto", ActionResult::Ok, "14:40");
    acoes.log_action(ActionKind::Abrir, "Abriu WhatsApp", "Aplicativo em primeiro plano", ActionResult::Ok, "14:41");
    acoes.log_action(ActionKind::Olhar, "Leu a tela", "42 elementos encontrados", ActionResult::Ok, "14:41");
    acoes.log_action(ActionKind::Tocar, "Tocou em João", "Conversa aberta", ActionResult::Ok, "14:41");
    acoes.log_action(ActionKind::Deslizar, "Deslizou para cima", "Uma vez", ActionResult::Ok, "14:42");
    acoes.log_action(ActionKind::Escrever, "Escreveu o texto", "Texto no campo, aguardando envio", ActionResult::Ok, "14:42");
    acoes.log_action(ActionKind::Enviar, "Aguardando confirmação: Enviar", "Nada foi executado ainda", ActionResult::Aguardando, "14:42");
    render(&acoes, "ui-preview-acoes.png");

    // Aba Ajustes: tudo pronto, preferências ligadas.
    let mut ajustes = base();
    ajustes.tab = Tab::Ajustes;
    ajustes.velocidade = SwipeSpeed::Normal;
    render(&ajustes, "ui-preview-ajustes.png");
}
