//! Commands simple enough to run without waiting for a model.
//!
//! "yo open spotify, chrome and youtube" becomes three actions in microseconds.
//! Anything not fully understood returns `None` and goes to the model whole.

use crate::action::Action;
use crate::apps::{self, App};

const FILLER: &[&str] = &[
    "yo", "hey", "ok", "okay", "so", "please", "pls", "wingsuit", "can you", "could you", "would you", "i want you to",
    "just", "quickly", "go ahead and", "now",
];
const TAILS: &[&str] = &["please", "pls", "for me", "on my pc", "on my computer", "real quick", "right now", "now", "thanks", "too", "as well"];
const VERBS: &[&str] = &["open up", "open", "launch", "start up", "start", "go to", "pull up", "fire up"];

const SITES: &[(&str, &str)] = &[
    ("youtube", "https://www.youtube.com"), ("gmail", "https://mail.google.com"), ("github", "https://github.com"),
    ("google", "https://www.google.com"), ("reddit", "https://www.reddit.com"), ("twitter", "https://x.com"), ("x", "https://x.com"),
    ("netflix", "https://www.netflix.com"), ("twitch", "https://www.twitch.tv"), ("google calendar", "https://calendar.google.com"),
    ("google docs", "https://docs.google.com"), ("google drive", "https://drive.google.com"), ("chatgpt", "https://chatgpt.com"),
    ("claude", "https://claude.ai"),
];

pub fn parse(request: &str, installed: &[App]) -> Option<Vec<Action>> {
    let cleaned = clean(request);
    if let Some(volume) = parse_volume(&cleaned) {
        return Some(vec![volume]);
    }
    let rest = strip_verb(&cleaned)?;
    let actions: Option<Vec<Action>> = split_list(rest)
        .iter()
        .map(|item| strip_ends(item))
        .map(|item| resolve(strip_verb(&item).unwrap_or(&item), installed))
        .collect();
    actions.filter(|a| !a.is_empty())
}

fn clean(request: &str) -> String {
    let lower = request.trim().trim_end_matches(['.', '!', '?']).to_lowercase();
    strip_ends(&lower)
}

fn strip_ends(text: &str) -> String {
    let mut current = text.trim().trim_matches(',').trim();
    loop {
        let shorter = FILLER.iter().find_map(|f| strip_word_prefix(current, f))
            .or_else(|| TAILS.iter().find_map(|t| strip_word_suffix(current, t)));
        match shorter {
            Some(next) => current = next.trim_matches([',', ' ']),
            None => return current.to_owned(),
        }
    }
}

fn strip_word_prefix<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    text.strip_prefix(prefix).filter(|rest| rest.starts_with([' ', ',']))
}

fn strip_word_suffix<'a>(text: &'a str, suffix: &str) -> Option<&'a str> {
    text.strip_suffix(suffix).filter(|rest| rest.ends_with([' ', ',']))
}

fn strip_verb(text: &str) -> Option<&str> {
    VERBS.iter().find_map(|v| strip_word_prefix(text, v)).map(str::trim)
}

fn split_list(text: &str) -> Vec<String> {
    text.replace(" and then ", ",").replace(" and also ", ",").replace(" then ", ",").replace(" and ", ",")
        .replace(" & ", ",").replace(" plus ", ",").split(',')
        .map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()).collect()
}

fn resolve(item: &str, installed: &[App]) -> Option<Action> {
    let item = item.strip_prefix("my ").unwrap_or(item);
    if let Some(app) = apps::find(installed, item) {
        return Some(Action::OpenApp { name: app.name.clone() });
    }
    if let Some((_, url)) = SITES.iter().find(|(name, _)| *name == item) {
        return Some(Action::OpenUrl { url: (*url).into() });
    }
    looks_like_domain(item).then(|| Action::OpenUrl { url: format!("https://{item}") })
}

/// Only common endings: "notes.md" and "setup.exe" must not become web pages.
fn looks_like_domain(item: &str) -> bool {
    const ENDINGS: &[&str] = &["com", "org", "net", "io", "dev", "ai", "gg", "tv", "co", "edu", "gov"];
    let host = item.split('/').next().unwrap_or_default();
    !item.contains([' ', '@', ':', '\\'])
        && host.rsplit_once('.').is_some_and(|(name, end)| {
            ENDINGS.contains(&end) && !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
        })
}

fn parse_volume(text: &str) -> Option<Action> {
    if matches!(text, "mute" | "mute my pc" | "mute the sound") {
        return Some(Action::SetVolume { percent: 0 });
    }
    let rest = ["set the volume to ", "set volume to ", "volume to ", "volume ", "turn the volume to "]
        .iter().find_map(|p| text.strip_prefix(p))?;
    let number = rest.trim_end_matches("percent").trim_end_matches('%').trim();
    number.parse::<u32>().ok().filter(|p| *p <= 100).map(|percent| Action::SetVolume { percent })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(request: &str) -> Option<Vec<String>> {
        parse(request, &apps::sample()).map(|a| a.iter().map(Action::label).collect())
    }

    #[test]
    fn opens_several_things_from_casual_speech() {
        assert_eq!(
            labels("Yo, open Spotify, chrome and youtube for me please!").unwrap(),
            ["Open Spotify", "Open Google Chrome", "Open https://www.youtube.com"]
        );
        assert_eq!(labels("can you launch notepad and then open discord").unwrap(), ["Open Notepad", "Open Discord"]);
    }

    #[test]
    fn anything_not_fully_understood_goes_to_the_model() {
        assert_eq!(labels("open spotify and play some jazz"), None);
        assert_eq!(labels("open my homework"), None);
        assert_eq!(labels("what is the weather"), None);
        assert_eq!(labels("open"), None);
        assert_eq!(labels("don't open spotify"), None);
    }

    #[test]
    fn file_names_are_not_web_pages() {
        assert_eq!(labels("open setup.exe"), None);
        assert_eq!(labels("open notes.md"), None);
        assert_eq!(labels("go to rust-lang.org").unwrap(), ["Open https://rust-lang.org"]);
    }

    #[test]
    fn sets_the_volume() {
        assert_eq!(labels("set the volume to 30%").unwrap(), ["Set volume to 30%"]);
        assert_eq!(labels("volume 30 percent").unwrap(), ["Set volume to 30%"]);
        assert_eq!(labels("volume 300"), None);
    }
}
