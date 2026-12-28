//! One model leads, others do the parts they are good at. The lead plans the job, hands out
//! the steps, reads what came back, asks for repairs once if needed, and sums it up.

use crate::catalog::{Model, Role};
use crate::conductor::{self, Turn};
use crate::images;
use crate::images::ImageRequest;
use crate::llm::{self, Delta};
use crate::speech::SpeechRequest;
use crate::store::Part;
use crate::tools;
use crate::Doing;
use anyhow::{bail, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;

const MAX_STEPS: usize = 6;
const MAX_REPAIRS: usize = 2;

const LEAD_PROMPT: &str = "You lead a team of AI models on the user's computer. Split the latest request into steps and give each step to the model that suits it best.

- Use as few steps as the job needs, at most 6. One step is fine.
- The steps run one after another, and each helper sees the results of the steps before it. Put a step after the ones it depends on.
- A helper sees the user's request and your task, nothing else from this conversation. Write each task so it can be done without asking questions: what to make, how it fits with the other steps, and what counts as finished.
- \"code\" steps write and change files in one shared project folder and can run commands. Put everything about one program in as few code steps as possible.
- \"image\" steps draw one picture each. The task is only a detailed description of the picture. If there is a code step, the picture is saved in the project folder, so plan pictures before the code that uses them.
- \"video\" steps make one short silent clip. The task is only a description of it.
- \"speech\" steps read text aloud. The task is exactly the words to say.
- \"chat\" steps write, research from memory, plan or check the work of others.
- Set beside to true for a step that can be done at the same time as the one before it, because it does not need that result.
- title is a few words that tell the user what the step is.";

const REVIEW_PROMPT: &str = "You lead a team of AI models. Your helpers have finished. Compare what they did with what the user asked for. If something important is missing, broken or failed, give up to 2 repair steps, written as clearly as the first ones. If the work does what was asked, or a repair is unlikely to help, return no steps. Do not polish.";

const HELPER_PROMPT: &str = "You are one of several models working on a job together. Do only the task you are given, completely, and reply with the result itself. No greeting and no comments about the process.";

const SUM_UP_PROMPT: &str = "You led a team of AI models and the work is finished. Tell the user the outcome in a few short sentences: what they have now and how to use it. Say plainly if something failed or is missing. If the user asked for a written answer, give that answer in full, using the helpers' work. Do not describe the process or the helpers.";

#[derive(Clone, Debug, Deserialize)]
struct Step {
    title: String,
    job: Role,
    model: String,
    task: String,
    /// Does not need the step before it.
    #[serde(default)]
    beside: bool,
}

#[derive(Deserialize)]
struct Steps {
    steps: Vec<Step>,
}

struct Report {
    step: Step,
    ok: bool,
    text: String,
}

fn suits(m: &Model, job: Role) -> bool {
    if job.is_text() {
        m.is_text()
    } else {
        m.has(job)
    }
}

/// The installed models the lead may use, and the jobs that are possible with them.
fn crew(t: &Turn) -> (Vec<Model>, Vec<Role>) {
    let s = t.core.settings();
    let picked = |m: &Model| s.team_helpers.is_empty() || s.team_helpers.contains(&m.id);
    let models: Vec<Model> = t
        .core
        .ready_models()
        .into_iter()
        .filter(|m| picked(m))
        .collect();
    let jobs = Role::JOBS
        .into_iter()
        .filter(|r| match r {
            Role::Chat => true,
            Role::Code => s.can.edit_files,
            Role::Image => s.can.draw,
            Role::Video => s.can.film,
            Role::Speech => s.can.speak,
            Role::Listen | Role::Embed => false,
        })
        .filter(|r| models.iter().any(|m| suits(m, *r)))
        .collect();
    (models, jobs)
}

fn schema(models: &[Model], jobs: &[Role], max: usize) -> Value {
    let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
    json!({
        "type": "object",
        "properties": {"steps": {"type": "array", "maxItems": max, "items": {
            "type": "object",
            "properties": {
                "title": {"type": "string"},
                "job": {"type": "string", "enum": jobs},
                "model": {"type": "string", "enum": ids},
                "task": {"type": "string"},
                "beside": {"type": "boolean"}
            },
            "required": ["title", "job", "model", "task"],
            "additionalProperties": false
        }}},
        "required": ["steps"],
        "additionalProperties": false
    })
}

/// Small models mix up who does what, so a wrong pairing falls back to the usual model for the job.
fn sort_out(t: &Turn, answer: &str, models: &[Model], jobs: &[Role], max: usize) -> Vec<Step> {
    let Some(p) = answer
        .find('{')
        .zip(answer.rfind('}'))
        .and_then(|(a, b)| answer.get(a..=b))
        .and_then(|j| serde_json::from_str::<Steps>(j).ok())
    else {
        return vec![];
    };
    p.steps
        .into_iter()
        .filter(|s| jobs.contains(&s.job) && !s.task.trim().is_empty())
        .filter_map(|mut s| {
            if !models.iter().any(|m| m.id == s.model && suits(m, s.job)) {
                let usual = t.core.pick(s.job).ok().map(|m| m.id);
                s.model = models
                    .iter()
                    .find(|m| Some(&m.id) == usual.as_ref())
                    .or_else(|| models.iter().find(|m| suits(m, s.job)))?
                    .id
                    .clone();
            }
            Some(s)
        })
        .take(max)
        .collect()
}

pub(crate) async fn run(t: &mut Turn, cancel: &CancellationToken) -> Result<()> {
    let core = t.core.clone();
    let lead = core.team_lead()?;
    let (models, jobs) = crew(t);
    if models.is_empty() {
        bail!("None of the helpers you picked in Settings are installed.");
    }
    t.msg.model = Some(lead.name.clone());
    t.push(Part::Handoff {
        to: "team".into(),
        model: lead.name.clone(),
    });

    let list: String = models
        .iter()
        .map(|m| {
            let can: Vec<&str> = m.roles.iter().map(|r| r.word()).collect();
            format!(
                "- {}: {}. Good at: {}. {}\n",
                m.id,
                m.name,
                can.join(", "),
                m.summary
            )
        })
        .collect();
    let rules = format!("{LEAD_PROMPT}\n\nYour helpers:\n{list}");
    let shape = schema(&models, &jobs, MAX_STEPS);
    let l = core
        .load(Role::Chat, Some(&lead.id), Some(&t.chat.id))
        .await?;
    core.status(&t.chat.id, Doing::Plan, "Planning the work");
    let mut body = json!({
        "messages": conductor::history(&t.chat, conductor::system(&core, &rules), l.vision, l.context as usize / 2),
        "temperature": 0.3,
        "response_format": {"type": "json_schema", "json_schema": {"name": "steps", "strict": true, "schema": shape}},
    });
    conductor::thinking(&mut body, 0);
    let r = llm::chat(&core.local, &l, body, cancel, |_| {}).await?;
    drop(l);
    let steps = sort_out(t, &r.text, &models, &jobs, MAX_STEPS);
    if steps.is_empty() {
        tracing::warn!("no usable plan: {}", tools::shorten(&r.text, 300));
        return conductor::answer(t, true, None, cancel).await;
    }
    tracing::info!("team: {} steps", steps.len());

    let with_code = steps.iter().any(|s| s.job == Role::Code);
    let ask = t
        .chat
        .messages
        .last()
        .map(conductor::for_history)
        .unwrap_or_default();
    let mut done: Vec<Report> = vec![];
    for group in groups(steps, with_code) {
        if group.len() > 1 {
            together(t, group, &ask, &mut done, cancel).await?;
        } else {
            for s in group {
                step(t, s, &ask, with_code, &mut done, cancel).await?;
            }
        }
    }

    let repairs = review(t, &lead, &ask, &done, &models, &jobs, cancel).await?;
    for s in repairs {
        step(t, s, &ask, with_code, &mut done, cancel).await?;
    }
    sum_up(t, &lead, &ask, &done, cancel).await
}

/// Steps that can run at the same time. Code works in one folder, so it always goes alone.
fn groups(steps: Vec<Step>, with_code: bool) -> Vec<Vec<Step>> {
    let mut out: Vec<Vec<Step>> = vec![];
    let free = |s: &Step| match s.job {
        Role::Chat | Role::Speech => true,
        Role::Image | Role::Video => !with_code,
        _ => false,
    };
    for s in steps {
        match out.last_mut() {
            Some(g) if s.beside && free(&s) && g.iter().all(free) => g.push(s),
            _ => out.push(vec![s]),
        }
    }
    out
}

/// Several steps at once. Those that need the same card wait for each other by themselves.
async fn together(
    t: &mut Turn,
    steps: Vec<Step>,
    ask: &str,
    done: &mut Vec<Report>,
    cancel: &CancellationToken,
) -> Result<()> {
    let core = t.core.clone();
    let chat = t.chat.id.clone();
    let mut jobs = futures_util::stream::FuturesUnordered::new();
    for (n, s) in steps.iter().enumerate() {
        let model = core.installed_model(&s.model)?;
        let i = t.push(Part::Step {
            title: s.title.clone(),
            job: s.job.word().into(),
            model: model.name.clone(),
            status: "running".into(),
            output: String::new(),
        });
        let task = task_for(s, ask, done);
        let (core, chat) = (&core, chat.as_str());
        jobs.push(async move { (n, i, alone(core, chat, s, &model, task, cancel).await) });
    }
    let mut got: Vec<Option<(bool, String)>> = steps.iter().map(|_| None).collect();
    while let Some((n, i, r)) = futures_util::StreamExt::next(&mut jobs).await {
        if cancel.is_cancelled() {
            bail!("stopped");
        }
        let (ok, text) = match r {
            Ok((text, made)) => {
                made.into_iter().for_each(|m| {
                    t.push(Part::Image(m));
                });
                (true, text)
            }
            Err(e) => (false, format!("{e:#}")),
        };
        finish(t, i, ok, &text);
        got[n] = Some((ok, text));
    }
    drop(jobs);
    for (step, r) in steps.into_iter().zip(got) {
        let (ok, text) = r.unwrap_or((false, "It was not started".into()));
        done.push(Report { step, ok, text });
    }
    Ok(())
}

fn finish(t: &mut Turn, i: usize, ok: bool, text: &str) {
    if let Part::Step { status, output, .. } = &mut t.msg.parts[i] {
        *status = if ok { "done" } else { "failed" }.into();
        *output = tools::shorten(text, 20_000);
    }
    t.sync(i);
}

fn task_for(s: &Step, ask: &str, done: &[Report]) -> String {
    let mut task = format!("The user asked:\n{}\n\n", tools::shorten(ask, 6000));
    if !done.is_empty() {
        task.push_str(&format!(
            "Results of the steps before yours:\n{}",
            reports(done, 4000)
        ));
    }
    task.push_str(&format!("Your task:\n{}", s.task));
    task
}

/// A step that touches nothing but its own result.
async fn alone(
    core: &std::sync::Arc<crate::Core>,
    chat: &str,
    s: &Step,
    model: &Model,
    task: String,
    cancel: &CancellationToken,
) -> Result<(String, Option<crate::store::ImageInfo>)> {
    match s.job {
        Role::Image | Role::Video => {
            let (width, height) = images::shape(model, "");
            let r = ImageRequest {
                model: Some(model.id.clone()),
                prompt: s.task.clone(),
                width,
                height,
                video: s.job == Role::Video,
                ..Default::default()
            };
            let i = core.clone().draw(r, Some(chat.into()), cancel).await?;
            let text = format!("Made the {}: {}", s.job.word(), tools::shorten(&s.task, 300));
            Ok((text, Some(i)))
        }
        Role::Speech => {
            let r = SpeechRequest {
                text: s.task.clone(),
                ..Default::default()
            };
            let i = core.speak(r, Some(chat), cancel).await?;
            Ok(("Read it aloud.".into(), Some(i)))
        }
        _ => {
            let l = core.load(Role::Chat, Some(&model.id), Some(chat)).await?;
            core.status(chat, Doing::Write, &format!("{} is working", model.name));
            let mut body = json!({"messages": [
                {"role": "system", "content": conductor::system(core, HELPER_PROMPT)},
                {"role": "user", "content": task},
            ]});
            conductor::thinking(&mut body, core.settings().thinking.budget(0, l.context));
            let r = llm::chat(&core.local, &l, body, cancel, |_| {}).await?;
            if r.text.trim().is_empty() {
                bail!("{} gave an empty answer", model.name);
            }
            Ok((r.text, None))
        }
    }
}

async fn step(
    t: &mut Turn,
    s: Step,
    ask: &str,
    with_code: bool,
    done: &mut Vec<Report>,
    cancel: &CancellationToken,
) -> Result<()> {
    let model = t.core.installed_model(&s.model)?;
    let i = t.push(Part::Step {
        title: s.title.clone(),
        job: s.job.word().into(),
        model: model.name.clone(),
        status: "running".into(),
        output: String::new(),
    });
    let r = work(t, &s, &model, ask, with_code, done, cancel).await;
    if cancel.is_cancelled() {
        bail!("stopped");
    }
    // One helper failing should not throw away the rest; the lead decides what to do about it.
    let (ok, text) = match r {
        Ok(text) => (true, text),
        Err(e) => {
            tracing::warn!("step failed: {e:#}");
            (false, format!("{e:#}"))
        }
    };
    finish(t, i, ok, &text);
    done.push(Report { step: s, ok, text });
    Ok(())
}

fn reports(done: &[Report], each: usize) -> String {
    done.iter()
        .enumerate()
        .map(|(i, r)| {
            format!(
                "Step {}, {} ({}): {}\n{}\n\n",
                i + 1,
                r.step.title,
                r.step.job.word(),
                if r.ok { "finished" } else { "FAILED" },
                tools::shorten(&r.text, each)
            )
        })
        .collect()
}

async fn work(
    t: &mut Turn,
    s: &Step,
    model: &Model,
    ask: &str,
    with_code: bool,
    done: &[Report],
    cancel: &CancellationToken,
) -> Result<String> {
    let core = t.core.clone();
    let task = task_for(s, ask, done);
    match s.job {
        Role::Code => {
            let said = conductor::code(t, Some(&model.id), Some(&task), cancel).await?;
            let root = conductor::project(t)?;
            Ok(format!(
                "{said}\n\nFiles in the project now:\n{}",
                tools::shorten(&tools::list(&root, "")?, 2000)
            ))
        }
        Role::Image if with_code && core.settings().can.edit_files => {
            let root = conductor::project(t)?;
            let path = format!(
                "assets/{}-{}.png",
                conductor::slug(&s.title),
                done.len() + 1
            );
            let a = json!({"prompt": s.task, "model": model.id});
            conductor::sprite(t, &root, &path, &a, cancel).await
        }
        _ => {
            let chat = t.chat.id.clone();
            let (text, made) = alone(&core, &chat, s, model, task, cancel).await?;
            made.into_iter().for_each(|m| {
                t.push(Part::Image(m));
            });
            Ok(text)
        }
    }
}

async fn review(
    t: &mut Turn,
    lead: &Model,
    ask: &str,
    done: &[Report],
    models: &[Model],
    jobs: &[Role],
    cancel: &CancellationToken,
) -> Result<Vec<Step>> {
    let core = t.core.clone();
    let l = core
        .load(Role::Chat, Some(&lead.id), Some(&t.chat.id))
        .await?;
    core.status(&t.chat.id, Doing::Plan, "Checking the work");
    let ids: Vec<&str> = models.iter().map(|m| m.id.as_str()).collect();
    let mut body = json!({
        "messages": [
            {"role": "system", "content": format!("{REVIEW_PROMPT}\n\nHelpers: {}", ids.join(", "))},
            {"role": "user", "content": format!("The user asked:\n{}\n\nWhat was done:\n{}", tools::shorten(ask, 6000), reports(done, 3000))},
        ],
        "temperature": 0.2,
        "response_format": {"type": "json_schema", "json_schema": {"name": "steps", "strict": true, "schema": schema(models, jobs, MAX_REPAIRS)}},
    });
    conductor::thinking(&mut body, 0);
    let r = llm::chat(&core.local, &l, body, cancel, |_| {}).await?;
    drop(l);
    Ok(sort_out(t, &r.text, models, jobs, MAX_REPAIRS))
}

async fn sum_up(
    t: &mut Turn,
    lead: &Model,
    ask: &str,
    done: &[Report],
    cancel: &CancellationToken,
) -> Result<()> {
    let core = t.core.clone();
    let l = core
        .load(Role::Chat, Some(&lead.id), Some(&t.chat.id))
        .await?;
    core.status(&t.chat.id, Doing::Write, "Writing");
    let mut body = json!({"messages": [
        {"role": "system", "content": conductor::system(&core, SUM_UP_PROMPT)},
        {"role": "user", "content": format!("I asked:\n{}\n\nWhat your helpers did:\n{}", tools::shorten(ask, 6000), reports(done, 6000))},
    ]});
    conductor::thinking(&mut body, 0);
    let r = llm::chat(&core.local, &l, body, cancel, |d| {
        if let Delta::Text(s) = d {
            t.append(false, s)
        }
    })
    .await?;
    if r.text.trim().is_empty() {
        let failed = done.iter().filter(|r| !r.ok).count();
        let text = match failed {
            0 => "All steps are finished.".to_string(),
            n => format!("{} of {} steps are finished.", done.len() - n, done.len()),
        };
        t.push(Part::Text { text });
    }
    Ok(())
}

impl crate::Core {
    pub fn team_lead(&self) -> Result<Model> {
        let own = self.settings().team_lead;
        own.and_then(|id| self.installed_model(&id).ok())
            .filter(|m| m.is_text())
            .map_or_else(|| self.pick(Role::Chat), Ok)
            .context("The lead needs a chat model")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_free_steps_share_the_time() {
        let s = |job: Role, beside: bool| Step { title: String::new(), job, model: String::new(), task: String::new(), beside };
        let sizes = |v: Vec<Step>, code: bool| groups(v, code).iter().map(Vec::len).collect::<Vec<_>>();
        use Role::*;
        assert_eq!(sizes(vec![s(Chat, true), s(Chat, true), s(Image, true), s(Chat, false)], false), [3, 1]);
        assert_eq!(sizes(vec![s(Image, false), s(Image, true), s(Code, true)], true), [1, 1, 1]);
        assert_eq!(sizes(vec![s(Code, false), s(Chat, true)], true), [1, 1]);
    }
}
