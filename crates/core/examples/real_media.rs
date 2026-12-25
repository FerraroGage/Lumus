//! Makes real things with the models in a folder: cargo run --example real_media -- <data folder>
//! <models folder> <share|apart|one> <tool> <arguments as JSON>. Needs a graphics card.

use lumus_core::settings::Cards;
use lumus_core::Core;
use serde_json::{json, Value};
use std::time::Instant;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let _ = tracing_subscriber::fmt().try_init();
    let a: Vec<String> = std::env::args().skip(1).collect();
    let core = Core::new(a[0].clone().into(), |_| {})?;
    let mut s = core.settings();
    s.models_dir = a[1].clone().into();
    s.cards = serde_json::from_value::<Cards>(json!(a[2]))?;
    core.set_settings(s).await?;
    let start = Instant::now();
    let calls = a[3..].chunks(2).map(|c| {
        let (core, name, args) = (core.clone(), c[0].clone(), c[1].clone());
        async move {
            let mut p = json!({"name": name, "arguments": serde_json::from_str::<Value>(&args)?});
            loop {
                let q = json!({"id": 1, "method": "tools/call", "params": p});
                let r = lumus_core::mcp::handle(&core, &q).await.unwrap();
                let c = r["result"]["content"].as_array().unwrap();
                let t = c.last().unwrap()["text"].as_str().unwrap().to_string();
                println!("[{:>5.1}s] {name}: {t}", start.elapsed().as_secs_f32());
                match t.split_once(", job ") {
                    Some((_, id)) => {
                        p = json!({"name": "wait_for_job", "arguments": {"job": &id[..8]}})
                    }
                    None => return anyhow::Ok(()),
                }
            }
        }
    });
    for r in futures_util::future::join_all(calls).await {
        r?;
    }
    core.shutdown().await;
    Ok(())
}
