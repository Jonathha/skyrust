//! Retomada de uma tarefa na sessão Live. O objetivo e os resultados já
//! estão no histórico do modelo. O app só decide se deve solicitar outro turno.

#[derive(Default, PartialEq)]
enum Phase {
    #[default]
    Idle,
    Pending,
    Prompted,
    Paused,
}

#[derive(Default)]
pub struct Task {
    phase: Phase,
    actions: u32,
    automatic: bool,
}

impl Task {
    pub fn update(&mut self, state: &str) -> bool {
        match state {
            "iniciar" => {
                // Repetir "iniciar" não é progresso nem libera outra retomada.
                if self.phase == Phase::Idle {
                    self.phase = Phase::Pending;
                }
            }
            "concluir" | "aguardar_usuario" | "cancelar" | "bloqueada" => self.pause(),
            _ => {
                self.pause();
                return false;
            }
        }
        true
    }

    pub fn before_tool(&mut self, name: &str) {
        if self.phase == Phase::Paused {
            return;
        }
        self.actions += 1;
        // Leituras e esperas sozinhas não iniciam trabalho nem justificam
        // outra chamada automática sem uma nova ação no aparelho.
        if !matches!(name, "ver_tela" | "print_tela" | "esperar") {
            self.phase = Phase::Pending;
        }
    }

    pub fn pause(&mut self) {
        self.phase = Phase::Paused;
    }

    pub fn resume_if_pending(&mut self) -> bool {
        if self.phase != Phase::Pending || self.actions >= 25 {
            return false;
        }
        self.phase = Phase::Prompted;
        self.automatic = true;
        true
    }

    pub fn automatic(&self) -> bool {
        self.automatic
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retoma_uma_vez_por_avanco_sem_repetir_leituras() {
        let mut task = Task::default();
        assert!(!task.resume_if_pending());
        task.before_tool("ver_tela");
        assert!(!task.resume_if_pending());
        assert!(task.update("iniciar"));
        assert!(task.resume_if_pending());
        assert!(task.automatic());
        task.update("iniciar");
        task.before_tool("ver_tela");
        task.before_tool("esperar");
        assert!(!task.resume_if_pending());
        task.before_tool("deslizar");
        task.before_tool("ver_tela");
        assert!(task.resume_if_pending());
        assert!(!task.resume_if_pending());
    }

    #[test]
    fn encerramento_pergunta_e_cancelamento_suspendem_retomada() {
        for end in ["concluir", "aguardar_usuario", "cancelar", "bloqueada", "inválido"] {
            let mut task = Task::default();
            task.before_tool("abrir_app");
            task.update(end);
            task.before_tool("deslizar");
            assert!(!task.resume_if_pending());
        }
    }

    #[test]
    fn respeita_limite_da_tarefa() {
        let mut task = Task::default();
        for _ in 0..24 {
            task.before_tool("deslizar");
            assert!(task.resume_if_pending());
        }
        task.before_tool("tocar");
        assert!(!task.resume_if_pending());
    }
}
