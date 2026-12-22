//! Regras puras das ferramentas: gate de confirmação, filtro de elementos
//! da tela, casamento de nome de aplicativo e caminho do deslize.
//! Tudo testável no host, sem Android.

/// Remove acentos e baixa a caixa para comparar textos da tela.
pub fn normalize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let c = match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' | 'Á' | 'À' | 'Â' | 'Ã' | 'Ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' | 'É' | 'È' | 'Ê' | 'Ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' | 'Í' | 'Ì' | 'Î' | 'Ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' | 'Ó' | 'Ò' | 'Ô' | 'Õ' | 'Ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' | 'Ú' | 'Ù' | 'Û' | 'Ü' => 'u',
            'ç' | 'Ç' => 'c',
            'ñ' | 'Ñ' => 'n',
            other => other,
        };
        for lc in c.to_lowercase() {
            out.push(lc);
        }
    }
    out.trim().to_string()
}

/// Enviar/postar: o ajuste "Confirmar antes de enviar" pode liberar.
const SEND_LIKE: &[&str] = &["enviar", "send", "postar", "publicar", "publish"];

/// Apagar/comprar/ligar: confirmação obrigatória, ajuste nenhum libera.
const DANGEROUS: &[&str] = &[
    "apagar",
    "excluir",
    "deletar",
    "delete",
    "remover",
    "comprar",
    "pagar",
    "confirmar pedido",
    "finalizar compra",
    "ligar",
    "chamar",
    "sair da conta",
    "excluir conta",
    "desinstalar",
    "transferir",
    "confirmar pagamento",
];

fn matches_any(label: &str, keywords: &[&str]) -> bool {
    let n = normalize(label);
    if n.is_empty() {
        return false;
    }
    keywords.iter().any(|kw| {
        if kw.contains(' ') {
            return n.contains(kw);
        }
        // Casa a palavra inteira ou o começo dela (enviar, enviando, envia),
        // sem casar o meio de outra palavra (desligar não é ligar).
        n.split(|c: char| !c.is_alphanumeric())
            .any(|word| word == *kw || (kw.len() >= 5 && word.starts_with(kw)))
    })
}

