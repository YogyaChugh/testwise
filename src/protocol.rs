//! What the command line (or another client) sends to the engine or the daemon, and what comes back.

use serde::{Deserialize, Serialize};

/// One command, with the folder it was typed in.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Request {
    pub command: String,
    pub cwd: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub since: Option<String>,
    #[serde(default)]
    pub all: bool,
    #[serde(default)]
    pub lines: Option<String>,
    #[serde(default)]
    pub grep: Option<String>,
    /// Gradle project properties (`heavy` or `heavy=true`, as after `-P`), given to every Gradle run. They reach the fingerprints through the model read with them.
    #[serde(default)]
    pub properties: Vec<String>,
}

/// The short text for people and the same facts as JSON for programs.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Answer {
    pub text: String,
    #[serde(default)]
    pub data: serde_json::Value,
    pub ok: bool,
}

impl Answer {
    pub fn ok(text: String, data: impl Serialize) -> Answer {
        Answer { text, data: serde_json::to_value(data).unwrap_or_default(), ok: true }
    }

    pub fn failed(text: impl Into<String>) -> Answer {
        let text: String = text.into();
        Answer { text: format!("{}\n", text.trim_end()), data: serde_json::Value::Null, ok: false }
    }
}
