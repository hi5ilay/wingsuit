//! Installed apps and fuzzy name matching.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct App {
    pub name: String,
    /// The Start menu id, launchable through `shell:AppsFolder`.
    pub id: String,
}

const ALIASES: &[(&str, &str)] = &[
    ("chrome", "google chrome"), ("edge", "microsoft edge"), ("vscode", "visual studio code"), ("vs code", "visual studio code"),
    ("code", "visual studio code"), ("calc", "calculator"), ("explorer", "file explorer"), ("files", "file explorer"),
    ("word", "microsoft word"), ("excel", "microsoft excel"), ("powerpoint", "microsoft powerpoint"),
    ("snip", "snipping tool"), ("roblox studio", "roblox studio"), ("cmd", "command prompt"),
];

const MIN_SCORE: u32 = 60;

impl App {
    /// Names to match against. Windows translates Store app names ("מחשבון"),
    /// but the package id keeps the English one ("Microsoft.WindowsCalculator").
    fn names(&self) -> [String; 2] {
        [normalize(&self.name), package_name(&self.id).unwrap_or_default()]
    }
}

fn package_name(id: &str) -> Option<String> {
    let package = id.split_once('!')?.0.rsplit_once('_')?.0;
    let last = package.rsplit('.').next()?;
    let last = last.strip_prefix("Windows").filter(|rest| !rest.is_empty()).unwrap_or(last);
    let spaced = last.chars().fold(String::new(), |mut out, c| {
        if c.is_uppercase() && out.ends_with(|p: char| p.is_lowercase()) {
            out.push(' ');
        }
        out.push(c);
        out
    });
    Some(normalize(&spaced))
}

pub fn normalize(text: &str) -> String {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric() && c != '+' && c != '#')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Best match for a spoken app name, or `None` when nothing is close enough.
pub fn find<'a>(apps: &'a [App], spoken: &str) -> Option<&'a App> {
    let query = normalize(spoken);
    let query = query.strip_prefix("the ").unwrap_or(&query);
    let query = query.strip_suffix(" app").unwrap_or(query);
    if query.is_empty() {
        return None;
    }
    let alias = ALIASES.iter().find(|(short, _)| *short == query).map(|(_, full)| *full);
    apps.iter()
        .filter(|app| !normalize(&app.name).contains("uninstall"))
        .map(|app| {
            let best = app.names().iter().map(|name| score(name, query).max(alias.map_or(0, |a| score(name, a)))).max();
            (best.unwrap_or(0), app)
        })
        .filter(|(score, _)| *score >= MIN_SCORE)
        // On a tie the shorter name wins: "Discord" over "Discord PTB".
        .max_by_key(|(score, app)| (*score, std::cmp::Reverse(app.name.len())))
        .map(|(_, app)| app)
}

fn score(name: &str, query: &str) -> u32 {
    if name == query || name.replace(' ', "") == query.replace(' ', "") {
        return 100;
    }
    if name.strip_prefix(query).is_some_and(|rest| rest.starts_with(' ')) {
        return 85;
    }
    let words: Vec<&str> = name.split(' ').collect();
    if query.split(' ').all(|q| words.contains(&q)) {
        return 70;
    }
    // One slip in a longer word, which is what speech recognition tends to give.
    if query.len() >= 5 && edit_distance(name, query) <= 1 { 65 } else { 0 }
}

fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let first: Vec<usize> = (0..=b.len()).collect();
    let last = a.chars().enumerate().fold(first, |row, (i, ca)| {
        b.iter().enumerate().fold(vec![i + 1], |mut next, (j, cb)| {
            let cost = usize::from(ca != *cb);
            next.push((row[j] + cost).min(row[j + 1] + 1).min(next[j] + 1));
            next
        })
    });
    last[b.len()]
}

#[cfg(test)]
pub(crate) fn sample() -> Vec<App> {
    ["Google Chrome", "Spotify", "Notepad", "Notepad++", "Discord", "Discord PTB", "Visual Studio Code", "Visual Studio 2022", "Calculator", "Uninstall Spotify", "File Explorer"]
        .iter()
        .map(|n| App { name: (*n).into(), id: format!("id.{n}") })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(query: &str) -> Option<String> {
        find(&sample(), query).map(|a| a.name.clone())
    }

    #[test]
    fn matches_names_aliases_and_small_slips() {
        assert_eq!(found("spotify").as_deref(), Some("Spotify"));
        assert_eq!(found("chrome").as_deref(), Some("Google Chrome"));
        assert_eq!(found("VS Code").as_deref(), Some("Visual Studio Code"));
        assert_eq!(found("the calculator app").as_deref(), Some("Calculator"));
        assert_eq!(found("spotifi").as_deref(), Some("Spotify"));
    }

    #[test]
    fn prefers_the_exact_app() {
        assert_eq!(found("discord").as_deref(), Some("Discord"));
        assert_eq!(found("notepad").as_deref(), Some("Notepad"));
        assert_eq!(found("notepad++").as_deref(), Some("Notepad++"));
    }

    #[test]
    fn finds_translated_store_apps_by_either_name() {
        let app = |name: &str, id: &str| App { name: name.into(), id: id.into() };
        let apps = [
            app("מחשבון", "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"),
            app("פנקס רשימות", "Microsoft.WindowsNotepad_8wekyb3d8bbwe!App"),
            app("כלי החיתוך", "Microsoft.ScreenSketch_8wekyb3d8bbwe!App"),
        ];
        assert_eq!(find(&apps, "calculator"), Some(&apps[0]));
        assert_eq!(find(&apps, "calc"), Some(&apps[0]));
        assert_eq!(find(&apps, "פנקס רשימות"), Some(&apps[1]));
        assert_eq!(find(&apps, "screen sketch"), Some(&apps[2]));
    }

    #[test]
    fn refuses_to_guess() {
        assert_eq!(found("my homework"), None);
        assert_eq!(found(""), None);
        assert_eq!(found("uninstall spotify"), None);
    }
}