pub fn is_dangerous(label: &str) -> bool {
    matches_any(label, SEND_LIKE) || matches_any(label, DANGEROUS)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Gate {
    Allow,
    NeedsConfirmation,
}

/// Gate de confirmação aplicado no código, antes de tocar.
/// `confirmar_ativo` é o ajuste do usuário: desligado, libera só
/// enviar/postar. Apagar, comprar, pagar, ligar e afins pedem o "sim"
/// sempre, como a interface e o prompt prometem.
pub fn gate(label: &str, confirmado: bool, confirmar_ativo: bool) -> Gate {
    if confirmado {
        return Gate::Allow;
    }
    if matches_any(label, DANGEROUS) {
        return Gate::NeedsConfirmation;
    }
    if confirmar_ativo && matches_any(label, SEND_LIKE) {
        return Gate::NeedsConfirmation;
    }
    Gate::Allow
}

#[derive(Clone, Debug, Default)]
pub struct Element {
    pub text: String,
    pub desc: String,
    pub class: String,
    pub clickable: bool,
    pub editable: bool,
    pub scrollable: bool,
    pub password: bool,
    pub visible: bool,
    pub focused: bool,
    pub resource_id: String,
    pub bounds: [i32; 4],
}

impl Element {
    pub fn label(&self) -> &str {
        if !self.text.trim().is_empty() {
            self.text.trim()
        } else {
            self.desc.trim()
        }
    }
    fn useful(&self) -> bool {
        self.visible
            && self.bounds[2] > self.bounds[0]
            && self.bounds[3] > self.bounds[1]
            && (!self.label().is_empty() || self.clickable || self.editable || self.scrollable)
    }
    fn score(&self) -> i32 {
        let mut s = 0;
        if self.editable {
            s += 40;
        }
        if self.clickable {
            s += 30;
        }
        if !self.label().is_empty() {
            s += 20;
        }
        if self.scrollable {
            s += 5;
        }
        s
    }
}

/// Filtra, remove duplicados e limita a lista que vai para o modelo,
/// mantendo a ordem de leitura da tela (cima para baixo, esquerda para direita).
/// Devolve também o índice original de cada elemento, para o controle
/// guardar a referência real do nó correspondente.
pub fn compact_with_indices(elements: Vec<Element>, max: usize) -> Vec<(usize, Element)> {
    let mut kept: Vec<(usize, Element)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (i, el) in elements.into_iter().enumerate().filter(|(_, e)| e.useful()) {
        let key = (el.bounds, el.label().to_string(), el.clickable, el.scrollable);
        if seen.insert(key) {
            kept.push((i, el));
        }
    }
    if kept.len() > max {
        // Preserve as áreas que podem receber o deslize, mesmo em listas cheias.
        kept.sort_by_key(|(_, e)| (!e.scrollable, -e.score()));
        kept.truncate(max);
        kept.sort_by_key(|(i, _)| *i);
    }
    kept
}

pub fn compact_elements(elements: Vec<Element>, max: usize) -> Vec<Element> {
    compact_with_indices(elements, max).into_iter().map(|(_, e)| e).collect()
}

/// Menor elemento que contém o ponto (o alvo real de um toque xy).
/// Sem isto, tocar_xy furava o gate de confirmação do tocar.
pub fn element_at<'a>(elements: &'a [Element], x: f32, y: f32) -> Option<&'a Element> {
    elements
        .iter()
        .filter(|e| {
            x >= e.bounds[0] as f32
                && x <= e.bounds[2] as f32
                && y >= e.bounds[1] as f32
                && y <= e.bounds[3] as f32
        })
        .min_by_key(|e| {
            (e.bounds[2] - e.bounds[0]).max(0) as i64 * (e.bounds[3] - e.bounds[1]).max(0) as i64
        })
}

/// Casa o nome falado com um aplicativo instalado.
/// Devolve o pacote, ou sugestões parecidas quando não acha.
pub fn match_app(query: &str, apps: &[(String, String)]) -> Result<String, Vec<String>> {
    let q = normalize(query);
    if q.is_empty() {
        return Err(Vec::new());
    }
    // 1) igualdade, 2) começa com, 3) contém, 4) todas as palavras contidas.
    for pass in 0..4 {
        for (label, pkg) in apps {
            let l = normalize(label);
            let hit = match pass {
                0 => l == q,
                1 => l.starts_with(&q),
                2 => l.contains(&q),
                _ => q.split_whitespace().all(|w| l.contains(w)),
            };
            if hit {
                return Ok(pkg.clone());
            }
        }
    }
    let mut suggestions: Vec<String> = apps
        .iter()
        .filter(|(label, _)| {
            let l = normalize(label);
            q.split_whitespace().any(|w| w.len() >= 3 && l.contains(w))
        })
        .map(|(label, _)| label.clone())
        .collect();
    suggestions.truncate(6);
    Err(suggestions)
}

/// Pontos de um deslize com curva leve, como um dedo de verdade.
pub fn swipe_points(direction: &str, w: f32, h: f32) -> Vec<(f32, f32)> {
    let (cx, cy) = (w / 2.0, h / 2.0);
    let (dx, dy) = match normalize(direction).as_str() {
        "baixo" | "down" => (0.0, h * 0.55),
        "esquerda" | "left" => (-w * 0.7, 0.0),
        "direita" | "right" => (w * 0.7, 0.0),
        _ => (0.0, -h * 0.55), // cima: rola o conteúdo para cima
    };
    let start = (cx - dx / 2.0, cy - dy / 2.0);
    let end = (cx + dx / 2.0, cy + dy / 2.0);
    // Ponto de controle deslocado para a curva não ser uma reta de robô.
    let ctrl = (cx + dy * 0.04, cy - dx * 0.04);
    let mut pts = Vec::with_capacity(17);
    for i in 0..=16 {
        let t = i as f32 / 16.0;
        let e = t * t * (3.0 - 2.0 * t); // suaviza começo e fim
        let x = (1.0 - e) * (1.0 - e) * start.0 + 2.0 * (1.0 - e) * e * ctrl.0 + e * e * end.0;
        let y = (1.0 - e) * (1.0 - e) * start.1 + 2.0 * (1.0 - e) * e * ctrl.1 + e * e * end.1;
        pts.push((x, y));
    }
    pts
}

