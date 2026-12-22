//! Estado compartilhado entre a interface, a sessão Gemini e o controle
//! do celular via Shizuku. Sem dependência de Android: a mesma estrutura
//! alimenta a prévia no host.

use std::sync::{Mutex, OnceLock};
use tokio::sync::mpsc::UnboundedSender;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Pronto,
    Conectando,
    Ouvindo,
    Agindo,
    Falando,
    Erro,
}

impl Status {
    pub fn label(&self) -> &'static str {
        match self {
            Status::Pronto => "Pronto",
            Status::Conectando => "Conectando",
            Status::Ouvindo => "Ouvindo você",
            Status::Agindo => "Agindo",
            Status::Falando => "Falando",
            Status::Erro => "Algo deu errado",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Agente,
    Acoes,
    Ajustes,
}

impl Tab {
    pub fn index(&self) -> usize {
        match self {
            Tab::Agente => 0,
            Tab::Acoes => 1,
            Tab::Ajustes => 2,
        }
    }
}

/// Estado real do Shizuku no aparelho, detectado pelo Rust via JNI.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ShizukuState {
    NaoInstalado,
    Desligado,
    SemPermissao,
    Pronto,
}

impl ShizukuState {
    pub fn label(&self) -> &'static str {
        match self {
            ShizukuState::NaoInstalado => "Shizuku não instalado",
            ShizukuState::Desligado => "Shizuku desligado",
            ShizukuState::SemPermissao => "Falta sua permissão",
            ShizukuState::Pronto => "Shizuku pronto",
        }
    }
    pub fn detail(&self) -> &'static str {
        match self {
            ShizukuState::NaoInstalado => "Instale o Shizuku para eu controlar o celular",
            ShizukuState::Desligado => "Abra o Shizuku e ligue o serviço dele",
            ShizukuState::SemPermissao => "Toque em Permitir e aceite no Shizuku",
            ShizukuState::Pronto => "Controle do celular liberado",
        }
    }
    /// Decide o estado a partir dos sinais reais do aparelho.
    pub fn from_signals(installed: bool, binder_alive: bool, permission_granted: bool) -> Self {
        if !installed {
            ShizukuState::NaoInstalado
        } else if !binder_alive {
            ShizukuState::Desligado
        } else if !permission_granted {
            ShizukuState::SemPermissao
        } else {
            ShizukuState::Pronto
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SwipeSpeed {
    Lenta,
    Normal,
    Rapida,
}

impl SwipeSpeed {
    pub fn label(&self) -> &'static str {
        match self {
            SwipeSpeed::Lenta => "Lenta",
            SwipeSpeed::Normal => "Normal",
            SwipeSpeed::Rapida => "Rápida",
        }
    }
    pub fn duration_ms(&self) -> i32 {
        match self {
            SwipeSpeed::Lenta => 680,
            SwipeSpeed::Normal => 430,
            SwipeSpeed::Rapida => 260,
        }
    }
    pub fn from_index(i: u8) -> Self {
        match i {
            0 => SwipeSpeed::Lenta,
            2 => SwipeSpeed::Rapida,
            _ => SwipeSpeed::Normal,
        }
    }
    pub fn index(&self) -> u8 {
        match self {
            SwipeSpeed::Lenta => 0,
            SwipeSpeed::Normal => 1,
            SwipeSpeed::Rapida => 2,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ActionKind {
    Abrir,
    Tocar,
    Deslizar,
    Escrever,
    Enviar,
    Voltar,
    Olhar,
    Print,
    Esperar,
    Sistema,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ActionResult {
    Ok,
    Aguardando,
    Erro,
}

#[derive(Clone, Debug)]
pub struct ActionEntry {
    pub kind: ActionKind,
    pub title: String,
    pub detail: String,
    pub result: ActionResult,
    pub time_label: String,
}

#[derive(Clone, Debug)]
pub struct Confirmation {
    pub title: String,
    pub detail: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UiAction {
    FalarParar,
    Aba(u8),
    ComandoRapido(u8),
    ColarChave,
    PegarChave,
    ApagarChave,
    ShizukuPermitir,
    ShizukuAbrir,
    Microfone,
    ConfirmarSim,
    ConfirmarNao,
    ToggleConfirmar,
    Velocidade(u8),
    ToggleTranscricao,
    TentarDeNovo,
    IrAjustes,
}

#[derive(Clone, Copy, Debug)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub rect: Rect,
    pub action: UiAction,
}

pub enum SessionCmd {
    /// Texto enviado ao modelo como se o usuário tivesse falado.
    Text(String),
    Stop,
}

#[derive(Clone)]
pub struct AppState {
    pub status: Status,
    pub status_detail: String,
    pub session_active: bool,
    pub mic_level: f32,
    pub out_level: f32,
    pub tab: Tab,
    /// (é o usuário, texto)
    pub transcript: Vec<(bool, String)>,
    pub actions: Vec<ActionEntry>,
    pub has_key: bool,
    pub key_masked: String,
    pub shizuku: ShizukuState,
    pub mic_on: bool,
    pub confirmation: Option<Confirmation>,
    pub hits: Vec<Hit>,
    pub pressed: Option<UiAction>,
    pub session_cmd: Option<UnboundedSender<SessionCmd>>,
    pub current_app: String,
    // Ajustes persistidos.
    pub confirmar_antes_enviar: bool,
    pub velocidade: SwipeSpeed,
    pub mostrar_transcricao: bool,
    // Rolagem de cada área (pixels de desenho).
    pub scroll_conversa: f32,
    pub scroll_acoes: f32,
    pub scroll_ajustes: f32,
}

impl Default for AppState {
    fn default() -> Self {
        AppState {
            status: Status::Pronto,
            status_detail: String::new(),
            session_active: false,
            mic_level: 0.0,
            out_level: 0.0,
            tab: Tab::Agente,
            transcript: Vec::new(),
            actions: Vec::new(),
            has_key: false,
            key_masked: String::new(),
            shizuku: ShizukuState::Desligado,
            mic_on: false,
            confirmation: None,
            hits: Vec::new(),
            pressed: None,
            session_cmd: None,
            current_app: String::new(),
            confirmar_antes_enviar: true,
            velocidade: SwipeSpeed::Normal,
            mostrar_transcricao: true,
            scroll_conversa: 0.0,
            scroll_acoes: 0.0,
            scroll_ajustes: 0.0,
        }
    }
}

impl AppState {
    pub fn setup_complete(&self) -> bool {
        self.has_key && self.shizuku == ShizukuState::Pronto && self.mic_on
    }

    pub fn log_action(
        &mut self,
        kind: ActionKind,
        title: impl Into<String>,
        detail: impl Into<String>,
        result: ActionResult,
        time_label: impl Into<String>,
    ) {
        self.actions.push(ActionEntry {
            kind,
            title: title.into(),
            detail: detail.into(),
            result,
            time_label: time_label.into(),
        });
        if self.actions.len() > 60 {
            let excess = self.actions.len() - 60;
            self.actions.drain(..excess);
        }
        self.scroll_acoes = 0.0;
    }

    pub fn say(&mut self, is_user: bool, chunk: &str) {
        let chunk = chunk.trim();
        if chunk.is_empty() {
            return;
        }
        if let Some(last) = self.transcript.last_mut() {
            if last.0 == is_user {
                if !last.1.ends_with(' ') && !chunk.starts_with(|c: char| ".,!?;:".contains(c)) {
                    last.1.push(' ');
                }
                last.1.push_str(chunk);
                if last.1.chars().count() > 400 {
                    let tail: String =
                        last.1.chars().skip(last.1.chars().count() - 400).collect();
                    last.1 = format!("…{tail}");
                }
                return;
            }
        }
        self.transcript.push((is_user, chunk.to_string()));
        if self.transcript.len() > 24 {
            let excess = self.transcript.len() - 24;
            self.transcript.drain(..excess);
        }
        self.scroll_conversa = 0.0;
    }

    pub fn set_status(&mut self, status: Status, detail: impl Into<String>) {
        self.status = status;
        self.status_detail = detail.into();
    }
}

pub fn global() -> &'static Mutex<AppState> {
    static STATE: OnceLock<Mutex<AppState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(AppState::default()))
}

/// Trava do estado que se recupera se alguma thread entrar em panic
/// segurando a trava. Com lock().unwrap(), um panic envenenava a trava
/// e todos os próximos acessos derrubavam o processo em cascata.
/// Trava genérica que se recupera de envenenamento por panic.
pub fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

pub fn lock_state() -> std::sync::MutexGuard<'static, AppState> {
    match global().lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// Retrato do estado para desenhar sem segurar a trava durante o quadro.
pub fn snapshot() -> AppState {
    lock_state().clone()
}

impl AppState {
    /// Impressão digital barata do que a interface mostra. O loop só
    /// redesenha quando isto muda (ou há animação viva), em vez de
    /// desenhar a tela inteira a cada 16 ms sem necessidade.
    pub fn fingerprint(&self) -> u64 {
        fn mix(key: &mut u64, bytes: &[u8]) {
            for b in bytes {
                *key ^= *b as u64;
                *key = key.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        let mut key: u64 = 0xcbf2_9ce4_8422_2325;
        mix(&mut key, &[self.status as u8, self.tab.index() as u8]);
        mix(&mut key, self.status_detail.as_bytes());
        mix(&mut key, &[
            self.session_active as u8,
            self.has_key as u8,
            self.shizuku as u8,
            self.mic_on as u8,
            self.confirmar_antes_enviar as u8,
            self.velocidade.index(),
            self.mostrar_transcricao as u8,
        ]);
        if let Some(pressed) = self.pressed {
            mix(&mut key, format!("{pressed:?}").as_bytes());
        }
        mix(&mut key, self.key_masked.as_bytes());
        mix(&mut key, self.current_app.as_bytes());
        if let Some(conf) = &self.confirmation {
            mix(&mut key, conf.title.as_bytes());
            mix(&mut key, conf.detail.as_bytes());
        }
        mix(&mut key, &self.transcript.len().to_le_bytes());
        if let Some((is_user, text)) = self.transcript.last() {
            mix(&mut key, &[*is_user as u8]);
            mix(&mut key, text.as_bytes());
        }
        mix(&mut key, &self.actions.len().to_le_bytes());
        if let Some(last) = self.actions.last() {
            mix(&mut key, last.title.as_bytes());
            mix(&mut key, last.detail.as_bytes());
            mix(&mut key, &[last.result as u8]);
        }
        for scroll in [self.scroll_conversa, self.scroll_acoes, self.scroll_ajustes] {
            mix(&mut key, &(scroll as i32).to_le_bytes());
        }
        key
    }
}

/// Tamanho do buffer de desenho: largura limitada a 720 px para
/// qualquer Android fraco desenhar leve; o compositor amplia para a
/// tela. Telas menores desenham 1:1.
pub fn buffer_size(native_w: i32, native_h: i32) -> (i32, i32) {
    if native_w <= 0 || native_h <= 0 {
        return (0, 0);
    }
    let w = native_w.min(720);
    let h = ((native_h as i64 * w as i64) / native_w as i64).max(1) as i32;
    (w, h)
}

/// Converte toque da tela real para coordenadas do buffer de desenho.
pub fn map_touch(x: f32, y: f32, native: (i32, i32), buffer: (i32, i32)) -> (f32, f32) {
    if native.0 <= 0 || native.1 <= 0 || buffer.0 <= 0 || buffer.1 <= 0 {
        return (x, y);
    }
    (
        x * buffer.0 as f32 / native.0 as f32,
        y * buffer.1 as f32 / native.1 as f32,
    )
}

/// Decide se vale redesenhar: janela válida e app retomado sempre;
/// depois disso, só com mudança visível, animação viva ou pedido
/// explícito — e nunca acima de ~30 quadros por segundo.
pub fn frame_due(
    window_ok: bool,
    resumed: bool,
    forced: bool,
    changed: bool,
    animating: bool,
    since_last_ms: u64,
) -> bool {
    if !window_ok || !resumed {
        return false;
    }
    if forced {
        return true;
    }
    (changed || animating) && since_last_ms >= 33
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn estados_do_shizuku() {
        assert_eq!(
            ShizukuState::from_signals(false, false, false),
            ShizukuState::NaoInstalado
        );
        assert_eq!(
            ShizukuState::from_signals(true, false, false),
            ShizukuState::Desligado
        );
        assert_eq!(
            ShizukuState::from_signals(true, true, false),
            ShizukuState::SemPermissao
        );
        assert_eq!(
            ShizukuState::from_signals(true, true, true),
            ShizukuState::Pronto
        );
    }

    #[test]
    fn fingerprint_muda_com_estado_visivel() {
        let mut a = AppState::default();
        let base = a.fingerprint();
        a.tab = Tab::Ajustes;
        assert_ne!(a.fingerprint(), base);
        let mut b = AppState::default();
        b.say(true, "oi");
        assert_ne!(b.fingerprint(), base);
        // Nível de voz não entra: quem anima é o estado de sessão.
        let mut c = AppState::default();
        c.mic_level = 0.9;
        assert_eq!(c.fingerprint(), base);
    }

    #[test]
    fn buffer_limitado_e_toque_mapeado() {
        assert_eq!(buffer_size(720, 1600), (720, 1600));
        assert_eq!(buffer_size(1080, 2400), (720, 1600));
        assert_eq!(buffer_size(1440, 3120), (720, 1560));
        assert_eq!(buffer_size(480, 800), (480, 800));
        assert_eq!(buffer_size(0, 0), (0, 0));
        let (x, y) = map_touch(540.0, 1200.0, (1080, 2400), (720, 1600));
        assert!((x - 360.0).abs() < 0.01 && (y - 800.0).abs() < 0.01);
        let (x, y) = map_touch(100.0, 200.0, (720, 1600), (720, 1600));
        assert_eq!((x, y), (100.0, 200.0));
    }

    #[test]
    fn ritmo_de_quadros() {
        // Sem janela ou pausado: nunca desenha.
        assert!(!frame_due(false, true, true, true, true, 1000));
        assert!(!frame_due(true, false, true, true, true, 1000));
        // Forçado (volta do segundo plano): desenha já.
        assert!(frame_due(true, true, true, false, false, 0));
        // Parado sem mudança: não redesenha.
        assert!(!frame_due(true, true, false, false, false, 1000));
        // Mudança ou animação respeita o teto de ~30fps.
        assert!(!frame_due(true, true, false, true, false, 10));
        assert!(frame_due(true, true, false, true, false, 33));
        assert!(frame_due(true, true, false, false, true, 50));
    }

    #[test]
    fn velocidade_do_deslize() {
        assert!(SwipeSpeed::Lenta.duration_ms() > SwipeSpeed::Normal.duration_ms());
        assert!(SwipeSpeed::Normal.duration_ms() > SwipeSpeed::Rapida.duration_ms());
        assert_eq!(SwipeSpeed::from_index(9), SwipeSpeed::Normal);
    }
}
