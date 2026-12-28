//! One message in, the right specialist out. The conductor model reads the
//! message and answers with a fixed JSON shape, then chat, code or image takes over.

use crate::catalog::{FileKind, Role};
use crate::images::{self, ImageRequest};
use crate::llm::{self, Delta, Reply};
use crate::settings::{new_id, EditMode, Thinking};
use crate::speech::SpeechRequest;
use crate::store::{now, save_chat, Ask, Chat, Choice, ImageInfo, MediaKind, Message, Part, Plan, Stats};
use crate::tools;
use crate::speed::Lane;
use crate::{compare, connect, memory, shelf, team, Core, Decision, Doing, Event, Route};
use anyhow::{bail, Result};
use base64::Engine as _;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio_util::sync::CancellationToken;

const MAX_STEPS: usize = 60;

const ASK_PROMPT: &str = "\n\nWhen you need to know something from the user before you can help, call the ask_user tool instead of writing the question. When the user wants to be interviewed or asked questions, call ask_user again and again, one to three questions at a time, each building on the last answers, until you know enough. Then sum up what you learned. Do not ask when you can simply answer.";

/// How often a chat model may ask in one answer. Enough for a long interview.
const MAX_ASKS: usize = 20;

pub const CHAT_PROMPT: &str = "You are the assistant in Lumus, an app that runs AI models on the user's own computer. Answer directly and plainly. Use Markdown when it helps. If you are not sure about something, say so.

The user can also ask in this chat for pictures, short videos, text read aloud, games and apps, changes to files on their computer, and new AI models to download. Other models handle those requests; you only see this conversation. The Library page has a button for short game sounds. Music is not possible in Lumus yet, so say so if asked.";

const SPEECH_PROMPT: &str = "Write exactly the words that should be spoken aloud for the user, and nothing else: no title, no notes, no stage directions, no Markdown. If the user gave the words, repeat them unchanged. If they point to something earlier in the conversation, use that text. If they ask for something new, such as a story or a greeting, write it. Write in English.";

pub const CODE_PROMPT: &str = "You are a careful programmer working in a folder on the user's computer. Use the tools to look at files and change them; do not paste whole files into your answer.

How to work:
- In an existing project, look at the relevant files before changing them and match their style.
- Write complete, working code. Leave no placeholders or unfinished parts.
- Prefer edit_file for small changes and write_file for new files.
- For a game or web page, unless told otherwise, make plain HTML, CSS and JavaScript that runs by opening index.html, with no build step and no downloads from the internet. Games need a start screen, clear controls, a way to lose or win, a restart, and must work at any window size.
- Give what you build its own look, with colours and type that suit its subject. No emoji as icons, no purple or blue gradient backgrounds, and no stack of rounded white cards unless asked for.
- When you need artwork, make_image can draw it. Drawing takes a while, so only use it when pictures matter. make_sound is instant and suits games: coins, jumps, hits, winning, losing.
- After the work is done, reply with a short summary of what you made or changed and how to use it.
- If a tool reports an error, read it and fix the cause.";

const SELF_PROMPT: &str = "You are changing the standing instructions (the system prompt) of an AI assistant because its user asked for a change. You get the current instructions and the request. Reply with the complete new instructions and nothing else: no comments, no quotes, no code fence. Keep everything that the request does not affect, word for word. Write to the assistant as \"you\". If the user asks to forget or undo a change, take it out.";

const ROUTE_PROMPT: &str = "You direct requests to the right specialist. Read the latest user message and choose a route:
- \"image\": the user wants a picture, photo, drawing, logo, wallpaper or other still artwork made.
- \"video\": the user wants a video, clip or animation made, or a picture brought to life.
- \"speech\": the user wants to hear something: text read aloud, a voice-over, a spoken story or greeting.
- \"code\": the user wants software built or changed, such as a game, website, app or script, or wants files in their project read, edited or run.
- \"models\": the user wants to know about, get or change the AI models in this app, for example \"get me a better coding model\" or \"which models do I have\".
- \"chat\": everything else, including questions about code that need no files, and requests for music.
For \"image\" and \"video\", write prompt: one detailed English description covering subject, setting, style, light and framing, and for a video what moves, keeping everything the user asked for. For every other route leave prompt empty.
Leave out the other fields unless they apply: shape for a picture or video, seconds for a video if a length was asked for, voice if a man's or woman's voice was asked for, model_kind and uncensored for models, and hard. Set hard to true only when a careful person would need to work the answer out step by step, such as maths, logic, planning or tricky debugging.";

fn plan(route: &str) -> Plan {
    Plan {
        route: route.into(),
        ..Default::default()
    }
}

/// The user picked the specialist, so their words go to it as they are.
pub fn plan_for(r: impl Into<Route>, ask: &str) -> Plan {
    let r = match r.into() {
        Route::Team => return plan("team"),
        Route::Connect => return plan("connect"),
        Route::Compare => return plan("compare"),
        Route::One(r) => r,
    };
    match r {
        Role::Chat => Plan {
            hard: true,
            ..plan("chat")
        },
        Role::Code => plan("code"),
        Role::Image => Plan {
            prompt: ask.into(),
            shape: "square".into(),
            ..plan("image")
        },
        Role::Video => Plan {
            prompt: ask.into(),
            shape: "wide".into(),
            ..plan("video")
        },
        Role::Speech => Plan {
            prompt: ask.into(),
            ..plan("speech")
        },
        // Nothing the chat is asked for.
        Role::Listen | Role::Embed => plan("chat"),
    }
}

const ROUTES: [&str; 9] = [
    "chat", "code", "image", "video", "speech", "models", "team", "self", "connect",
];

/// Longer messages are work for the big model, whatever the router thinks of them.
const LONG: usize = 5000;

fn role_of(route: &str) -> Role {
    match route {
        "code" => Role::Code,
        "image" => Role::Image,
        "video" => Role::Video,
        "speech" => Role::Speech,
        _ => Role::Chat,
    }
}

/// Routing by keyword, for when there is no text model to ask yet.
fn guess(ask: &str) -> Plan {
    let t = ask.to_lowercase();
    let has = |w: &[&str]| w.iter().any(|w| t.contains(w));
    let r = if has(&["video", "animate", "animation", "clip of"]) {
        Role::Video
    } else if has(&[
        "read this",
        "read aloud",
        "out loud",
        "say \"",
        "voice",
        "narrate",
    ]) {
        Role::Speech
    } else if has(&[
        "draw",
        "picture",
        "image",
        "photo",
        "painting",
        "logo",
        "wallpaper",
    ]) {
        Role::Image
    } else if has(&["game", "website", "script", "program", "app "]) {
        Role::Code
    } else {
        Role::Chat
    };
    plan_for(r, ask)
}

/// Reasoning is capped so a small model cannot circle on one question for minutes.
pub(crate) fn thinking(body: &mut Value, budget: u32) {
    let effort = match budget {
        0 => "low",
        1..=4096 => "medium",
        _ => "high",
    };
    body["chat_template_kwargs"] =
        json!({"enable_thinking": budget > 0, "reasoning_effort": effort});
    if budget > 0 {
        body["thinking_budget_tokens"] = json!(budget);
        body["reasoning_budget_message"] = json!("\n\nThat is enough thinking. Time to answer.\n");
    }
}

/// Keeps the message on disk and on screen in step.
pub(crate) struct Turn {
    pub core: Arc<Core>,
    pub chat: Chat,
    pub msg: Message,
    saved: Instant,
}

impl Turn {
    pub fn push(&mut self, p: Part) -> usize {
        self.msg.parts.push(p);
        let i = self.msg.parts.len() - 1;
        self.sync(i);
        i
    }

    pub fn sync(&mut self, i: usize) {
        self.core.emit(Event::Part {
            chat: self.chat.id.clone(),
            message: self.msg.id.clone(),
            index: i,
            part: self.msg.parts[i].clone(),
        });
        if self.saved.elapsed() > Duration::from_secs(3) {
            self.save();
        }
    }

