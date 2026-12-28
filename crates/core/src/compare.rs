//! The same question to several models, side by side.

use crate::catalog::{Model, Role};
use crate::conductor::{self, Turn, Watch, CHAT_PROMPT};
use crate::llm::{self, Delta};
use crate::store::Part;
use crate::{Core, Doing};
use anyhow::{bail, Result};
use futures_util::future::join_all;
use serde_json::json;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

pub const MOST: usize = 4;

/// The models the user chose for this, or a few different ones.
pub fn models(core: &Core) -> Vec<Model> {
    let s = core.settings();
    let mut all: Vec<Model> = core.ready_models().into_iter().filter(Model::is_text).collect();
    let picked: Vec<Model> = s.compare.iter().filter_map(|id| all.iter().find(|m| m.id == *id).cloned()).collect();
    if picked.len() > 1 {
        return picked.into_iter().take(MOST).collect();
    }
    let hw = core.hw();
    // Nothing goes to the internet that the user did not choose.
    all.retain(|m| !crate::services::is_cloud(&m.id) && m.fit(&hw) != crate::catalog::Fit::No);
    let main = core.pick(Role::Chat).ok().map(|m| m.id);
    all.sort_by_key(|m| (Some(&m.id) != main.as_ref(), !m.has(Role::Chat), std::cmp::Reverse(m.size())));
    all.truncate(3);
    all
}

enum News {
    Text(usize, String),
    Done(usize, Result<String>),
}

pub(crate) async fn run(t: &mut Turn, cancel: &CancellationToken) -> Result<()> {
    let core = t.core.clone();
    let all = models(&core);
    if all.len() < 2 {
        bail!("Comparing needs at least two chat models. Get another one on the Models page, or connect a free service.");
    }
    let first = t.msg.parts.len();
    for m in &all {
        t.push(Part::Step {
            title: m.name.clone(),
            job: "compare".into(),
            model: m.name.clone(),
            status: "running".into(),
            output: String::new(),
        });
    }
    core.status(&t.chat.id, Doing::Write, "Asking each model");
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let chat = t.chat.clone();
    // Models on the same card wait for each other by themselves; the rest answer at once.
    let ask = async |i: usize, m: &Model| -> Result<String> {
        let l = core.load(Role::Chat, Some(&m.id), Some(&chat.id)).await?;
        let mut watch = Watch::new();
        let mut body = json!({"messages": conductor::history(&chat, conductor::system(&core, CHAT_PROMPT), l.vision, l.context as usize * 6 / 10)});
        conductor::thinking(&mut body, core.settings().thinking.budget(0, l.context));
        let r = llm::chat(&core.local, &l, body, cancel, |d| match d {
            Delta::Text(s) => {
                watch.word();
                let _ = tx.send(News::Text(i, s.to_string()));
            }
            Delta::Thinking(_) => watch.word(),
            _ => {}
        })
        .await?;
        if r.text.trim().is_empty() {
            bail!("It gave an empty answer.");
        }
        let s = watch.stats(&r);
        Ok(if s.speed > 0.0 {
            format!("{:.0} words a second, done in {:.1} seconds", s.speed * 0.75, s.seconds)
        } else {
            format!("Done in {:.1} seconds", s.seconds)
        })
    };
    let work = join_all(all.iter().enumerate().map(|(i, m)| {
        let (ask, tx) = (&ask, &tx);
        async move {
            let r = ask(i, m).await;
            let _ = tx.send(News::Done(i, r));
        }
    }));
    tokio::pin!(work);
    let mut left = all.len();
    let mut shown = Instant::now();
    let mut over = false;
    while left > 0 {
        let news = tokio::select! {
            _ = &mut work, if !over => { over = true; continue }
            n = rx.recv() => n,
        };
        match news {
            Some(News::Text(i, s)) => {
                if let Part::Step { output, .. } = &mut t.msg.parts[first + i] {
                    output.push_str(&s);
                }
                if shown.elapsed() > Duration::from_millis(120) {
                    (0..all.len()).for_each(|i| t.sync(first + i));
                    shown = Instant::now();
                }
            }
            Some(News::Done(i, r)) => {
                left -= 1;
                if let Part::Step { output, status, model, .. } = &mut t.msg.parts[first + i] {
                    match r {
                        Ok(pace) => {
                            *status = "done".into();
                            *model = pace;
                        }
                        Err(e) => {
                            *status = "failed".into();
                            *output = format!("{e:#}");
                        }
                    }
                }
                t.sync(first + i);
            }
            None => break,
        }
    }
    if cancel.is_cancelled() {
        bail!("stopped");
    }
    Ok(())
}
