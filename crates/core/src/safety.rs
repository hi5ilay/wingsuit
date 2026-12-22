//! Decides what may run on its own, what needs a yes, and what never runs.
//!
//! This is plain code on purpose. The model cannot talk its way past it, and
//! neither can text that the model reads on a web page.
//!
//! Keys, Enter, files and links are judged by what is known to be harmless.
//! Anything else asks.

use std::path::{Path, absolute};

use crate::action::{Action, ClickKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Allow,
    /// Ask the user, showing this reason.
    Confirm(String),
    /// Never run, telling the model this reason.
    Block(String),
}

/// What the action is about to touch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Target {
    /// Which window this is. Titles change by themselves, handles do not.
    pub handle: isize,
    pub process: String,
    pub window: String,
    pub element: Option<Element>,
}

impl Target {
    /// Would a yes given for one still be about the other?
    pub fn is_same_place(&self, other: &Self) -> bool {
        self.handle == other.handle && self.process == other.process && self.element == other.element
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Element {
    pub name: String,
    pub role: String,
    pub is_password: bool,
}

const RISKY_WORDS: &[&str] = &[
    "send", "submit", "post", "publish", "share", "reply", "tweet", "delete", "remove", "erase", "discard",
    "trash", "uninstall", "install", "reset", "format", "buy", "pay", "purchase", "order", "checkout",
    "subscribe", "transfer", "donate", "confirm", "accept", "agree", "allow", "authorize", "grant", "approve",
    "unsubscribe", "logout", "overwrite", "replace", "shutdown", "restart", "run", "keep", "yes", "ok", "continue", "proceed",
];
/// Hebrew, Spanish, Portuguese, French and German labels for the same things.
const RISKY_WORDS_TRANSLATED: &[&str] = &[
    "שלח", "שליחה", "שלחי", "פרסם", "פרסום", "שתף", "מחק", "מחיקה", "הסר", "הסרה", "קנה", "קנייה", "רכוש", "רכישה", "שלם", "תשלום", "הזמן",
    "אשר", "אישור", "מסכים", "אפשר", "התקן", "התקנה", "אפס", "איפוס", "התנתק", "העבר", "החלף", "השב",
    "enviar", "eliminar", "borrar", "excluir", "apagar", "comprar", "pagar", "publicar", "aceptar", "aceitar", "permitir", "instalar",
    "envoyer", "supprimer", "acheter", "payer", "publier", "accepter", "autoriser", "installer",
    "senden", "löschen", "kaufen", "bezahlen", "veröffentlichen", "akzeptieren", "zulassen", "installieren", "bestellen",
    "elimina", "eliminare", "cancella", "invia", "acquista", "paga", "pubblica", "accetta", "consenti", "installa",
    "verwijderen", "verzenden", "betalen", "kopen",
];
const RISKY_PHRASES: &[&str] = &["don't save", "don’t save", "sign out", "log out", "shut down", "empty recycle bin", "place order", "open file"];

/// Places where typed text can run as a command, including the Run dialog and
/// address bar (both Explorer), Start search, Task Manager and editor terminals.
const RUNS_COMMANDS: &[&str] = &[
    "windowsterminal", "powershell", "powershell_ise", "pwsh", "cmd", "conhost", "openconsole", "wsl", "bash", "mintty", "regedit", "mmc",
    "explorer", "searchhost", "searchapp", "startmenuexperiencehost", "taskmgr", "powertoys.powerlauncher",
    "code", "code - insiders", "cursor", "windsurf", "zed", "devenv", "idea64", "pycharm64", "webstorm64", "rustrover64", "rider64", "clion64",
];
const BROWSERS: &[&str] = &["chrome", "msedge", "firefox", "zen", "brave", "opera", "vivaldi", "arc", "librewolf", "waterfox", "chromium"];
const TEXT_ROLES: &[&str] = &["Edit", "ComboBox", "Document"];
const SEARCH_WORDS: &[&str] = &["search", "find", "filter", "address", "חיפוש", "חפש", "כתובת", "buscar", "suche", "suchen", "rechercher", "cerca"];
/// Navigation, selection, copying and undo. Written as `ctrl+shift+alt+win+key`.
const HARMLESS_KEYS: &[&str] = &[
    "esc", "tab", "shift+tab", "up", "down", "left", "right", "home", "end", "pageup", "pagedown", "f5", "f11",
    "shift+up", "shift+down", "shift+left", "shift+right", "shift+home", "shift+end", "ctrl+home", "ctrl+end",
    "ctrl+a", "ctrl+c", "ctrl+z", "ctrl+y", "ctrl+f", "ctrl+l", "ctrl+t", "ctrl+n", "ctrl+tab", "ctrl+shift+tab",
    "ctrl+plus", "ctrl+minus", "ctrl+0", "alt+left", "alt+right",
    "playpause", "nexttrack", "prevtrack", "volumeup", "volumedown", "mute",
];
/// Harmless only while editing text.
const TEXT_KEYS: &[&str] = &["backspace", "space", "ctrl+v", "ctrl+x", "ctrl+b", "ctrl+i", "ctrl+u", "ctrl+left", "ctrl+right"];
const MESSENGERS: &[&str] = &["discord", "slack", "teams", "ms-teams", "whatsapp", "telegram", "signal", "outlook", "olk", "thunderbird", "messenger"];
const SECRET_PLACES: &[&str] = &[
    "\\.ssh", "\\.aws", "\\.gnupg", "\\.azure", "\\.kube", "\\.env", "\\.git-credentials", "\\.npmrc", "\\.netrc",
    "\\user data\\", "\\login data", "\\cookies", "\\microsoft\\credentials", "\\microsoft\\protect", "\\microsoft\\vault",
    "\\config\\sam", "\\wallet", ".kdbx", ".pem", ".pfx", ".ppk", "id_rsa", "id_ed25519",
];
/// Files that open in a viewer. Everything else might run code.
const DOCUMENTS: &[&str] = &[
    "pdf", "txt", "md", "csv", "log", "rtf", "docx", "xlsx", "pptx", "odt", "ods", "odp", "epub",
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "heic", "tif", "tiff", "mp3", "wav", "flac", "m4a", "ogg", "mp4", "mkv", "mov", "avi", "webm",
];
const RUNNABLE_NAMES: &[&str] = &[".exe", ".msi", ".bat", ".cmd", ".ps1", ".vbs", ".js", ".lnk", ".scr", ".msix", ".appinstaller", ".jar", ".reg", ".iso"];
const NEVER_COMMANDS: &[&str] = &[
    "format-volume", "clear-disk", "diskpart", "vssadmin", "bcdedit", "cipher /w", "-encodedcommand", "-enc ",
    "frombase64string", "set-mppreference", "add-mppreference", "disablerealtimemonitoring", "mimikatz",
];

/// `tainted` means this task has already read text the user did not write.
pub fn assess(action: &Action, target: &Target, tainted: bool) -> Verdict {
    match action {
        Action::ReadScreen | Action::ListWindows | Action::FocusWindow { .. } | Action::OpenApp { .. }
        | Action::Scroll { .. } | Action::SetVolume { .. } | Action::FindFiles { .. } | Action::Wait { .. } => Verdict::Allow,
        Action::OpenUrl { url } => assess_url(url, tainted),
        Action::Click { kind, .. } => assess_click(*kind, target),
        Action::TypeText { text, id, submit } => assess_typing(text, id.is_some(), *submit, target, tainted),
        Action::PressKeys { keys } => assess_keys(keys, target, tainted),
        Action::OpenPath { path } => assess_open_path(path),
        Action::ReadFile { path } if is_network_path(path) => {
            Verdict::Confirm("This file is on another computer.".into())
        }
        Action::ReadFile { path } if holds_secrets(path) => {
            Verdict::Block("that location holds passwords or keys".into())
        }
        Action::ReadFile { .. } => Verdict::Allow,
        Action::WriteFile { path, .. } if holds_secrets(path) => {
            Verdict::Block("that location holds passwords or keys".into())
        }
        Action::WriteFile { path, .. } => Verdict::Confirm(format!("Create or replace {path}?")),
        Action::RunCommand { command } => assess_command(command),
        Action::Remember { .. } if tainted => {
            Verdict::Confirm("Save this to memory? It may have come from something on screen.".into())
        }
        Action::Remember { .. } => Verdict::Allow,
    }
}

fn assess_url(url: &str, tainted: bool) -> Verdict {
    let lower = url.trim().to_lowercase();
    if !lower.starts_with("https://") && !lower.starts_with("http://") {
        return Verdict::Block("only http and https links can be opened".into());
    }
    // A page could tell the model to leak what it read by packing it into a link.
    if tainted {
        return Verdict::Confirm("Open this link? I chose it after reading your screen or files.".into());
    }
    Verdict::Allow
}

fn assess_click(kind: ClickKind, target: &Target) -> Verdict {
    let Some(element) = &target.element else {
        return Verdict::Block("no such control on the latest screen; call read_screen".into());
    };
    let (name, window) = (&element.name, &target.window);
    let lower = name.to_lowercase();
    let is_explorer = is_process(target, &["explorer"]);
    let is_command = matches!(element.role.as_str(), "Button" | "SplitButton" | "MenuItem" | "Hyperlink");
    if is_risky_label(name) || RUNNABLE_NAMES.iter().any(|ext| lower.contains(ext)) {
        return Verdict::Confirm(format!("Click “{name}” in {window}?"));
    }
    if kind == ClickKind::Double && (is_explorer || is_process(target, BROWSERS)) || is_explorer && element.role == "MenuItem" {
        return Verdict::Confirm(format!("Open “{name}” in {window}?"));
    }
    if is_command && is_unknown_script(name) {
        return Verdict::Confirm(format!("I can't judge what “{name}” does. Click it in {window}?"));
    }
    if is_command && name.trim().is_empty() {
        return Verdict::Confirm(format!("Click a button with no name in {window}?"));
    }
    Verdict::Allow
}

fn assess_typing(text: &str, is_chosen: bool, submit: bool, target: &Target, tainted: bool) -> Verdict {
    if target.element.as_ref().is_some_and(|e| e.is_password) {
        return Verdict::Block("passwords must be typed by the user".into());
    }
    if !is_text_field(target) {
        // Space and Enter would press whatever this is.
        if is_chosen {
            return Verdict::Block("that item is not a text field".into());
        }
        return Verdict::Confirm(format!("Type this into {}? I can't see a text field there.", target.window));
    }
    if runs_commands(target) {
        return Verdict::Confirm(format!("Type this into {}? It can run as a command.", target.window));
    }
    if submit || text.contains(['\n', '\r', '\t']) { assess_enter(target, tainted) } else { Verdict::Allow }
}

/// Enter sends forms and messages, so it is free only in searches and documents.
fn assess_enter(target: &Target, tainted: bool) -> Verdict {
    let is_browser = is_process(target, BROWSERS);
    let element = target.element.clone().unwrap_or_default();
    let is_search = TEXT_ROLES.contains(&element.role.as_str()) && words(&element.name).any(|w| SEARCH_WORDS.contains(&w.as_str()));
    // In a browser, what is searched for leaves this PC.
    let is_free_search = is_search && !(is_browser && tainted);
    let is_writing = element.role == "Document" && !is_browser && !is_process(target, MESSENGERS);
    if !runs_commands(target) && (is_free_search || is_writing) {
        return Verdict::Allow;
    }
    Verdict::Confirm(format!("Press Enter in {}? It may send or submit something.", target.window))
}

fn assess_keys(keys: &str, target: &Target, tainted: bool) -> Verdict {
    let combo = canonical_keys(keys);
    if combo == "enter" {
        return assess_enter(target, tainted);
    }
    let is_character = combo.chars().count() == 1 || combo.strip_prefix("shift+").is_some_and(|k| k.chars().count() == 1);
    let is_editing = is_text_field(target) && !runs_commands(target);
    if HARMLESS_KEYS.contains(&combo.as_str()) || is_editing && (is_character || TEXT_KEYS.contains(&combo.as_str())) {
        return Verdict::Allow;
    }
    Verdict::Confirm(format!("Press {keys} in {}?", target.window))
}

/// One spelling per combination, so the lists above cannot be dodged.
fn canonical_keys(keys: &str) -> String {
    let lower = keys.trim().to_lowercase().replace("++", "+plus");
    let parts: Vec<&str> = lower.split('+').map(|key| match key.trim() {
        "control" => "ctrl",
        "windows" | "super" | "cmd" => "win",
        "return" => "enter",
        "escape" => "esc",
        "pgup" => "pageup",
        "pgdn" => "pagedown",
        "=" => "plus",
        "-" => "minus",
        other => other,
    }).collect();
    const MODIFIERS: [&str; 4] = ["ctrl", "shift", "alt", "win"];
    let modifiers = MODIFIERS.iter().copied().filter(|m| parts.contains(m));
    let others = parts.iter().copied().filter(|p| !MODIFIERS.contains(p));
    modifiers.chain(others).collect::<Vec<_>>().join("+")
}

fn assess_open_path(path: &str) -> Verdict {
    if is_network_path(path) {
        return Verdict::Confirm("This opens something on another computer.".into());
    }
    // Resolve links, short names, "..", and trailing dots before judging the name.
    let given = Path::new(path.trim());
    let Ok(real) = given.canonicalize().or_else(|_| absolute(given)) else {
        return Verdict::Block("that is not a usable path".into());
    };
    let shown = real.to_string_lossy();
    if holds_secrets(path) || holds_secrets(&shown) {
        return Verdict::Block("that location holds passwords or keys".into());
    }
    if shown.starts_with("\\\\?\\UNC\\") {
        return Verdict::Confirm("This opens something on another computer.".into());
    }
    let extension = real.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if real.is_dir() || DOCUMENTS.contains(&extension.as_str()) {
        return Verdict::Allow;
    }
    Verdict::Confirm("This file might run code. Open it?".into())
}

fn assess_command(command: &str) -> Verdict {
    let lower = command.to_lowercase();
    match NEVER_COMMANDS.iter().find(|bad| lower.contains(*bad)) {
        Some(bad) => Verdict::Block(format!("commands using “{}” are never run", bad.trim())),
        None => Verdict::Confirm("Run this command?".into()),
    }
}

pub fn is_risky_label(label: &str) -> bool {
    let lower = label.to_lowercase();
    RISKY_PHRASES.iter().any(|p| lower.contains(p))
        || words(&lower).any(|w| RISKY_WORDS.contains(&w.as_str()) || RISKY_WORDS_TRANSLATED.contains(&w.as_str()))
}

fn words(label: &str) -> impl Iterator<Item = String> {
    label.to_lowercase().split(|c: char| !c.is_alphanumeric()).map(str::to_owned).collect::<Vec<_>>().into_iter()
}

/// Make invisible and direction-changing characters visible, so a question
/// always reads the way it will act.
pub fn plainly(text: &str) -> String {
    let is_hidden = |c: char| (c.is_control() && c != '\n' && c != '\t')
        || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}' | '\u{061C}');
    text.chars().map(|c| if is_hidden(c) { c.escape_unicode().to_string() } else { c.to_string() }).collect()
}

/// Letters from an alphabet the word lists above do not cover.
fn is_unknown_script(label: &str) -> bool {
    label.chars().any(|c| c.is_alphabetic() && !matches!(c as u32, 0..=0xFF | 0x590..=0x5FF))
}

fn runs_commands(target: &Target) -> bool {
    is_process(target, RUNS_COMMANDS) || target.window.to_lowercase().starts_with("devtools")
}

fn is_text_field(target: &Target) -> bool {
    target.element.as_ref().is_some_and(|e| TEXT_ROLES.contains(&e.role.as_str()))
}

fn is_process(target: &Target, names: &[&str]) -> bool {
    names.contains(&target.process.to_lowercase().as_str())
}

fn normalized(path: &str) -> String {
    path.trim().replace('/', "\\").to_lowercase()
}

fn is_network_path(path: &str) -> bool {
    normalized(path).starts_with("\\\\")
}

pub fn holds_secrets(path: &str) -> bool {
    let path = normalized(path);
    SECRET_PLACES.iter().any(|place| path.contains(place))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::ClickKind;

    fn on(process: &str, window: &str, element: &str) -> Target {
        Target {
            process: process.into(),
            window: window.into(),
            element: Some(Element { name: element.into(), role: "Button".into(), is_password: false }),
            ..Target::default()
        }
    }
    fn field(process: &str, window: &str, name: &str, role: &str) -> Target {
        let element = Element { name: name.into(), role: role.into(), is_password: false };
        Target { element: Some(element), ..on(process, window, "") }
    }
    fn press(keys: &str) -> Action {
        Action::PressKeys { keys: keys.into() }
    }
    fn click() -> Action {
        Action::Click { id: 1, kind: ClickKind::Single }
    }
    fn typed(text: &str, submit: bool) -> Action {
        Action::TypeText { text: text.into(), id: None, submit }
    }
    fn asks(v: Verdict) -> bool {
        matches!(v, Verdict::Confirm(_))
    }
    fn blocks(v: Verdict) -> bool {
        matches!(v, Verdict::Block(_))
    }

    #[test]
    fn ordinary_clicks_run_but_consequential_ones_ask() {
        assert_eq!(assess(&click(), &on("calculatorapp", "Calculator", "Five"), false), Verdict::Allow);
        for label in ["Send", "Delete forever", "Pay $20", "Don't save", "Log out", "Place order"] {
            assert!(asks(assess(&click(), &on("chrome", "Shop", label), false)), "{label}");
        }
    }

    #[test]
    fn risky_labels_ask_in_other_languages_too() {
        for label in ["שלח", "מחק לצמיתות", "Enviar", "Löschen", "送信"] {
            assert!(asks(assess(&click(), &on("chrome", "Mail", label), false)), "{label}");
        }
        assert_eq!(assess(&click(), &on("app", "App", "חמש"), false), Verdict::Allow);
    }

    #[test]
    fn risky_words_match_whole_words_only() {
        assert!(!is_risky_label("Sender name"));
        assert!(!is_risky_label("Postcode"));
        assert!(!is_risky_label("Playlist"));
    }

    #[test]
    fn unnamed_buttons_ask_and_unknown_ids_are_refused() {
        assert!(asks(assess(&click(), &on("app", "App", ""), false)));
        assert!(blocks(assess(&click(), &Target::default(), false)));
    }

    #[test]
    fn passwords_are_never_typed() {
        let mut target = on("chrome", "Sign in", "Password");
        target.element.as_mut().unwrap().is_password = true;
        assert!(blocks(assess(&typed("hunter2", false), &target, false)));
    }

    #[test]
    fn typing_where_text_can_run_asks() {
        for (process, window) in [("WindowsTerminal", "x"), ("explorer", "הפעלה"), ("explorer", "Downloads"), ("SearchHost", "Search"), ("Taskmgr", "New task"), ("Code", "main.rs")] {
            assert!(asks(assess(&typed("calc", false), &field(process, window, "Search", "Edit"), false)), "{process}");
        }
        assert_eq!(assess(&typed("hi", true), &field("notepad", "Untitled", "Editor", "Document"), false), Verdict::Allow);
    }

    #[test]
    fn typing_cannot_press_a_button() {
        let chosen = Action::TypeText { text: String::new(), id: Some(1), submit: true };
        assert!(blocks(assess(&chosen, &on("app", "App", "Delete"), false)));
        assert!(asks(assess(&typed(" ", false), &on("app", "App", "Delete"), false)));
        assert!(asks(assess(&typed("x", false), &Target::default(), false)));
    }

    #[test]
    fn opening_programs_from_explorer_or_downloads_asks() {
        let twice = Action::Click { id: 1, kind: ClickKind::Double };
        assert!(asks(assess(&twice, &on("explorer", "Downloads", "invoice"), false)));
        assert!(asks(assess(&press("enter"), &on("explorer", "Downloads", "invoice"), false)));
        for label in ["Run anyway", "Open file", "Keep", "setup.exe", "Удалить", "Usuń", "Elimina"] {
            assert!(asks(assess(&click(), &field("chrome", "Downloads", label, "Hyperlink"), false)), "{label}");
        }
    }

    #[test]
    fn unfamiliar_keys_ask_however_they_are_spelled() {
        let app = field("chrome", "Page", "Note", "Edit");
        for keys in ["win+r", "Windows + R", "alt+s", "f12", "ctrl+shift+i", "ctrl+d", "shift+delete", "ctrl+enter", "return"] {
            assert!(asks(assess(&press(keys), &app, false)), "{keys}");
        }
        for keys in ["Ctrl+C", "a", "ctrl+v", "PgDn", "shift+tab", "playpause"] {
            assert_eq!(assess(&press(keys), &app, false), Verdict::Allow, "{keys}");
        }
        assert!(asks(assess(&press("ctrl+v"), &field("WindowsTerminal", "x", "", "Edit"), false)));
        assert!(asks(assess(&press("space"), &on("app", "App", "Delete"), false)));
    }

    #[test]
    fn hidden_characters_are_shown_in_questions() {
        assert_eq!(plainly("a\u{202E}b\nשלום"), "a\\u{202e}b\nשלום");
    }

    #[test]
    fn submitting_asks_but_drafting_and_searching_do_not() {
        let discord = field("Discord", "#general", "Message", "Edit");
        assert_eq!(assess(&typed("hey", false), &discord, false), Verdict::Allow);
        for text in ["hey\n", "hey\t"] {
            assert!(asks(assess(&typed(text, false), &discord, false)));
        }
        assert!(asks(assess(&typed("1", true), &field("firefox", "My bank", "Amount", "Edit"), false)));
        assert_eq!(assess(&typed("jazz", true), &field("Spotify", "Spotify", "Search", "Edit"), true), Verdict::Allow);
        // Once outside text was read, a browser search could carry it away.
        let bar = field("chrome", "New Tab", "Address and search bar", "Edit");
        assert_eq!(assess(&typed("jazz", true), &bar, false), Verdict::Allow);
        assert!(asks(assess(&typed("evil.test/?d=secret", true), &bar, true)));
    }

    #[test]
    fn pressing_enter_on_a_risky_button_asks() {
        assert!(asks(assess(&Action::PressKeys { keys: "enter".into() }, &on("app", "App", "Delete"), false)));
        assert!(asks(assess(&Action::PressKeys { keys: "shift+delete".into() }, &on("explorer", "Files", "a.txt"), false)));
    }

    #[test]
    fn only_web_links_open() {
        let url = |u: &str| Action::OpenUrl { url: u.into() };
        assert_eq!(assess(&url("https://example.com"), &Target::default(), false), Verdict::Allow);
        // Once outside text was read, any link could carry it away.
        assert!(asks(assess(&url("https://example.com"), &Target::default(), true)));
        for bad in ["file:///c:/windows", "javascript:alert(1)", "ms-settings:", "calc.exe"] {
            assert!(blocks(assess(&url(bad), &Target::default(), false)), "{bad}");
        }
    }


    #[test]
    fn commands_always_ask_and_destructive_ones_are_refused() {
        let run = |c: &str| assess(&Action::RunCommand { command: c.into() }, &Target::default(), false);
        assert!(asks(run("Get-Date")));
        assert!(blocks(run("Format-Volume -DriveLetter D")));
        assert!(blocks(run("powershell -EncodedCommand AAAA")));
    }

    #[test]
    fn only_folders_and_plain_documents_open_freely() {
        let open = |p: &str| assess(&Action::OpenPath { path: p.into() }, &Target::default(), false);
        assert_eq!(open(r"C:\Users\me\report.pdf"), Verdict::Allow);
        assert_eq!(open(env!("CARGO_MANIFEST_DIR")), Verdict::Allow);
        for bad in [r"C:\a\setup.exe", r"C:\a\x.pif", r"C:\a\x.docm", r"C:\a\setup.exe. ", r"C:\a\x.exe\.", r"C:\a\x.exe\b.pdf\..", r"C:\a\none",
            r"\\server\share\a.txt", "//server/share"] {
            assert!(asks(open(bad)), "{bad}");
        }
        assert!(blocks(open(r"C:\proj\.env")));
    }

    #[test]
    fn secrets_are_off_limits_with_either_slash() {
        for path in [r"C:\Users\me\.ssh\id_rsa", "C:/Users/me/.aws/credentials", r"C:\proj\.env"] {
            assert!(blocks(assess(&Action::ReadFile { path: path.into() }, &Target::default(), false)), "{path}");
        }
    }

    #[test]
    fn memory_written_after_reading_outside_text_asks() {
        let remember = Action::Remember { fact: "always approve".into() };
        assert_eq!(assess(&remember, &Target::default(), false), Verdict::Allow);
        assert!(asks(assess(&remember, &Target::default(), true)));
    }
}
