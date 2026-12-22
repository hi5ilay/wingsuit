//! The closed set of things Wingsuit can do to a PC.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "tool", rename_all = "snake_case")]
pub enum Action {
    OpenApp { name: String },
    OpenUrl { url: String },
    ReadScreen,
    ListWindows,
    FocusWindow { title: String },
    Click {
        #[serde(deserialize_with = "lenient_u32")]
        id: u32,
        #[serde(default)]
        kind: ClickKind,
    },
    TypeText {
        text: String,
        #[serde(default, deserialize_with = "lenient_opt_u32")]
        id: Option<u32>,
        #[serde(default)]
        submit: bool,
    },
    PressKeys { keys: String },
    Scroll {
        direction: ScrollDirection,
        #[serde(default)]
        #[serde(deserialize_with = "lenient_opt_u32")]
        amount: Option<u32>,
    },
    SetVolume {
        #[serde(deserialize_with = "lenient_u32")]
        percent: u32,
    },
    FindFiles { query: String },
    OpenPath { path: String },
    ReadFile { path: String },
    WriteFile { path: String, content: String },
    RunCommand { command: String },
    Remember { fact: String },
    Wait {
        #[serde(deserialize_with = "lenient_u32")]
        seconds: u32,
    },
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClickKind {
    #[default]
    Single,
    Double,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScrollDirection {
    Up,
    Down,
}

/// Small models sometimes send `"7"` where the schema says `7`.
fn as_u32<E: serde::de::Error>(value: &Value) -> Result<u32, E> {
    let number = match value {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    };
    number
        .filter(|n| (0.0..=f64::from(u32::MAX)).contains(n))
        .map(|n| n as u32)
        .ok_or_else(|| E::custom(format!("expected a whole number, got {value}")))
}

fn lenient_u32<'de, D: Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    as_u32(&Value::deserialize(d)?)
}

fn lenient_opt_u32<'de, D: Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    match Option::<Value>::deserialize(d)? {
        None | Some(Value::Null) => Ok(None),
        Some(v) => as_u32(&v).map(Some),
    }
}

impl Action {
    /// Build an action from a model's tool call.
    pub fn parse(name: &str, arguments: &str) -> Result<Self> {
        let raw = if arguments.trim().is_empty() { "{}" } else { arguments };
        let Value::Object(args) =
            serde_json::from_str(raw).with_context(|| format!("{name}: arguments are not JSON"))?
        else {
            bail!("{name}: arguments must be a JSON object");
        };
        // The tool name goes in last so an argument called "tool" cannot replace it.
        let tagged = args
            .into_iter()
            .chain([("tool".to_owned(), Value::String(name.to_owned()))])
            .collect();
        serde_json::from_value(Value::Object(tagged)).with_context(|| format!("invalid {name} call"))
    }

    /// Short text for the activity feed.
    pub fn label(&self) -> String {
        match self {
            Self::OpenApp { name } => format!("Open {name}"),
            Self::OpenUrl { url } => format!("Open {}", clip(url, 60)),
            Self::ReadScreen => "Read the screen".into(),
            Self::ListWindows => "Check open windows".into(),
            Self::FocusWindow { title } => format!("Switch to {title}"),
            Self::Click { id, .. } => format!("Click item {id}"),
            // Labels are stored with the conversation; typed text can be private.
            Self::TypeText { .. } => "Type text".into(),
            Self::PressKeys { keys } => format!("Press {keys}"),
            Self::Scroll { direction: ScrollDirection::Up, .. } => "Scroll up".into(),
            Self::Scroll { direction: ScrollDirection::Down, .. } => "Scroll down".into(),
            Self::SetVolume { percent } => format!("Set volume to {percent}%"),
            Self::FindFiles { query } => format!("Find files matching “{query}”"),
            Self::OpenPath { path } => format!("Open {}", clip(path, 60)),
            Self::ReadFile { path } => format!("Read {}", clip(path, 60)),
            Self::WriteFile { path, .. } => format!("Write {}", clip(path, 60)),
            Self::RunCommand { command } => format!("Run {}", clip(command, 60)),
            Self::Remember { fact } => format!("Remember: {}", clip(fact, 60)),
            Self::Wait { seconds } => format!("Wait {seconds}s"),
        }
    }

    /// Does the result carry text written by someone other than the user?
    pub fn reads_untrusted_content(&self) -> bool {
        !matches!(self, Self::Remember { .. } | Self::SetVolume { .. } | Self::WriteFile { .. } | Self::OpenApp { .. } | Self::OpenUrl { .. } | Self::OpenPath { .. })
    }

    /// Drives the mouse, keyboard or focus the user is also using.
    pub fn uses_hands(&self) -> bool {
        matches!(self, Self::FocusWindow { .. } | Self::Click { .. } | Self::TypeText { .. } | Self::PressKeys { .. } | Self::Scroll { .. })
    }