/// Pontos inicial e final do deslize, para a primitiva de gesto do Shizuku
/// interpolar o caminho com curva e duração naturais.
pub fn swipe_endpoints(direction: &str, w: f32, h: f32) -> ((f32, f32), (f32, f32)) {
    let pts = swipe_points(direction, w, h);
    (*pts.first().unwrap(), *pts.last().unwrap())
}

/// Limita o gesto à parte visível da lista ou do carrossel escolhido.
pub fn swipe_in_area(
    direction: &str,
    (w, h): (f32, f32),
    target: Option<&Element>,
    distance: &str,
    touch_slop: f32,
) -> Result<((f32, f32), (f32, f32)), String> {
    let horizontal = match normalize(direction).as_str() {
        "cima" | "baixo" | "up" | "down" => false,
        "esquerda" | "direita" | "left" | "right" => true,
        _ => return Err(format!("direção desconhecida: {direction}")),
    };
    let (left, top, right, bottom) = if let Some(el) = target {
        if !el.visible || !el.scrollable || el.password {
            return Err("indique uma área rolável da última observação".into());
        }
        let [l, t, r, b] = el.bounds;
        ((l as f32).max(0.0), (t as f32).max(0.0), (r as f32).min(w), (b as f32).min(h))
    } else {
        (0.0, 0.0, w, h)
    };
    let (width, height) = (right - left, bottom - top);
    let ((x1, y1), (x2, y2)) = swipe_endpoints(direction, width, height);
    let (along, across) = if horizontal { (width, height) } else { (height, width) };
    let normal = (x2 - x1).abs() + (y2 - y1).abs();
    let travel = match distance {
        "curta" => normal * 0.5,
        "normal" => normal,
        "longa" => along * 0.8,
        _ => return Err(format!("distância desconhecida: {distance}")),
    };
    // Evita que o Android interprete um deslize curto como toque. A curva
    // perpendicular do serviço desvia no máximo 0,045 * percurso / 2.
    if along <= 0.0 || travel <= touch_slop || across <= travel * 0.045 {
        return Err("área visível pequena demais para deslizar".into());
    }
    let (cx, cy) = (left + width / 2.0, top + height / 2.0);
    let factor = travel / normal / 2.0;
    let (dx, dy) = ((x2 - x1) * factor, (y2 - y1) * factor);
    Ok(((cx - dx, cy - dy), (cx + dx, cy + dy)))
}

/// Decodifica as entidades XML que o uiautomator emite nos atributos.
fn xml_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let tail = &rest[pos..];
        let Some(end) = tail.find(';') else {
            out.push_str(tail);
            return out;
        };
        let entity = &tail[1..end];
        match entity {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                if let Ok(n) = u32::from_str_radix(&entity[2..], 16) {
                    if let Some(c) = char::from_u32(n) {
                        out.push(c);
                    }
                }
            }
            _ if entity.starts_with('#') => {
                if let Ok(n) = entity[1..].parse::<u32>() {
                    if let Some(c) = char::from_u32(n) {
                        out.push(c);
                    }
                }
            }
            _ => {
                out.push('&');
                out.push_str(entity);
                out.push(';');
            }
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

