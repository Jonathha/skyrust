//! Benchmark do desenho da interface no host.
//! Uso: cargo run --release --example bench
use skyrust::state::{ActionKind, ActionResult, AppState, ShizukuState, Status, Tab};
use skyrust::ui::{Frame, Renderer};
use std::time::Instant;

fn base(tab: Tab) -> AppState {
    let mut s = AppState {
        has_key: true,
        key_masked: "••••1234".into(),
        shizuku: ShizukuState::Pronto,
        mic_on: true,
        current_app: "com.whatsapp".into(),
        tab,
        status: Status::Ouvindo,
        session_active: true,
        mic_level: 0.72,
        ..Default::default()
    };
    s.say(true, "Abre o WhatsApp e escreve pro João: chego às sete");
    s.say(false, "Abri a conversa do João e escrevi. Posso enviar?");
    for i in 0..7 {
        s.log_action(ActionKind::Tocar, "Tocou em João", "Conversa aberta", ActionResult::Ok, format!("14:4{i}"));
    }
    s
}

fn bench(w: usize, h: usize, tab: Tab, nome: &str) {
    let state = base(tab);
    let mut buf = vec![0u32; w * h];
    let mut renderer = Renderer::new();
    // Aquecimento (cache de fundo/fonte).
    for i in 0..5 {
        let mut frame = Frame::new(&mut buf, w, h, w);
        renderer.draw(&mut frame, &state, i as f32 * 0.033);
    }
    let frames = 60;
    let start = Instant::now();
    let mut checksum = 0u64;
    for i in 0..frames {
        let mut frame = Frame::new(&mut buf, w, h, w);
        let hits = renderer.draw(&mut frame, &state, 1.0 + i as f32 * 0.033);
        checksum = checksum.wrapping_add(hits.len() as u64 + buf[w * h / 2] as u64);
    }
    let total = start.elapsed();
    println!(
        "{w}x{h} {nome}: {:.2} ms/quadro ({} quadros, checksum {checksum})",
        total.as_secs_f64() * 1000.0 / frames as f64,
        frames
    );
}

fn main() {
    for (w, h) in [(720, 1600), (1080, 2400)] {
        bench(w, h, Tab::Agente, "Agente");
        bench(w, h, Tab::Acoes, "Ações");
        bench(w, h, Tab::Ajustes, "Ajustes");
    }
}