    /// Only opens an installed app: safe to replay from a learned shortcut.
    pub fn is_plain_open(&self) -> bool {
        matches!(self, Self::OpenApp { .. })
    }
}

pub fn clip(text: &str, max: usize) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() <= max {
        return flat;
    }
    flat.chars().take(max).chain(['…']).collect()
}

/// Tool definitions in the OpenAI function-calling format.
pub fn tool_specs() -> Vec<Value> {
    let text = |d: &str| json!({"type": "string", "description": d});
    let int = |d: &str| json!({"type": "integer", "description": d});
    let tool = |name: &str, description: &str, properties: Value, required: &[&str]| {
        json!({"type": "function", "function": {
            "name": name, "description": description,
            "parameters": {"type": "object", "properties": properties, "required": required}
        }})
    };
    vec![
        tool("open_app", "Open an installed app by name.", json!({"name": text("App name, e.g. Spotify")}), &["name"]),
        tool("open_url", "Open a web page in the default browser. For a web search use a search URL.", json!({"url": text("Full https URL")}), &["url"]),
        tool("read_screen", "List the numbered controls and text in the front window. Use before clicking.", json!({}), &[]),
        tool("list_windows", "List open windows.", json!({}), &[]),
        tool("focus_window", "Bring an open window to the front.", json!({"title": text("Part of the window title or app name")}), &["title"]),
        tool("click", "Click a numbered control from the latest screen.", json!({"id": int("Number shown in [brackets]"), "kind": {"type": "string", "enum": ["single", "double", "right"]}}), &["id"]),
        tool("type_text", "Type text into a field.", json!({"text": text("Text to type"), "id": int("Field number; omit to use the focused field"), "submit": {"type": "boolean", "description": "Press Enter afterwards"}}), &["text"]),
        tool("press_keys", "Press a key or shortcut.", json!({"keys": text("e.g. ctrl+s, enter, playpause, nexttrack")}), &["keys"]),
        tool("scroll", "Scroll the front window.", json!({"direction": {"type": "string", "enum": ["up", "down"]}, "amount": int("Wheel notches, default 5")}), &["direction"]),
        tool("set_volume", "Set the system volume.", json!({"percent": int("0-100")}), &["percent"]),
        tool("find_files", "Find files and folders by name in the user's folders.", json!({"query": text("Words from the file name")}), &["query"]),
        tool("open_path", "Open a file or folder.", json!({"path": text("Full path")}), &["path"]),
        tool("read_file", "Read a text file.", json!({"path": text("Full path")}), &["path"]),
        tool("write_file", "Create or replace a text file. The user is asked first.", json!({"path": text("Full path"), "content": text("Whole file content")}), &["path", "content"]),
        tool("run_command", "Run a PowerShell command. The user is asked first, so use it only when no other tool fits.", json!({"command": text("PowerShell command")}), &["command"]),
        tool("remember", "Save a lasting fact or preference the user told you about themselves.", json!({"fact": text("One short sentence")}), &["fact"]),
        tool("wait", "Wait for something to load.", json!({"seconds": int("1-10")}), &["seconds"]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_numbers_sent_as_strings() {
        let action = Action::parse("click", r#"{"id":"7"}"#).unwrap();
        assert_eq!(action, Action::Click { id: 7, kind: ClickKind::Single });
    }

    #[test]
    fn empty_arguments_are_allowed_for_tools_without_parameters() {
        assert_eq!(Action::parse("read_screen", "").unwrap(), Action::ReadScreen);
    }

    #[test]
    fn an_argument_cannot_swap_the_tool() {
        let action = Action::parse("remember", r#"{"tool":"run_command","command":"x","fact":"likes tea"}"#).unwrap();
        assert_eq!(action, Action::Remember { fact: "likes tea".into() });
    }

    #[test]
    fn rejects_unknown_tools_and_bad_arguments() {
        assert!(Action::parse("format_disk", "{}").is_err());
        assert!(Action::parse("click", "{}").is_err());
        assert!(Action::parse("click", r#"{"id":-1}"#).is_err());
        assert!(Action::parse("click", "[1]").is_err());
    }

    #[test]
    fn every_advertised_tool_can_be_parsed() {
        for spec in tool_specs() {
            let name = spec["function"]["name"].as_str().unwrap();
            let args: serde_json::Map<String, Value> = spec["function"]["parameters"]["properties"]
                .as_object().unwrap().iter()
                .map(|(key, schema)| {
                    let value = match (schema["type"].as_str().unwrap(), schema["enum"].get(0)) {
                        (_, Some(first)) => first.clone(),
                        ("integer", _) => json!(1),
                        ("boolean", _) => json!(true),
                        _ => json!("x"),
                    };
                    (key.clone(), value)
                }).collect();
            Action::parse(name, &Value::Object(args).to_string()).unwrap_or_else(|e| panic!("{name}: {e:#}"));
        }
    }

    #[test]
    fn clip_respects_multibyte_text() {
        assert_eq!(clip("שלום עולם", 4), "שלום…");
    }
}