fn attr<'a>(tag: &'a str, name: &str) -> Option<String> {
    let needle = format!(" {name}=\"");
    let start = tag.find(&needle)? + needle.len();
    let end = tag[start..].find('"')? + start;
    Some(xml_unescape(&tag[start..end]))
}

fn parse_bounds(raw: &str) -> [i32; 4] {
    let nums: Vec<i32> = raw
        .split(|c: char| !c.is_ascii_digit() && c != '-')
        .filter(|p| !p.is_empty() && *p != "-")
        .filter_map(|p| p.parse().ok())
        .collect();
    if nums.len() == 4 {
        [nums[0], nums[1], nums[2], nums[3]]
    } else {
        [0, 0, 0, 0]
    }
}

/// Lê o XML do `uiautomator dump` (controle via Shizuku).
/// Devolve o pacote em primeiro plano e os elementos crus, na ordem da tela.
/// Conteúdo de campo de senha nunca é devolvido.
pub fn parse_uiautomator(xml: &str) -> (String, Vec<Element>) {
    let mut package = String::new();
    let mut elements = Vec::new();
    let mut rest = xml;
    while let Some(pos) = rest.find("<node ") {
        let tail = &rest[pos..];
        let Some(end) = tail.find('>') else { break };
        let tag = &tail[..end];
        rest = &tail[end..];
        let pkg = attr(tag, "package").unwrap_or_default();
        if package.is_empty() && !pkg.is_empty() {
            package = pkg;
        }
        let class = attr(tag, "class").unwrap_or_default();
        let password = attr(tag, "password").as_deref() == Some("true");
        let text = if password {
            String::new()
        } else {
            attr(tag, "text").unwrap_or_default()
        };
        let bounds = parse_bounds(&attr(tag, "bounds").unwrap_or_default());
        let editable = class.contains("EditText") || class.contains("AutoCompleteTextView");
        elements.push(Element {
            text,
            desc: attr(tag, "content-desc").unwrap_or_default(),
            class,
            clickable: attr(tag, "clickable").as_deref() == Some("true"),
            editable,
            scrollable: attr(tag, "scrollable").as_deref() == Some("true"),
            password,
            visible: bounds[2] > bounds[0] && bounds[3] > bounds[1],
            focused: attr(tag, "focused").as_deref() == Some("true"),
            resource_id: attr(tag, "resource-id").unwrap_or_default(),
            bounds,
        });
        if elements.len() > 1500 {
            break;
        }
    }
    (package, elements)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_bloqueia_enviar_sem_confirmacao() {
        assert_eq!(gate("Enviar", false, true), Gate::NeedsConfirmation);
        assert_eq!(gate("Enviar mensagem", false, true), Gate::NeedsConfirmation);
        assert_eq!(gate("Apagar conversa", false, true), Gate::NeedsConfirmation);
        assert_eq!(gate("Comprar agora", false, true), Gate::NeedsConfirmation);
        assert_eq!(gate("Excluir", false, true), Gate::NeedsConfirmation);
        assert_eq!(gate("Pagar", false, true), Gate::NeedsConfirmation);
    }

    #[test]
    fn gate_libera_com_confirmacao_e_acoes_comuns() {
        assert_eq!(gate("Enviar", true, true), Gate::Allow);
        assert_eq!(gate("Abrir conversa", false, true), Gate::Allow);
        assert_eq!(gate("Pesquisar", false, true), Gate::Allow);
        assert_eq!(gate("Voltar", false, true), Gate::Allow);
        assert_eq!(gate("", false, true), Gate::Allow);
    }

    #[test]
    fn normalize_tira_acento_e_caixa() {
        assert_eq!(normalize("Configurações"), "configuracoes");
        assert_eq!(normalize("  MÚSICA "), "musica");
    }

    fn el(text: &str, clickable: bool, bounds: [i32; 4]) -> Element {
        Element {
            text: text.into(),
            clickable,
            visible: true,
            bounds,
            ..Default::default()
        }
    }

    #[test]
    fn compact_remove_inuteis_e_duplicados() {
        let els = vec![
            el("Enviar", true, [0, 0, 100, 50]),
            el("Enviar", true, [0, 0, 100, 50]), // duplicado
            el("", false, [0, 60, 100, 110]),    // sem texto e sem ação
            el("Mensagem", false, [0, 120, 100, 170]),
            Element { visible: false, ..el("Oculto", true, [0, 180, 100, 230]) },
        ];
        let out = compact_elements(els, 120);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].label(), "Enviar");
        assert_eq!(out[1].label(), "Mensagem");
    }

    #[test]
    fn compact_respeita_teto_e_mantem_clicaveis() {
        let mut els = Vec::new();
        for i in 0..200 {
            els.push(el(&format!("Item {i}"), i % 10 == 0, [0, i * 10, 100, i * 10 + 9]));
        }
        let out = compact_elements(els, 120);
        assert_eq!(out.len(), 120);
        assert!(out.iter().filter(|e| e.clickable).count() >= 20);
    }

    #[test]
    fn match_app_com_acento_e_parcial() {
        let apps = vec![
            ("Configurações".to_string(), "com.android.settings".to_string()),
            ("WhatsApp".to_string(), "com.whatsapp".to_string()),
            ("YouTube".to_string(), "com.google.android.youtube".to_string()),
        ];
        assert_eq!(match_app("configuracoes", &apps).unwrap(), "com.android.settings");
        assert_eq!(match_app("whats", &apps).unwrap(), "com.whatsapp");
        assert_eq!(match_app("YouTube", &apps).unwrap(), "com.google.android.youtube");
        assert!(match_app("spotify", &apps).is_err());
    }

    #[test]
    fn swipe_vai_na_direcao_certa() {
        let up = swipe_points("cima", 720.0, 1600.0);
        assert!(up.first().unwrap().1 > up.last().unwrap().1);
        let down = swipe_points("baixo", 720.0, 1600.0);
        assert!(down.first().unwrap().1 < down.last().unwrap().1);
        let left = swipe_points("esquerda", 720.0, 1600.0);
        assert!(left.first().unwrap().0 > left.last().unwrap().0);
    }

    #[test]
    fn gate_respeita_ajuste_desligado() {
        assert_eq!(gate("Enviar", false, false), Gate::Allow);
        assert_eq!(gate("Publicar", false, false), Gate::Allow);
        // Apagar/comprar continuam pedindo o sim mesmo com o ajuste desligado.
        assert_eq!(gate("Apagar", false, false), Gate::NeedsConfirmation);
        assert_eq!(gate("Comprar", false, false), Gate::NeedsConfirmation);
        assert_eq!(gate("Apagar", true, false), Gate::Allow);
    }

    #[test]
    fn parse_xml_do_uiautomator() {
        let xml = r#"<?xml version='1.0' encoding='UTF-8' standalone='yes' ?>
<hierarchy rotation="0">
<node index="0" text="" resource-id="" class="android.widget.FrameLayout" package="com.whatsapp" content-desc="" clickable="false" scrollable="false" focused="false" password="false" bounds="[0,0][720,1600]">
<node index="0" text="João &amp; Maria" resource-id="com.whatsapp:id/conversation_contact_name" class="android.widget.TextView" package="com.whatsapp" content-desc="" clickable="false" scrollable="false" focused="false" password="false" bounds="[90,60][520,120]" />
<node index="1" text="Mensagem" resource-id="com.whatsapp:id/entry" class="android.widget.EditText" package="com.whatsapp" content-desc="" clickable="true" scrollable="false" focused="true" password="false" bounds="[16,1400][600,1500]" />
<node index="2" text="" resource-id="com.whatsapp:id/send" class="android.widget.ImageButton" package="com.whatsapp" content-desc="Enviar" clickable="true" scrollable="false" focused="false" password="false" bounds="[610,1400][700,1500]" />
<node index="3" text="segredo123" resource-id="" class="android.widget.EditText" package="com.whatsapp" content-desc="" clickable="true" scrollable="false" focused="false" password="true" bounds="[16,200][600,280]" />
</node>
</hierarchy>"#;
        let (package, elements) = parse_uiautomator(xml);
        assert_eq!(package, "com.whatsapp");
        assert_eq!(elements.len(), 5);
        let compacted = compact_elements(elements, 120);
        let labels: Vec<&str> = compacted.iter().map(|e| e.label()).collect();
        assert!(labels.contains(&"João & Maria"));
        assert!(labels.contains(&"Enviar"));
        // Senha nunca aparece.
        assert!(!labels.iter().any(|l| l.contains("segredo")));
        let campo = compacted.iter().find(|e| e.editable && e.focused).unwrap();
        assert_eq!(campo.bounds, [16, 1400, 600, 1500]);
        assert_eq!(campo.label(), "Mensagem");
    }

    #[test]
    fn element_at_acha_o_menor_alvo() {
        let els = vec![
            el("Tela inteira", false, [0, 0, 720, 1600]),
            el("Enviar", true, [610, 1400, 700, 1500]),
        ];
        assert_eq!(element_at(&els, 650.0, 1450.0).unwrap().label(), "Enviar");
        assert_eq!(element_at(&els, 100.0, 100.0).unwrap().label(), "Tela inteira");
        assert!(element_at(&els, 900.0, 100.0).is_none());
    }

    #[test]
    fn deslize_preserva_padrao_e_respeita_limites_da_lista() {
        let size = (720.0, 1600.0);
        let list = Element { scrollable: true, ..el("", false, [-20, 100, 600, 400]) };
        for dir in ["cima", "baixo", "esquerda", "direita"] {
            let full = swipe_in_area(dir, size, None, "normal", 0.0).unwrap();
            assert_eq!(full, swipe_endpoints(dir, size.0, size.1));
            let mut last = 0.0;
            for distance in ["curta", "normal", "longa"] {
                let (a, b) = swipe_in_area(dir, size, Some(&list), distance, 16.0).unwrap();
                for (x, y) in [a, b] {
                    assert!(x > 0.0 && x < 600.0 && y > 100.0 && y < 400.0);
                }
                let length = (a.0 - b.0).abs() + (a.1 - b.1).abs();
                assert!(length > last);
                last = length;
            }
        }
    }

    #[test]
    fn deslize_recusa_alvo_invalido_sem_usar_o_centro() {
        let mut list = el("", false, [10, 50, 300, 300]);
        let invalid = |el: &Element| swipe_in_area("cima", (720.0, 1600.0), Some(el), "normal", 16.0).is_err();
        assert!(invalid(&list));
        list.scrollable = true;
        list.password = true;
        assert!(invalid(&list));
        list.password = false;
        list.bounds = [20, 1590, 300, 1700];
        assert!(invalid(&list));
        list.bounds = [20, 1640, 300, 1800];
        assert!(invalid(&list));
    }

    #[test]
    fn lista_continua_disponivel_quando_ha_muitos_itens() {
        let mut items = vec![Element { scrollable: true, ..el("", false, [0, 0, 720, 1600]) }];
        for n in 0..120 {
            items.push(el(&format!("Item {n}"), true, [0, 10 * n, 720, 10 * n + 9]));
        }
        let result = compact_elements(items, 120);
        assert_eq!(result.len(), 120);
        assert!(result[0].scrollable);
    }

    #[test]
    fn swipe_endpoints_por_direcao() {
        let (a, b) = swipe_endpoints("cima", 720.0, 1600.0);
        assert!(a.1 > b.1 && (a.0 - 360.0).abs() < 1.0);
        let (a, b) = swipe_endpoints("direita", 720.0, 1600.0);
        assert!(a.0 < b.0);
    }
}
