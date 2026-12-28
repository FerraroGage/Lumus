//! What the chat remembers about the user from one chat to the next. A plain list the user can
//! read and change.

use crate::paths::write_atomic;
use crate::settings::new_id;
use crate::store::now;
use crate::{Core, Event};
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Fact {
    pub id: String,
    pub text: String,
    pub created: i64,
}

/// More than this would push the chat itself out of a small model's view.
const MOST: usize = 80;
const LONGEST: usize = 300;

pub const PROMPT: &str = "\n\nYou can remember things about the user for later chats. Call remember only when they tell you something lasting about themselves, such as their name, their school or work, what they like or how they want you to answer, or when they ask you to remember something. One short sentence each. Never store passwords, card or ID numbers. Call forget when they ask you to forget something. Do not mention this ability unless asked.";

pub fn specs() -> [Value; 2] {
    let f = |name: &str, about: &str, what: &str| {
        json!({"type":"function","function":{"name": name, "description": about, "parameters": {"type":"object","properties":{"fact":{"type":"string","description": what}},"required":["fact"]}}})
    };
    [
        f("remember", "Remember one lasting fact about the user for later chats.", "One short sentence, such as: The user studies at Kellogg High School."),
        f("forget", "Forget something that was remembered.", "The remembered sentence, or a few words of it"),
    ]
}

fn plain(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Long rows of digits are card, account or ID numbers more often than not.
fn secret(s: &str) -> bool {
    let mut run = 0;
    for c in s.chars() {
        match c {
            '0'..='9' => run += 1,
            ' ' | '-' => {}
            _ => run = 0,
        }
        if run >= 9 {
            return true;
        }
    }
    let l = s.to_lowercase();
    ["password", "passcode", "pin code", "secret key", "api key"]
        .iter()
        .any(|w| l.contains(w))
}

impl Core {
    pub fn memories(&self) -> Vec<Fact> {
        std::fs::read(self.paths.root.join("memory.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn keep_memories(&self, all: &[Fact]) -> Result<()> {
        write_atomic(
            &self.paths.root.join("memory.json"),
            &serde_json::to_vec_pretty(all)?,
        )?;
        self.emit(Event::Changed);
        Ok(())
    }

    /// Returns what is kept, or None when it was known already.
    pub fn remember(&self, text: &str) -> Result<Option<String>> {
        let _one = self.remembering.lock();
        let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let text: String = text.chars().take(LONGEST).collect();
        anyhow::ensure!(!text.is_empty(), "There is nothing to remember");
        anyhow::ensure!(
            !secret(&text),
            "This looks like a password or a number that should stay private, so it is not kept."
        );
        let mut all = self.memories();
        let new = plain(&text);
        if all.iter().any(|f| plain(&f.text) == new) {
            return Ok(None);
        }
        all.push(Fact {
            id: new_id(),
            text: text.clone(),
            created: now(),
        });
        let over = all.len().saturating_sub(MOST);
        all.drain(..over);
        self.keep_memories(&all)?;
        Ok(Some(text))
    }

    /// Forgets what these words point to, and returns it.
    pub fn forget(&self, words: &str) -> Result<Vec<String>> {
        let _one = self.remembering.lock();
        let want = plain(words);
        anyhow::ensure!(!want.is_empty(), "Say what to forget");
        let mut all = self.memories();
        let hit = |f: &Fact| {
            let have = plain(&f.text);
            f.id == words || have.contains(&want) || want.contains(&have)
        };
        let gone: Vec<String> = all.iter().filter(|f| hit(f)).map(|f| f.text.clone()).collect();
        if !gone.is_empty() {
            all.retain(|f| !hit(f));
            self.keep_memories(&all)?;
        }
        Ok(gone)
    }

    /// The user's own changes to the list. No text takes the fact away.
    pub fn edit_memory(&self, id: &str, text: Option<&str>) -> Result<()> {
        let _one = self.remembering.lock();
        let mut all = self.memories();
        match text.map(str::trim).filter(|t| !t.is_empty()) {
            Some(t) => {
                if let Some(f) = all.iter_mut().find(|f| f.id == id) {
                    f.text = t.chars().take(LONGEST).collect();
                }
            }
            None => all.retain(|f| f.id != id),
        }
        self.keep_memories(&all)
    }

    pub fn clear_memory(&self) -> Result<()> {
        let _one = self.remembering.lock();
        self.keep_memories(&[])
    }

    /// For the system prompt.
    pub(crate) fn known_facts(&self) -> Option<String> {
        if !self.settings().memory {
            return None;
        }
        let all = self.memories();
        (!all.is_empty()).then(|| {
            let list: String = all.iter().map(|f| format!("\n- {}", f.text)).collect();
            format!("\n\nWhat you remember about the user from earlier chats. Use it only where it helps:{list}")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_once_and_forgets() {
        let t = tempfile::tempdir().unwrap();
        let c = Core::new(t.path().into(), |_| {}).unwrap();
        assert!(c.known_facts().is_none());
        assert!(c.remember("The user  likes Ferrari.").unwrap().is_some());
        assert!(c.remember("the user likes ferrari").unwrap().is_none());
        c.remember("The user is called Sam.").unwrap();
        assert!(c.known_facts().unwrap().contains("- The user likes Ferrari."));
        assert!(c.remember("The card is 4111 1111 1111 1111").is_err());
        assert!(c.remember("The user's password is hunter2").is_err());
        assert_eq!(c.forget("ferrari").unwrap(), ["The user likes Ferrari."]);
        assert!(c.forget("ferrari").unwrap().is_empty());
        let id = c.memories()[0].id.clone();
        c.edit_memory(&id, Some("The user is called Alex.")).unwrap();
        assert_eq!(c.memories()[0].text, "The user is called Alex.");
        c.edit_memory(&id, None).unwrap();
        assert!(c.memories().is_empty());
    }
}