    pub fn append(&mut self, thinking: bool, s: &str) {
        let same = match self.msg.parts.last() {
            Some(Part::Text { .. }) => !thinking,
            Some(Part::Thinking { .. }) => thinking,
            _ => false,
        };
        if !same {
            if s.trim().is_empty() {
                return;
            }
            let (doing, words) = if thinking {
                (Doing::Think, "Thinking")
            } else {
                (Doing::Write, "Writing")
            };
            self.core.status(&self.chat.id, doing, words);
            self.push(if thinking {
                Part::Thinking {
                    text: String::new(),
                }
            } else {
                Part::Text {
                    text: String::new(),
                }
            });
        }
        let i = self.msg.parts.len() - 1;
        if let Part::Text { text } | Part::Thinking { text } = &mut self.msg.parts[i] {
            text.push_str(s);
        }
        self.core.emit(Event::Delta {
            chat: self.chat.id.clone(),
            message: self.msg.id.clone(),
            index: i,
            text: s.to_string(),
        });
        if self.saved.elapsed() > Duration::from_secs(5) {
            self.save();
        }
    }

    pub fn tool(&mut self, i: usize, new_status: &str, out: Option<String>) {
        if let Part::Tool { status, output, .. } = &mut self.msg.parts[i] {
            *status = new_status.into();
            if let Some(o) = out {
                *output = tools::shorten(&o, 8000);
            }
        }
        self.sync(i);
    }

    fn save(&mut self) {
        self.saved = Instant::now();
        self.chat.updated = now();
        let mut c = self.chat.clone();
        c.messages.push(self.msg.clone());
        if let Err(e) = save_chat(&self.core.paths, &c) {
            tracing::error!("could not save chat: {e:#}");
        }
    }
}

pub fn title_from(text: &str) -> String {
    let t: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out: String = t.chars().take(46).collect();
    if t.chars().count() > 46 {
        if let Some(i) = out.rfind(' ').filter(|i| *i > 20) {
            out.truncate(i);
        }
        out.push('…');
    }
    if out.is_empty() {
        "New chat".into()
    } else {
        out
    }
}

pub(crate) fn slug(s: &str) -> String {
    let mut out = String::new();
    for w in s
        .to_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        if [
            "a", "an", "the", "me", "make", "create", "build", "please", "can", "you", "i", "want",
            "with", "for", "code", "write",
        ]
        .contains(&w)
        {
            continue;
        }
        if out.len() + w.len() > 32 {
            break;
        }
        if !out.is_empty() {
            out.push('-');
        }
        out.push_str(w);
    }
    if out.is_empty() {
        "project".into()
    } else {
        out
    }
}

fn new_project(base: &Path, title: &str) -> Result<PathBuf> {
    std::fs::create_dir_all(base)?;
    let s = slug(title);
    for n in 1..1000 {
        let p = base.join(if n == 1 {
            s.clone()
        } else {
            format!("{s}-{n}")
        });
        match std::fs::create_dir(&p) {
            Ok(()) => return Ok(p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    bail!("could not create a project folder")
}

/// Runs a whole turn. The user's message is already the last one in `chat`.
pub async fn run(core: Arc<Core>, chat: Chat, given: Option<Plan>, cancel: CancellationToken) {
    let msg = Message::new("assistant", vec![]);
    let id = chat.id.clone();
    core.emit(Event::Message {
        chat: id.clone(),
        message: msg.clone(),
    });
    let mut t = Turn {
        core: core.clone(),
        chat,
        msg,
        saved: Instant::now(),
    };
    if let Err(e) = turn(&mut t, given, &cancel).await {
        for i in 0..t.msg.parts.len() {
            if matches!(&t.msg.parts[i], Part::Tool { status, .. } if status == "running" || status == "waiting")
            {
                t.tool(i, "failed", None);
            }
            if let Part::Step { status, .. } = &mut t.msg.parts[i] {
                if status == "running" {
                    *status = "failed".into();
                    t.sync(i);
                }
            }
            if let Part::Question { status, .. } = &mut t.msg.parts[i] {
                if status == "waiting" {
                    *status = "skipped".into();
                    t.sync(i);
                }
            }
        }
        if cancel.is_cancelled() {
            t.push(Part::Error {
                text: "Stopped.".into(),
                hint: None,
            });
        } else {
            tracing::error!("turn failed: {e:#}");
            t.push(Part::Error {
                text: format!("{e:#}"),
                hint: None,
            });
        }
    }
    t.save();
    core.emit(Event::TurnDone {
        chat: id,
        message: t.msg.clone(),
        project: t.chat.project.clone(),
    });
}

async fn turn(t: &mut Turn, given: Option<Plan>, cancel: &CancellationToken) -> Result<()> {
    let core = t.core.clone();
    let ask = t.chat.messages.last().map(|m| m.text()).unwrap_or_default();
    let plan = match given {
        Some(p) => p,
        None if core.pick(Role::Chat).is_err() => guess(&ask),
        None => {
            core.status(&t.chat.id, Doing::Read, "Choosing a model");
            decide(t, cancel).await?
        }
    };
    tracing::info!("route: {}", plan.route);
    if plan.route == "models" {
        about_models(t, &plan);
        return Ok(());
    }
    let role = role_of(&plan.route);
    let can = core.settings().can;
    let off = match plan.route.as_str() {
        "image" if !can.draw => Some("Making pictures"),
        "video" if !can.film => Some("Making videos"),
        "speech" if !can.speak => Some("Reading aloud"),
        "self" if !can.change_prompt => Some("Changing my own instructions"),
        "code" if !can.edit_files && t.chat.project.is_none() => Some("Changing files"),
        _ => None,
    };
    if let Some(what) = off {
        t.push(Part::Text {
            text: format!("{what} is switched off. You can switch it on in Settings, under What the AI can do."),
        });
        return Ok(());
    }
    if core.pick(role).is_err() {
        offer(t, role, plan);
        return Ok(());
    }
    match plan.route.as_str() {
        "team" => return team::run(t, cancel).await,
        "connect" => return connect::turn::run(t, &plan, cancel).await,
        "self" => return change_prompt(t, cancel).await,
        "compare" => return compare::run(t, cancel).await,
        _ => {}
    }
    match role {
        Role::Image | Role::Video => {
            let m = core.pick(role)?;
            t.msg.model = Some(m.name.clone());
            t.push(Part::Handoff {
                to: plan.route.clone(),
                model: m.name.clone(),
            });
            let (width, height) = images::shape(&m, &plan.shape);
            let start = t.chat.messages.last().and_then(|m| {
                m.parts.iter().find_map(|p| match p {
                    Part::Attachment { kind, path, .. } if kind == "image" => Some(path.clone()),
                    _ => None,
                })
            });
            let prompt = if plan.prompt.trim().is_empty() {
                ask
            } else {
                plan.prompt
            };
            let i = picture(
                t,
                ImageRequest {
                    prompt,
                    width,
                    height,
                    video: role == Role::Video,
                    seconds: plan.seconds,
                    start,
                    ..Default::default()
                },
                cancel,
            )
            .await?;
            t.push(Part::Image(i));
            Ok(())
        }
        Role::Speech => speak(t, plan, cancel).await,
        Role::Code => code(t, None, None, cancel).await.map(|_| ()),
        Role::Chat | Role::Listen | Role::Embed => {
            answer(t, plan.hard, plan.model.as_deref(), cancel).await
        }
    }
}

fn choices(core: &Core, role: Role, uncensored: bool) -> Vec<Choice> {
    let dir = core.settings().models_dir;
    let all = core.models();
    crate::catalog::offer(&all, &core.hw(), role, uncensored, |m| m.installed(&dir))
        .into_iter()
        .map(|m| Choice {
            id: m.id.clone(),
            name: m.name.clone(),
            summary: m.summary.clone(),
            size: m.size(),
            fit: m.fit(&core.hw()),
            uncensored: m.uncensored,
        })
        .collect()
}

/// The request needs a model that is not here, so ask about getting one.
fn offer(t: &mut Turn, role: Role, plan: Plan) {
    let core = t.core.clone();
    let mut options = choices(&core, role, false);
    let coming = core.progress().into_iter().find(|p| {
        options.iter().any(|o| o.id == p.id)
            || core.models().iter().any(|m| m.id == p.id && m.has(role))
    });
    if let Some(p) = coming {
        if let (false, Some(m)) = (
            options.iter().any(|o| o.id == p.id),
            core.models().into_iter().find(|m| m.id == p.id),
        ) {
            options.push(Choice {
                id: m.id.clone(),
                name: m.name.clone(),
                summary: m.summary.clone(),
                size: m.size(),
                fit: m.fit(&core.hw()),
                uncensored: m.uncensored,
            });
        }
        t.push(Part::Text { text: format!("I need {} for this, and it is not completely downloaded yet. I'll carry on by myself once it is here.", p.name) });
        if let Err(e) = core.resume_download(&p.id) {
            t.push(Part::Error {
                text: format!("{e:#}"),
                hint: None,
            });
        }
        t.push(Part::Offer {
            role,
            status: "downloading".into(),
            options,
            chosen: Some(p.id),
            plan: Some(plan),
        });
        return;
    }
    if options.is_empty() {
        let text = match role {
            Role::Video => "Making video needs a graphics card with at least 4 GB of its own memory, and I can't find one in this PC. I can draw a picture instead if you like.".into(),
            _ => format!("I need a {} model for this, and none of the ones I know run on this PC.", role.word()),
        };
        t.push(Part::Text { text });
        return;
    }
    let text = match role {
        Role::Image => "I can draw that, but there is no picture model on this PC yet. Shall I download one? I'll start drawing as soon as it's here.",
        Role::Video => "I can make that video, but there is no video model on this PC yet. Shall I download one? I'll start as soon as it's here.",
        Role::Speech => "I can say that out loud, but I don't have a voice yet. Shall I download one? You'll hear it as soon as it's here.",
        Role::Listen | Role::Embed => "There is no model for that on this PC yet. Shall I download one?",
        Role::Code => "I can build that, but there is no coding model on this PC yet. Shall I download one? I'll start as soon as it's here.",
        Role::Chat => "I need a chat model before I can answer. Shall I download one? You'll get your answer as soon as it's here.",
    };
    t.push(Part::Text { text: text.into() });
    t.push(Part::Offer {
        role,
        status: "waiting".into(),
        options,
        chosen: None,
        plan: Some(plan),
    });
}

/// "Which models do I have", "get me a better one for coding".
fn about_models(t: &mut Turn, plan: &Plan) {
    let core = t.core.clone();
    let dir = core.settings().models_dir;
    let role = Role::JOBS
        .into_iter()
        .find(|r| serde_json::to_value(r).is_ok_and(|v| v == plan.model_kind.as_str()));
    let mine: Vec<_> = core
        .models()
        .into_iter()
        .filter(|m| m.installed(&dir) && role.is_none_or(|r| m.has(r)))
        .collect();
    let mut text = String::new();
    if mine.is_empty() {
        text.push_str(&format!(
            "You have no {}models yet.",
            role.map(|r| format!("{} ", r.word())).unwrap_or_default()
        ));
    } else {
        text.push_str("On this PC now:\n\n");
        for m in &mine {
            let jobs = m
                .roles
                .iter()
                .map(|r| r.word())
                .collect::<Vec<_>>()
                .join(" and ");
            text.push_str(&format!("- **{}** for {jobs}\n", m.name));
        }
    }
    let role = role.or(plan.uncensored.then_some(Role::Chat));
    let options = role
        .map(|r| choices(&core, r, plan.uncensored))
        .unwrap_or_default();
    if role.is_none() {
        text.push_str("\n\nTell me what you want one for, such as coding, pictures, video or an uncensored chat, and I'll suggest what runs best here. You can remove and switch models on the Models page.");
    } else if options.is_empty() {
        text.push_str("\n\nThere is nothing else in my list that fits. On the Models page you can search Hugging Face for more.");
    } else {
        text.push_str("\n\nThese also run on this PC. Want one?");
    }
    t.push(Part::Text { text });
    if let (Some(role), false) = (role, options.is_empty()) {
        t.push(Part::Offer {
            role,
            status: "waiting".into(),
            options,
            chosen: None,
            plan: None,
        });
    }
}

async fn speak(t: &mut Turn, plan: Plan, cancel: &CancellationToken) -> Result<()> {
    let core = t.core.clone();
    let voice = core.pick(Role::Speech)?;
    let mut words = plan.prompt.trim().to_string();
    if words.is_empty() {
        let l = core.load(Role::Chat, None, Some(&t.chat.id)).await?;
        core.status(&t.chat.id, Doing::Write, "Writing the words");
        let mut body = json!({"messages": history(&t.chat, SPEECH_PROMPT.into(), false, l.context as usize * 6 / 10)});
        thinking(&mut body, 0);
        words = llm::chat(&core.local, &l, body, cancel, |d| {
            if let Delta::Text(s) = d {
                t.append(false, s)
            }
        })
        .await?
        .text;
    }
    t.msg.model = Some(voice.name.clone());
    t.push(Part::Handoff {
        to: "speech".into(),
        model: voice.name,
    });
    let id = t.chat.id.clone();
    let i = core
        .speak(
            SpeechRequest {
                text: words,
                voice: plan.voice,
            },
            Some(&id),
            cancel,
        )
        .await?;
    t.push(Part::Image(i));
    Ok(())
}

/// The model writes its new system prompt; nothing changes until the user has read it and agreed.
async fn change_prompt(t: &mut Turn, cancel: &CancellationToken) -> Result<()> {
    let core = t.core.clone();
    let s = core.settings();
    let now = own_or(&s.chat_prompt, CHAT_PROMPT);
    let l = core.load(Role::Chat, None, Some(&t.chat.id)).await?;
    t.msg.model = Some(l.name.clone());
    core.status(&t.chat.id, Doing::Write, "Rewriting its instructions");
    let ask = t.chat.messages.last().map(for_history).unwrap_or_default();
    let mut body = json!({"messages": [
        {"role": "system", "content": SELF_PROMPT},
        {"role": "user", "content": format!("Current instructions:\n{now}\n\nRequest from the user:\n{}", tools::shorten(&ask, 6000))},
    ], "temperature": 0.3});
    thinking(&mut body, 0);
    let r = llm::chat(&core.local, &l, body, cancel, |_| {}).await?;
    drop(l);
    let new = r.text.trim().trim_matches('`').trim().to_string();
    if r.cut_off || new.is_empty() || new.len() > 20_000 {
        bail!("The model did not manage to write new instructions. You can edit them yourself in Settings.");
    }
    if new == now.trim() {
        t.push(Part::Text {
            text: "My instructions already say that, so nothing was changed.".into(),
        });
        return Ok(());
    }
    let i = t.push(Part::Tool {
        id: new_id(),
        name: "change_prompt".into(),
        title: "Change its own instructions".into(),
        status: "running".into(),
        output: String::new(),
        diff: Some(tools::diff(now, &new)),
    });
    let text = if approve(t, i, cancel).await? == Decision::Deny {
        t.tool(i, "denied", None);
        "I left my instructions as they were."
    } else {
        // Read again: the settings may have changed while the question was open.
        let mut s = core.settings();
        s.chat_prompt = new;
        core.set_settings(s).await?;
        t.tool(i, "done", None);
        "Done. I will follow this from your next message on. You can edit it or go back to the original in Settings."
    };
    t.push(Part::Text { text: text.into() });
    Ok(())
}

pub(crate) fn own_or<'a>(own: &'a str, built_in: &'a str) -> &'a str {
    if own.trim().is_empty() {
        built_in
    } else {
        own
    }
}

pub(crate) async fn picture(
    t: &mut Turn,
    r: ImageRequest,
    cancel: &CancellationToken,
) -> Result<ImageInfo> {
    t.core
        .clone()
        .draw(r, Some(t.chat.id.clone()), cancel)
        .await
}

async fn decide(t: &mut Turn, cancel: &CancellationToken) -> Result<Plan> {
    let core = t.core.clone();
    let body = route_body(&core, &t.chat);
    let l = core.load_for(false, Some(&t.chat.id)).await?;
    core.status(&t.chat.id, Doing::Read, "Reading your message");
    let r = llm::chat(&core.local, &l, body, cancel, |_| {}).await?;
    drop(l);
    // A wrong guess here should never cost the user their answer.
    Ok(parse_plan(&r.text).unwrap_or_else(|| {
        tracing::warn!(
            "routing answer was not usable: {}",
            tools::shorten(&r.text, 300)
        );
        plan("chat")
    }))
}

fn route_body(core: &Core, chat: &Chat) -> Value {
    let recent: Vec<String> = chat
        .messages
        .iter()
        .rev()
        .skip(1)
        .take(3)
        .map(|m| format!("{}: {}", m.role, tools::shorten(&for_history(m), 600)))
        .collect();
    let last = chat.messages.last().map(for_history).unwrap_or_default();
    let mut u = String::new();
    if chat.project.is_some() {
        u.push_str("A project folder is open.\n");
    }
    if !recent.is_empty() {
        u.push_str("Earlier messages:\n");
        u.extend(recent.iter().rev().map(|r| format!("{r}\n")));
    }
    u.push_str(&format!(
        "\nLatest user message:\n{}",
        tools::shorten(&last, 6000)
    ));
    let s = core.settings();
    let mut routes = ROUTES.to_vec();
    let links = connect::turn::rules(core);
    routes.retain(|r| {
        (*r != "connect" || links.is_some())
            && (*r != "team" || s.team)
            && (*r != "self" || s.can.change_prompt)
    });
    let mut rules = ROUTE_PROMPT.to_string();
    if s.team {
        rules.push_str("\nThere is one more route, \"team\": a big job with several different parts that need different specialists, for example a game with its own drawn artwork and a written story. Use it only for those; one specialist is quicker for everything else.");
    }
    if s.can.change_prompt {
        rules.push_str("\nThere is one more route, \"self\": the user wants to change how you behave from now on, such as your tone, your name, your rules or your system prompt. Not for a wish about a single answer.");
    }
    let mut ids = vec![];
    if let Some((text, on)) = links {
        rules.push_str(&text);
        ids = on;
    }
    let mut schema = json!({
        "type": "object",
        "properties": {
            "route": {"type": "string", "enum": routes},
            "prompt": {"type": "string"},
            "shape": {"type": "string", "enum": ["square", "wide", "tall"]},
            "seconds": {"type": "integer"},
            "voice": {"type": "string", "enum": ["female", "male"]},
            "model_kind": {"type": "string", "enum": ["chat", "code", "image", "video", "speech"]},
            "uncensored": {"type": "boolean"},
            "hard": {"type": "boolean"}
        },
        "required": ["route", "prompt"],
        "additionalProperties": false
    });
    if !ids.is_empty() {
        schema["properties"]["connector"] = json!({"type": "string", "enum": ids});
    }
    json!({
        "messages": [{"role": "system", "content": rules}, {"role": "user", "content": u}],
        "temperature": 0.2, "max_tokens": 500, "id_slot": Lane::Route as u32,
        "chat_template_kwargs": {"enable_thinking": false},
        "response_format": {"type": "json_schema", "json_schema": {"name": "plan", "strict": true, "schema": schema}},
    })
}

fn parse_plan(s: &str) -> Option<Plan> {
    let (a, b) = (s.find('{')?, s.rfind('}')?);
    let mut p: Plan = serde_json::from_str(s.get(a..=b)?).ok()?;
    if !["image", "video"].contains(&p.route.as_str()) {
        p.prompt.clear();
    }
    ROUTES.contains(&p.route.as_str()).then_some(p)
}

/// Earlier turns as plain text, with tool work reduced to one line each.
fn answers(asks: &[Ask]) -> String {
    asks.iter()
        .map(|a| {
            let said = if a.answer.is_empty() {
                "(no answer, decide yourself)"
            } else {
                &a.answer
            };
            format!("Question: {}\nAnswer of the user: {said}", a.question)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Shows the questions of a model in the chat and waits for what the user says.
async fn ask_user(t: &mut Turn, a: &Value, cancel: &CancellationToken) -> Result<String> {
    // Small models like to leave the list out and send a single question.
    let one = [a.clone()];
    let list = a["questions"].as_array().map_or(&one[..], |v| v);
    let text = |v: &Value| tools::shorten(v.as_str().unwrap_or("").trim(), 600);
    let asks: Vec<Ask> = list
        .iter()
        .map(|q| {
            let mut options: Vec<String> = vec![];
            for o in q["options"].as_array().into_iter().flatten().map(text) {
                if !o.is_empty() && !options.contains(&o) && options.len() < 6 {
                    options.push(o);
                }
            }
            Ask {
                question: text(if q.is_string() { q } else { &q["question"] }),
                options,
                many: q["many"].as_bool().unwrap_or(false),
                answer: String::new(),
            }
        })
        .filter(|q| !q.question.is_empty())
        .take(4)
        .collect();
    if asks.is_empty() {
        bail!("questions is missing");
    }
    let id = new_id();
    let rx = t.core.wait_for_reply(&id);
    let i = t.push(Part::Question {
        id,
        status: "waiting".into(),
        asks,
    });
    t.core
        .status(&t.chat.id, Doing::Wait, "Waiting for your answer");
    let said = tokio::select! {
        _ = cancel.cancelled() => bail!("stopped"),
        r = rx => r.unwrap_or_default(),
    };
    let Part::Question { status, asks, .. } = &mut t.msg.parts[i] else {
        bail!("not a question")
    };
    for (q, s) in asks.iter_mut().zip(said) {
        q.answer = tools::shorten(s.trim(), 8000);
    }
    let any = asks.iter().any(|q| !q.answer.is_empty());
    *status = if any { "done" } else { "skipped" }.into();
    let out = if any {
        answers(asks)
    } else {
        "The user skipped the questions. Go on with your best guess and do not ask again.".into()
    };
    t.sync(i);
    Ok(out)
}

pub(crate) fn for_history(m: &Message) -> String {
    let mut out: Vec<String> = vec![];
    for p in &m.parts {
        match p {
            Part::Text { text } => out.push(text.clone()),
            Part::Tool { title, status, .. } => out.push(format!("[{title}: {status}]")),
            Part::Step {
                title,
                job,
                status,
                output,
                ..
            } => out.push(format!(
                "[{job} helper, {title}: {status}]\n{}",
                tools::shorten(output, 1500)
            )),
            Part::Image(i) if i.kind == MediaKind::Audio => out.push("[read this out loud]".into()),
            Part::Image(i) => out.push(format!("[made a {}: {}]", i.kind.word(), i.prompt)),
            Part::Offer { .. } => out.push("[offered to download a model]".into()),
            Part::Question { asks, .. } => out.push(answers(asks)),
            Part::Attachment { name, kind, .. } => out.push(format!("[attached {kind}: {name}]")),
            _ => {}
        }
    }
    if m.undone {
        out.push("[the user undid these file changes]".into());
    }
    out.join("\n")
}

fn user_content(m: &Message, vision: bool) -> Value {
    let mut text = m.text();
    let mut pics = vec![];
    for p in &m.parts {
        let Part::Attachment { name, kind, path } = p else {
            continue;
        };
        if kind == "image" {
            match std::fs::read(path) {
                Ok(b) if vision => {
                    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("png").to_lowercase();
                    let mime = if ext == "jpg" { "jpeg".to_string() } else { ext };
                    pics.push(json!({"type":"image_url","image_url":{"url": format!("data:image/{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(b))}}));
                }
                _ => text.push_str(&format!("\n\n[The user attached a picture, {name}, but this model cannot see pictures. Tell them so.]")),
            }
        } else if let Ok(b) = std::fs::read(path) {
            text.push_str(&format!(
                "\n\nAttached file {name}:\n```\n{}\n```",
                tools::shorten(&String::from_utf8_lossy(&b), 60_000)
            ));
        }
    }
    if pics.is_empty() {
        return json!(text);
    }
    pics.push(json!({"type":"text","text": text}));
    json!(pics)
}

/// A guess at the size of a message without reading its files.
fn weigh(m: &Message) -> usize {
    let files: usize = m
        .parts
        .iter()
        .map(|p| match p {
            Part::Attachment { kind, .. } if kind == "image" => 1200,
            Part::Attachment { path, .. } => {
                path.metadata().map_or(0, |m| (m.len() as usize).min(60_000) / 3)
            }
            _ => 0,
        })
        .sum();
    let words = if m.role == "user" { m.text() } else { for_history(m) };
    words.len() / 3 + 8 + files
}

/// Where the part of a chat starts that the model still gets to see. When a chat grows too long
/// a good piece goes at once. Dropping a little with every message would change the start each
/// time, and the model would have to read all of it again.
fn first_seen(sizes: &[usize], budget: usize) -> usize {
    let (mut from, mut sum) = (0, 0);
    for (i, n) in sizes.iter().enumerate() {
        sum += n;
        if sum > budget {
            while from < i && sum > budget * 6 / 10 {
                sum -= sizes[from];
                from += 1;
            }
        }
    }
    from
}

pub(crate) fn history(chat: &Chat, system: String, vision: bool, budget: usize) -> Vec<Value> {
    let sizes: Vec<usize> = chat.messages.iter().map(weigh).collect();
    // The newest message always goes in; the engine reports it if that alone is too long.
    let from = first_seen(&sizes, budget.saturating_sub(system.len() / 3));
    let mut msgs: Vec<Value> = chat.messages[from..]
        .iter()
        .map(|m| {
            if m.role == "user" {
                json!({"role":"user","content": user_content(m, vision)})
            } else {
                json!({"role":"assistant","content": for_history(m)})
            }
        })
        .collect();
    // Chat templates of several models refuse a conversation that opens with an answer.
    while msgs.first().is_some_and(|m| m["role"] == "assistant") {
        msgs.remove(0);
    }
    msgs.insert(0, json!({"role":"system","content": system}));
    msgs
}

pub(crate) fn system(core: &Core, base: &str) -> String {
    let s = core.settings();
    let date = time::OffsetDateTime::now_local()
        .unwrap_or_else(|_| time::OffsetDateTime::now_utc())
        .date();
    let mut p = format!("{base}\n\nToday is {date}.");
    if !s.instructions.trim().is_empty() {
        p.push_str(&format!(
            "\n\nThe user's own instructions:\n{}",
            s.instructions.trim()
        ));
    }
    p
}

/// What the chat model may do besides answering, and what it is told about that.
fn extras(core: &Core) -> (String, Vec<Value>) {
    let s = core.settings();
    let (mut rules, mut specs) = (String::new(), vec![]);
    if s.ask_me {
        rules.push_str(ASK_PROMPT);
        specs.push(tools::ask_spec());
    }
    if s.memory {
        rules.push_str(memory::PROMPT);
        specs.extend(memory::specs());
    }
    if !s.shelf.is_empty() {
        rules.push_str(shelf::PROMPT);
        specs.push(shelf::spec());
    }
    (rules, specs)
}

/// The system prompt of the chat without its tools.
fn chat_rules(core: &Core) -> String {
    let rules = match core.own() {
        Some(m) if !m.prompt.trim().is_empty() => m.prompt,
        _ => own_or(&core.settings().chat_prompt, CHAT_PROMPT).to_string(),
    };
    let mut rules = system(core, &rules);
    rules.push_str(&core.known_facts().unwrap_or_default());
    rules
}

/// Lets the model read what the next message will start with, while the user still writes it.
pub(crate) async fn read_ahead(core: &Arc<Core>, chat: Option<&str>) -> Result<()> {
    let cancel = CancellationToken::new();
    *core.ready_stop.lock() = cancel.clone();
    let l = core.load_for(false, None).await?;
    if l.lanes < 2 || cancel.is_cancelled() {
        return Ok(());
    }
    let mut c = match chat {
        Some(id) => crate::store::load_chat(&core.paths, id)?,
        None => Chat::default(),
    };
    c.messages.push(Message::new("user", vec![Part::Text { text: ".".into() }]));
    let mut route = route_body(core, &c);
    if let Some(b) = route.as_object_mut() {
        b.remove("response_format");
    }
    let (more, specs) = extras(core);
    let budget = l.context as usize * 6 / 10;
    let mut body = json!({"messages": history(&c, chat_rules(core) + &more, l.vision, budget), "id_slot": Lane::Chat as u32});
    thinking(&mut body, 0);
    if !specs.is_empty() {
        body["tools"] = json!(specs);
    }
    for mut b in [body, route] {
        b["max_tokens"] = json!(1);
        llm::chat(&core.local, &l, b, &cancel, |_| {}).await?;
    }
    Ok(())
}

/// The model for an answer: the one the user named, or the small or the big one.
async fn answerer(t: &Turn, hard: bool, model: Option<&str>) -> Result<crate::stage::Lease> {
    let core = t.core.clone();
    let id = Some(t.chat.id.as_str());
    if let Some(m) = model {
        return core.load(Role::Chat, Some(m), id).await;
    }
    let last = t.chat.messages.last();
    let has = |kind: &str| {
        last.is_some_and(|m| m.parts.iter().any(|p| matches!(p, Part::Attachment { kind: k, .. } if k == kind)))
    };
    let long = last.is_some_and(|m| m.text().len() > LONG);
    let hard = match core.settings().thinking {
        Thinking::Low => false,
        Thinking::High => true,
        _ => hard || long || has("file"),
    };
    if has("image") {
        // Whichever of the two can look at it, the fitting one first.
        let sees = |id: &Option<String>| {
            let m = match id {
                Some(id) => core.installed_model(id),
                None => core.pick(Role::Chat),
            };
            m.is_ok_and(|m| m.files.iter().any(|f| f.kind == FileKind::Vision))
        };
        for h in [hard, !hard] {
            let m = core.model_for(h).await;
            if sees(&m) {
                return core.load(Role::Chat, m.as_deref(), id).await;
            }
        }
    }
    core.load_for(hard, id).await
}

/// Follows an answer as it comes and times it.
pub(crate) struct Watch {
    began: Instant,
    first: Option<Duration>,
}

impl Watch {
    pub fn new() -> Self {
        Self {
            began: Instant::now(),
            first: None,
        }
    }
    pub fn word(&mut self) {
        self.first.get_or_insert_with(|| self.began.elapsed());
    }
    pub fn stats(&self, r: &Reply) -> Stats {
        let all = self.began.elapsed();
        let writing = all.saturating_sub(self.first.unwrap_or(all)).as_secs_f32();
        let n = |k: &str| r.timings[k].as_f64();
        // A service does not count for us, so this is about four letters for each piece.
        let guess = (r.text.len() + r.thinking.len()) as f32 / 4.0;
        let tokens = n("predicted_n").map_or(guess, |n| n as f32);
        Stats {
            first: self.first.unwrap_or(all).as_secs_f32(),
            seconds: all.as_secs_f32(),
            tokens: tokens as u32,
            speed: n("predicted_per_second")
                .map_or_else(|| if writing > 0.2 { tokens / writing } else { 0.0 }, |n| n as f32),
        }
    }
}

pub(crate) async fn answer(
    t: &mut Turn,
    hard: bool,
    model: Option<&str>,
    cancel: &CancellationToken,
) -> Result<()> {
    let core = t.core.clone();
    let mut watch = Watch::new();
    let l = answerer(t, hard, model).await?;
    t.msg.model = Some(l.name.clone());
    let budget = core
        .settings()
        .thinking
        .budget(if hard { 2048 } else { 0 }, l.context);
    core.status(&t.chat.id, Doing::Read, "Reading the chat");
    let own = core.own();
    let rules = chat_rules(&core);
    let (more, specs) = extras(&core);
    let mut can = !specs.is_empty();
    let mut body = json!({
        "messages": history(&t.chat, format!("{rules}{more}"), l.vision, l.context as usize * 6 / 10),
        "id_slot": Lane::Chat as u32,
    });
    if let Some(m) = &own {
        t.msg.model = Some(format!("{} ({})", m.name, l.name));
        if let Some(n) = m.temperature {
            body["temperature"] = json!(n);
        }
    }
    thinking(&mut body, budget);
    if can {
        body["tools"] = json!(specs);
    }
    let mut round = 0;
    let mut stats = Stats::default();
    let r = loop {
        let before = t.msg.parts.len();
        let r = llm::chat(&core.local, &l, body.clone(), cancel, |d| match d {
            Delta::Text(s) => {
                watch.word();
                t.append(false, s)
            }
            Delta::Thinking(s) => {
                watch.word();
                t.append(true, s)
            }
            Delta::Reading(n) => core.status(&t.chat.id, Doing::Read, &format!("Reading the chat, {n}%")),
            Delta::Tool(..) => {}
        })
        .await;
        let r = match r {
            // Some models were made without tools and refuse a request that has any.
            Err(e)
                if can && round == 0 && !cancel.is_cancelled() && t.msg.parts.len() == before =>
            {
                tracing::warn!("asking without tools: {e:#}");
                can = false;
                body["messages"][0]["content"] = json!(rules);
                body.as_object_mut().map(|b| b.remove("tools"));
                continue;
            }
            r => r?,
        };
        if let (Some(by), None) = (&r.by, &own) {
            t.msg.model = Some(by.clone());
        }
        let now = watch.stats(&r);
        stats = Stats {
            tokens: stats.tokens + now.tokens,
            ..now
        };
        if r.calls.is_empty() || !can {
            break r;
        }
        let calls: Vec<Value> = r
            .calls
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let args = if serde_json::from_str::<Value>(&c.arguments).is_ok_and(|v| v.is_object()) { c.arguments.clone() } else { "{}".into() };
                json!({"id": call_id(&c.id, round, i), "type":"function","function":{"name": c.name, "arguments": args}})
            })
            .collect();
        let mut news = vec![json!({"role":"assistant","content": r.text, "tool_calls": calls})];
        for (i, c) in r.calls.iter().enumerate() {
            let a = serde_json::from_str::<Value>(&c.arguments).unwrap_or_default();
            let out = chat_tool(t, &c.name, &a, cancel).await;
            if cancel.is_cancelled() {
                bail!("stopped");
            }
            let text = out.unwrap_or_else(|e| format!("Error: {e:#}"));
            news.push(
                json!({"role":"tool","tool_call_id": call_id(&c.id, round, i), "content": text}),
            );
        }
        if let Some(m) = body["messages"].as_array_mut() {
            m.extend(news);
        }
        round += 1;
        if round >= MAX_ASKS {
            body["tool_choice"] = json!("none");
            can = false;
        }
        let asked = r.calls.iter().any(|c| c.name == "ask_user");
        core.status(&t.chat.id, Doing::Read, if asked { "Reading your answer" } else { "Thinking it over" });
    };
    t.msg.stats = Some(stats);
    if r.cut_off {
        t.push(Part::Error {
            text: "The answer was cut off because the chat has filled the model's memory.".into(),
            hint: Some("Start a new chat, or raise the context size in Settings.".into()),
        });
    } else if r.text.trim().is_empty() && !t.msg.parts.iter().any(|p| matches!(p, Part::Text { .. })) {
        bail!("The model gave an empty answer. Try again, or pick another model.");
    }
    Ok(())
}

/// The few tools of the chat model. None of them can change a file or reach the internet.
async fn chat_tool(t: &mut Turn, name: &str, a: &Value, cancel: &CancellationToken) -> Result<String> {
    if name == "ask_user" {
        return ask_user(t, a, cancel).await;
    }
    let core = t.core.clone();
    let s = core.settings();
    let text = |k: &str| a[k].as_str().unwrap_or("").trim().to_string();
    let mut show = |title: String, output: String| {
        t.push(Part::Tool {
            id: new_id(),
            name: name.into(),
            title,
            status: "done".into(),
            output,
            diff: None,
        });
    };
    match name {
        "remember" if s.memory => Ok(match core.remember(&text("fact"))? {
            Some(f) => {
                show(format!("Remembered: {f}"), String::new());
                "Remembered. Now answer the user.".into()
            }
            None => "You already knew that. Now answer the user.".into(),
        }),
        "forget" if s.memory => {
            let gone = core.forget(&text("fact"))?;
            for f in &gone {
                show(format!("Forgot: {f}"), String::new());
            }
            Ok(if gone.is_empty() {
                "Nothing like that was remembered.".into()
            } else {
                "Forgotten. Now answer the user.".into()
            })
        }
        "look_up" if !s.shelf.is_empty() => {
            let ask = text("words");
            core.status(&t.chat.id, Doing::Read, "Looking through your files");
            let hits = core.look_up(&ask).await?;
            let out = shelf::report(&hits);
            let title = format!("Looked up \"{}\"", tools::shorten(&ask, 80));
            t.push(Part::Tool {
                id: new_id(),
                name: name.into(),
                title,
                status: "done".into(),
                output: out.clone(),
                diff: None,
            });
            Ok(out)
        }
        _ => bail!("There is no tool called {name}"),
    }
}

/// Makes the folder for a chat that has none yet.
pub(crate) fn project(t: &mut Turn) -> Result<PathBuf> {
    let core = t.core.clone();
    if t.chat.project.is_none() {
        let p = new_project(&core.settings().projects_dir, &t.chat.title)?;
        t.chat.project = Some(p.clone());
        core.emit(Event::Project {
            chat: t.chat.id.clone(),
            path: p,
        });
    }
    tools::root(t.chat.project.as_deref().expect("set above"))
}

/// Works in the project folder until the model says it is done, and returns its last words.
/// A lead model passes the helper to use and its share of the job.
pub(crate) async fn code(
    t: &mut Turn,
    helper: Option<&str>,
    task: Option<&str>,
    cancel: &CancellationToken,
) -> Result<String> {
    let core = t.core.clone();
    if helper.is_none() {
        let model = core.pick(Role::Code)?;
        t.msg.model = Some(model.name.clone());
        t.push(Part::Handoff {
            to: "code".into(),
            model: model.name,
        });
    }
    let root = project(t)?;
    let can = core.settings().can;
    let sys = format!(
        "{}\n\nThe project folder is \"{}\". Its files:\n{}",
        system(&core, own_or(&core.settings().code_prompt, CODE_PROMPT)),
        root.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        tools::shorten(&tools::list(&root, "")?, 4000)
    );
    let sys = if core.settings().whole_pc {
        format!("{sys}\n\nYou may also read elsewhere on this PC: give list_files or read_file a full path such as C:\\Users\\name\\Documents. Changing files only works inside the project folder.")
    } else {
        sys
    };

    let asks = helper.is_none() && task.is_none() && core.settings().ask_me;
    let ctx = core.settings().context as usize;
    let mut msgs: Vec<Value> = vec![];
    let mut empty = 0;
    let mut repeat: (String, usize) = Default::default();
    let mut by: Option<String> = None;
    for step in 0..MAX_STEPS {
        // Held for one answer at a time, so drawing a picture in between can use the card.
        let l = core.load(Role::Code, helper, Some(&t.chat.id)).await?;
        if step == 0 {
            msgs = history(
                &t.chat,
                sys.clone(),
                l.vision,
                ctx.min(l.context as usize) / 2,
            );
            if let Some(task) = task {
                msgs = vec![
                    json!({"role": "system", "content": sys}),
                    json!({"role": "user", "content": task}),
                ];
            }
        }
        compact(&mut msgs, l.context as usize * 7 / 10);
        if let (Some(by), None) = (&by, helper) {
            t.msg.model = Some(by.clone());
        }
        core.status(
            &t.chat.id,
            Doing::Read,
            if step == 0 {
                "Reading your request"
            } else {
                "Working"
            },
        );
        let mut specs = tools::specs(&can);
        // A helper works for the lead model, which knows what the user wants.
        if let (true, Some(s)) = (asks, specs.as_array_mut()) {
            s.push(tools::ask_spec());
        }
        let mut body = json!({"messages": msgs, "tools": specs, "temperature": 0.6});
        thinking(&mut body, core.settings().thinking.budget(3072, l.context));
        let mut told = 0;
        let id = t.chat.id.clone();
        let r: Reply = llm::chat(&core.local, &l, body, cancel, |d| match d {
            Delta::Text(s) => t.append(false, s),
            Delta::Thinking(s) => t.append(true, s),
            Delta::Tool(name, n) => {
                if n >= told + 400 || told == 0 {
                    told = n.max(1);
                    let what = match name {
                        "write_file" | "edit_file" => {
                            format!("Writing code, {:.1} KB so far", n as f64 / 1000.0)
                        }
                        _ => "Working".into(),
                    };
                    core.status(&id, Doing::Write, &what);
                }
            }
            Delta::Reading(n) => core.status(&id, Doing::Read, &format!("Reading, {n}%")),
        })
        .await?;
        drop(l);
        by = r.by.clone().or(by);

        if r.calls.is_empty() {
            if r.cut_off {
                bail!("The model ran out of room before it finished. Raise the context size in Settings, or ask for a smaller step.");
            }
            if r.text.trim().is_empty() {
                empty += 1;
                if empty > 1 {
                    bail!("The coding model stopped without an answer. Try again, or pick another coding model.");
                }
                msgs.push(json!({"role":"user","content":"Please continue, or summarise what you did if you are finished."}));
                continue;
            }
            return Ok(r.text);
        }

        let calls: Vec<Value> = r
            .calls
            .iter()
            .enumerate()
            .map(|(i, c)| {
                // A broken call sent back as it is makes some chat templates fail on every later step.
                let args = if serde_json::from_str::<Value>(&c.arguments).is_ok_and(|v| v.is_object()) { c.arguments.clone() } else { "{}".into() };
                json!({"id": call_id(&c.id, step, i), "type":"function","function":{"name": c.name, "arguments": args}})
            })
            .collect();
        msgs.push(json!({"role":"assistant","content": r.text, "tool_calls": calls}));

        let sig = r
            .calls
            .iter()
            .map(|c| format!("{}{}", c.name, c.arguments))
            .collect::<String>();
        repeat = if sig == repeat.0 {
            (sig, repeat.1 + 1)
        } else {
            (sig, 0)
        };
        if repeat.1 >= 3 {
            bail!("The coding model got stuck repeating the same step, so it was stopped. Try rewording the request, or pick a stronger coding model.");
        }

        for (i, c) in r.calls.iter().enumerate() {
            if cancel.is_cancelled() {
                bail!("stopped");
            }
            let out = match serde_json::from_str::<Value>(&c.arguments) {
                Ok(a) if asks && c.name == "ask_user" => ask_user(t, &a, cancel).await,
                Ok(a) if a.is_object() => use_tool(t, &root, &c.name, &a, cancel).await,
                _ if r.cut_off => Err(anyhow::anyhow!("The call was cut off because it was too long. Write the file in smaller pieces.")),
                _ => Err(anyhow::anyhow!("The arguments were not valid JSON. Try again.")),
            };
            if cancel.is_cancelled() {
                bail!("stopped");
            }
            let text = match out {
                Ok(s) => s,
                Err(e) => format!("Error: {e:#}"),
            };
            msgs.push(json!({"role":"tool","tool_call_id": call_id(&c.id, step, i), "content": tools::shorten(&text, 50_000)}));
        }
    }
    bail!("The coding model used all {MAX_STEPS} steps for one message. Say \"continue\" to let it keep going.")
}

pub(crate) fn call_id(id: &str, step: usize, i: usize) -> String {
    if id.is_empty() {
        format!("call{step:03}{i:02}")
    } else {
        id.to_string()
    }
}

/// Makes room by dropping the contents of old tool results and old file writes.
pub(crate) fn compact(msgs: &mut [Value], budget: usize) {
    let mut total: usize = msgs.iter().map(llm::estimate).sum();
    let last = msgs.len().saturating_sub(6);
    if total <= budget {
        return;
    }
    // A good piece at once. Every change makes the model read all that follows again.
    let goal = budget * 3 / 4;
    for m in msgs[..last].iter_mut() {
        if total <= goal {
            return;
        }
        let before = llm::estimate(m);
        if m["role"] == "tool" && before > 80 {
            m["content"] =
                json!("[old result removed to save room; run the tool again if you need it]");
        } else if let Some(calls) = m["tool_calls"].as_array_mut() {
            for c in calls {
                let Some(a) = c["function"]["arguments"]
                    .as_str()
                    .filter(|a| a.len() > 600)
                else {
                    continue;
                };
                let Ok(Value::Object(mut o)) = serde_json::from_str::<Value>(a) else {
                    continue;
                };
                for (k, v) in o.iter_mut() {
                    if k != "path" && v.as_str().is_some_and(|s| s.len() > 200) {
                        *v = json!("[removed to save room]");
                    }
                }
                c["function"]["arguments"] = json!(Value::Object(o).to_string());
            }
        }
        total = total + llm::estimate(m) - before;
    }
}

async fn use_tool(
    t: &mut Turn,
    root: &Path,
    name: &str,
    a: &Value,
    cancel: &CancellationToken,
) -> Result<String> {
    let s = |k: &str| a[k].as_str().unwrap_or("").to_string();
    let need = |k: &str| {
        a[k].as_str()
            .map(str::to_string)
            .ok_or_else(|| anyhow::anyhow!("{k} is missing"))
    };
    if !tools::allowed(&t.core.settings().can, name) {
        bail!("The user has switched this off in the settings. Carry on without it.");
    }
    let path = s("path");
    let title = match name {
        "list_files" if path.is_empty() || path == "." => "Listed files".into(),
        "list_files" => format!("Listed {path}"),
        "read_file" => format!("Read {path}"),
        "search_files" => format!("Searched for \"{}\"", tools::shorten(&s("text"), 60)),
        "write_file" => format!("Write {path}"),
        "edit_file" => format!("Edit {path}"),
        "delete_file" => format!("Delete {path}"),
        "run_command" => tools::shorten(&s("command"), 400),
        "make_image" => format!("Draw {path}"),
        "make_sound" => format!("Make {path}"),
        _ => bail!("There is no tool called {name}"),
    };
    let i = t.push(Part::Tool {
        id: new_id(),
        name: name.into(),
        title,
        status: "running".into(),
        output: String::new(),
        diff: None,
    });
    let elsewhere = t.core.settings().whole_pc && Path::new(&path).is_absolute();
    let r = match name {
        "list_files" | "read_file" if elsewhere => {
            let places = t.core.places();
            match places.find(&path, crate::live::places::Want::Read) {
                Ok(p) if name == "list_files" => places.list(&p),
                Ok(p) => match (p.parent().and_then(|d| d.canonicalize().ok()), p.file_name()) {
                    (Some(d), Some(n)) => {
                        tools::read(&d, &n.to_string_lossy(), a["start_line"].as_u64().unwrap_or(1) as usize)
                    }
                    _ => Err(anyhow::anyhow!("This is not a file")),
                },
                Err(e) => Err(e),
            }
        }
        "list_files" => tools::list(root, &path),
        "read_file" => tools::read(root, &path, a["start_line"].as_u64().unwrap_or(1) as usize),
        "search_files" => tools::search(root, &s("text")),
        "write_file" => match need("content").and_then(|c| tools::plan_write(root, &path, &c)) {
            Ok(c) => change(t, root, i, c, cancel).await,
            Err(e) => Err(e),
        },
        "edit_file" => match need("old_text")
            .and_then(|o| Ok((o, need("new_text")?)))
            .and_then(|(o, n)| tools::plan_edit(root, &path, &o, &n))
        {
            Ok(c) => change(t, root, i, c, cancel).await,
            Err(e) => Err(e),
        },
        "delete_file" => match tools::plan_delete(root, &path) {
            Ok(c) => change(t, root, i, c, cancel).await,
            Err(e) => Err(e),
        },
        "run_command" => command(t, root, i, &s("command"), cancel).await,
        "make_image" => sprite(t, root, &path, a, cancel).await,
        "make_sound" => effect(t, root, &path, &s("kind")),
        _ => unreachable!(),
    };
    match r {
        Ok(o) => {
            if !matches!(&t.msg.parts[i], Part::Tool { status, .. } if status == "denied") {
                t.tool(i, "done", Some(o.clone()));
            }
            Ok(o)
        }
        Err(e) => {
            t.tool(i, "failed", Some(format!("{e:#}")));
            Err(e)
        }
    }
}

pub(crate) async fn approve(
    t: &mut Turn,
    i: usize,
    cancel: &CancellationToken,
) -> Result<Decision> {
    let Part::Tool { id, name, .. } = &t.msg.parts[i] else {
        bail!("not a tool")
    };
    if t.core.settings().free.covers(name) {
        return Ok(Decision::Allow);
    }
    let rx = t.core.wait_for(id);
    t.tool(i, "waiting", None);
    t.core.status(&t.chat.id, Doing::Wait, "Waiting for you");
    tokio::select! {
        _ = cancel.cancelled() => bail!("stopped"),
        d = rx => Ok(d.unwrap_or(Decision::Deny)),
    }
}

async fn change(
    t: &mut Turn,
    root: &Path,
    i: usize,
    c: tools::Change,
    cancel: &CancellationToken,
) -> Result<String> {
    if c.diff.is_empty() && c.path.exists() && c.after.is_some() {
        return Ok("No change was needed, the file already has this content.".into());
    }
    if let Part::Tool { diff, .. } = &mut t.msg.parts[i] {
        *diff = Some(tools::shorten(&c.diff, 60_000));
    }
    let core = t.core.clone();
    if core.settings().edit_mode == EditMode::Ask && !core.allowed(&t.chat.id, "edits") {
        match approve(t, i, cancel).await? {
            Decision::Allow => {}
            Decision::Always => core.allow(&t.chat.id, "edits"),
            Decision::Deny => {
                t.tool(i, "denied", None);
                return Ok("The user turned down this change. Ask what they would like instead, or try another way.".into());
            }
        }
    }
    tools::apply(&core.paths, &t.msg.id, root, &c)?;
    if !t.msg.changed.contains(&c.rel) {
        t.msg.changed.push(c.rel.clone());
    }
    core.emit(Event::Files {
        chat: t.chat.id.clone(),
    });
    Ok(match c.after {
        Some(_) => format!("Saved {} (+{} -{} lines)", c.rel, c.added, c.removed),
        None => format!("Deleted {}", c.rel),
    })
}

async fn command(
    t: &mut Turn,
    root: &Path,
    i: usize,
    cmd: &str,
    cancel: &CancellationToken,
) -> Result<String> {
    if cmd.trim().is_empty() {
        bail!("command is missing");
    }
    // The full text is what gets approved, so show all of it when the title is cut.
    if cmd.len() > 400 {
        if let Part::Tool { diff, .. } = &mut t.msg.parts[i] {
            *diff = Some(cmd.to_string());
        }
    }
    let core = t.core.clone();
    let key = format!("run:{cmd}");
    if !core.allowed(&t.chat.id, &key) {
        match approve(t, i, cancel).await? {
            Decision::Allow => {}
            Decision::Always => core.allow(&t.chat.id, &key),
            Decision::Deny => {
                t.tool(i, "denied", None);
                return Ok("The user did not allow this command. Carry on without it.".into());
            }
        }
    }
    t.tool(i, "running", None);
    core.status(&t.chat.id, Doing::Run, "Running a command");
    let unseen = core.settings().unseen;
    let out = shell(root, cmd, unseen, Duration::from_secs(180), cancel).await?;
    core.emit(Event::Files {
        chat: t.chat.id.clone(),
    });
    Ok(out)
}

pub async fn shell(
    dir: &Path,
    cmd: &str,
    unseen: bool,
    limit: Duration,
    cancel: &CancellationToken,
) -> Result<String> {
    #[cfg(windows)]
    let mut c = {
        let mut c = crate::proc::command("cmd", unseen);
        // raw_arg keeps the quotes in the command as they were approved.
        c.raw_arg("/D /S /C \"").raw_arg(cmd).raw_arg("\"");
        c
    };
    #[cfg(not(windows))]
    let mut c = {
        let mut c = crate::proc::command("sh", unseen);
        c.arg("-c").arg(cmd);
        c
    };
    let dir = PathBuf::from(dir.to_string_lossy().trim_start_matches(r"\\?\"));
    c.current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env("NO_COLOR", "1");
    crate::proc::prepare(&mut c);
    let mut child = c.spawn()?;
    let (mut so, mut se) = (
        child.stdout.take().expect("piped"),
        child.stderr.take().expect("piped"),
    );
    let buf = Arc::new(parking_lot::Mutex::new(Vec::<u8>::new()));
    let (b1, b2) = (buf.clone(), buf.clone());
    let reader = async move {
        let a = async {
            let mut b = [0u8; 8192];
            while let Ok(n) = so.read(&mut b).await {
                if n == 0 {
                    break;
                }
                keep(&b1, &b[..n]);
            }
        };
        let e = async {
            let mut b = [0u8; 8192];
            while let Ok(n) = se.read(&mut b).await {
                if n == 0 {
                    break;
                }
                keep(&b2, &b[..n]);
            }
        };
        tokio::join!(a, e);
    };
    let done = tokio::select! {
        _ = cancel.cancelled() => { crate::proc::kill_tree(&mut child).await; bail!("stopped") }
        r = tokio::time::timeout(limit, async { reader.await; child.wait().await }) => r,
    };
    let status = match done {
        Ok(s) => match s?.code() {
            Some(0) => "Finished.".to_string(),
            Some(c) => format!("Ended with exit code {c}."),
            None => "Ended early.".into(),
        },
        Err(_) => {
            crate::proc::kill_tree(&mut child).await;
            format!("Stopped after {} seconds.", limit.as_secs())
        }
    };
    let text = String::from_utf8_lossy(&buf.lock()).into_owned();
    Ok(
        format!("{}\n{status}", tools::shorten(text.trim_end(), 16_000))
            .trim_start()
            .to_string(),
    )
}

fn keep(b: &parking_lot::Mutex<Vec<u8>>, new: &[u8]) {
    let mut b = b.lock();
    b.extend_from_slice(new);
    let n = b.len();
    if n > 4_000_000 {
        b.drain(..n - 2_000_000);
    }
}

pub(crate) async fn sprite(
    t: &mut Turn,
    root: &Path,
    path: &str,
    a: &Value,
    cancel: &CancellationToken,
) -> Result<String> {
    if !path.to_lowercase().ends_with(".png") {
        bail!("path must end in .png");
    }
    let dest = tools::resolve_write(root, path)?;
    let r = ImageRequest {
        model: a["model"].as_str().map(str::to_string),
        prompt: a["prompt"].as_str().unwrap_or("").into(),
        width: a["width"].as_u64().unwrap_or(0).min(2048) as u32,
        height: a["height"].as_u64().unwrap_or(0).min(2048) as u32,
        ..Default::default()
    };
    let img = picture(t, r, cancel).await?;
    let r = place(t, root, &img.path, &dest)?;
    let (w, h) = (img.width, img.height);
    t.push(Part::Image(img));
    Ok(format!(
        "Saved {r}, {w}x{h} pixels, with a solid background (no transparency)."
    ))
}

fn effect(t: &mut Turn, root: &Path, path: &str, kind: &str) -> Result<String> {
    if !path.to_lowercase().ends_with(".wav") {
        bail!("path must end in .wav");
    }
    let dest = tools::resolve_write(root, path)?;
    let i = t.core.make_sound(kind, None)?;
    let r = place(t, root, &i.path, &dest)?;
    let long = i.seconds;
    t.push(Part::Image(i));
    Ok(format!("Saved {r}, {long:.2} seconds."))
}

/// Copies something that was made into the project, in a way that Undo can take back.
fn place(t: &mut Turn, root: &Path, from: &Path, dest: &Path) -> Result<String> {
    tools::backup(&t.core.paths, &t.msg.id, root, dest)?;
    if let Some(d) = dest.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::copy(from, dest)?;
    let r = tools::rel(root, dest);
    if !t.msg.changed.contains(&r) {
        t.msg.changed.push(r.clone());
    }
    t.core.emit(Event::Files {
        chat: t.chat.id.clone(),
    });
    Ok(r)
}

/// One question to one model, for other programs that connect to the app.
pub async fn ask(
    core: &Arc<Core>,
    role: Role,
    prompt: &str,
    cancel: &CancellationToken,
) -> Result<(String, String)> {
    let l = core.load(role, None, None).await?;
    let s = core.settings();
    let mut body = json!({"messages":[{"role":"user","content":prompt}]});
    thinking(&mut body, s.thinking.budget(1024, s.context));
    let r = llm::chat(&core.local, &l, body, cancel, |_| {}).await?;
    Ok((r.text, l.name.clone()))
}

pub fn can_see(core: &Core) -> bool {
    core.pick(Role::Chat)
        .is_ok_and(|m| m.files.iter().any(|f| f.kind == FileKind::Vision))
}

pub fn check_request(
    r: &ImageRequest,
    core: &Core,
) -> Result<(crate::catalog::Model, ImageRequest)> {
    let m = match &r.model {
        Some(id) => core.installed_model(id)?,
        None => core.pick(if r.video { Role::Video } else { Role::Image })?,
    };
    let r = images::fill(r.clone(), &m)?;
    Ok((m, r))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plans() {
        assert_eq!(
            parse_plan("{\"route\":\"image\",\"prompt\":\"a cat\",\"shape\":\"wide\"}")
                .unwrap()
                .prompt,
            "a cat"
        );
        assert_eq!(
            parse_plan("Sure! {\"route\":\"code\"} ok").unwrap().route,
            "code"
        );
        assert!(parse_plan("{\"route\":\"dance\"}").is_none());
        assert!(parse_plan("} {").is_none());
        assert_eq!(guess("Animate a cat").route, "video");
        assert_eq!(guess("draw a cat").prompt, "draw a cat");
        assert_eq!(guess("hello").route, "chat");
    }

    #[test]
    fn names() {
        assert_eq!(slug("Make me a Snake game, please!"), "snake-game");
        assert_eq!(slug("???"), "project");
        assert!(title_from(&"word ".repeat(40)).chars().count() <= 47);
    }

    #[test]
    fn compact_keeps_recent_messages() {
        let mut m: Vec<Value> = (0..12)
            .map(|i| json!({"role":"tool","content": format!("{i} {}", "x".repeat(3000))}))
            .collect();
        compact(&mut m, 7000);
        assert!(m[0]["content"].as_str().unwrap().starts_with("[old result"));
        assert!(m[11]["content"].as_str().unwrap().starts_with("11 "));
    }

    #[tokio::test]
    async fn runs_commands() {
        let d = tempfile::tempdir().unwrap();
        let c = CancellationToken::new();
        let o = shell(
            d.path(),
            "echo \"hello there\"",
            false,
            Duration::from_secs(20),
            &c,
        )
        .await
        .unwrap();
        assert!(o.contains("hello there") && o.contains("Finished."), "{o}");
        let o = shell(d.path(), "exit 3", false, Duration::from_secs(20), &c)
            .await
            .unwrap();
        assert!(o.contains("exit code 3"), "{o}");
        #[cfg(unix)]
        {
            let o = shell(d.path(), "sleep 30", false, Duration::from_millis(300), &c)
                .await
                .unwrap();
            assert!(o.contains("Stopped after"), "{o}");
        }
    }
}
