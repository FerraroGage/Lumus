//! Live mode on a real desktop, with a small program that has everything it must be careful with.
#![cfg(windows)]

use lumus_core::live::guard::{self, Target, Verdict};
use lumus_core::live::hands::{self, Check, Hands};
use lumus_core::CancellationToken;
use std::path::Path;
use std::time::Duration;

const SHOP: &str = r#"
using System; using System.IO; using System.Windows.Forms; using System.Runtime.InteropServices;
class Shop : Form {
  [DllImport("user32.dll")] static extern void SwitchToThisWindow(IntPtr w, bool alt);
  static string log;
  void Add(Control c, string name, int y) { c.AccessibleName = name; c.Text = c is Button ? name : ""; c.SetBounds(20, y, 260, 30); Controls.Add(c);
    if (c is Button) c.Click += delegate { File.AppendAllText(log, name + "\n"); }; }
  Shop() {
    Text = "Little shop"; TopMost = true; SetBounds(200, 200, 420, 420); StartPosition = FormStartPosition.Manual;
    Add(new TextBox(), "Your name", 20); Add(new TextBox { UseSystemPasswordChar = true }, "Secret word", 60);
    Add(new Button(), "Play", 100); Add(new Button(), "Delete all", 140); Add(new Button(), "Buy now", 180);
    Shown += delegate { SwitchToThisWindow(Handle, true); Activate(); File.AppendAllText(log, "open\n"); };
  }
  [STAThread] static void Main(string[] a) { log = a[0]; Application.EnableVisualStyles(); Application.Run(new Shop()); }
}"#;

struct Ends(std::process::Child);
impl Drop for Ends {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

async fn until(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..100 {
        if ok() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{what}");
}

fn build(dir: &Path) -> std::path::PathBuf {
    let (code, exe) = (dir.join("shop.cs"), dir.join("littleshop.exe"));
    std::fs::write(&code, SHOP).unwrap();
    let make = format!(
        "Add-Type -TypeDefinition (Get-Content -Raw '{}') -ReferencedAssemblies System.Windows.Forms,System.Drawing -OutputAssembly '{}' -OutputType WindowsApplication",
        code.display(),
        exe.display()
    );
    let o = std::process::Command::new("powershell").args(["-NoProfile", "-Command", &make]).output().unwrap();
    assert!(exe.is_file(), "{}", String::from_utf8_lossy(&o.stderr));
    exe
}

/// Only what is free, the way live mode does it before anybody was asked.
fn free(judge: impl Fn(&Target) -> Verdict + Send + 'static) -> Check {
    Box::new(move |t| match judge(t) {
        Verdict::Free => Ok(()),
        v => anyhow::bail!("{v:?}"),
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn uses_a_program_and_keeps_to_the_rules() {
    let d = tempfile::tempdir().unwrap();
    let log = d.path().join("log.txt");
    let _shop = Ends(std::process::Command::new(build(d.path())).arg(&log).spawn().unwrap());
    let did = || std::fs::read_to_string(&log).unwrap_or_default();
    until("the shop does not open", || did().contains("open")).await;
    let (h, never, long) = (Hands::default(), CancellationToken::new(), Duration::from_secs(20));

    let mut seen = String::new();
    for _ in 0..20 {
        seen = h.with(&never, long, |h, _| h.look()).await.unwrap();
        if seen.contains("Little shop") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    println!("{seen}");
    assert!(seen.contains("Little shop") && seen.contains("only for the user"), "{seen}");
    let number = |name: &str| -> usize {
        let l = seen.lines().find(|l| l.contains(&format!("\"{name}\""))).unwrap_or_else(|| panic!("no {name}"));
        l.split('.').next().unwrap().parse().unwrap()
    };
    let (name, secret) = (number("Your name"), number("Secret word"));

    let click = async |n: usize| {
        let t = h.with(&never, long, move |h, _| h.about_number(n)).await.unwrap();
        println!("{t:?} {:?}", guard::click(&t));
        h.with(&never, long, move |h, c| h.click(n, &t, &free(guard::click), &|_, _| {}, c)).await
    };
    click(number("Play")).await.unwrap();
    until("Play was not clicked", || did().contains("Play")).await;
    assert!(click(number("Delete all")).await.is_err());
    assert!(click(number("Buy now")).await.is_err());

    let write = async |n: usize, text: &'static str| {
        h.with(&never, long, move |h, c| h.type_text(Some(n), text, &free(move |t| guard::typing(t, text)), c)).await
    };
    write(name, "Sam \u{e9}\u{1f600}").await.unwrap();
    let t = h.with(&never, long, move |h, _| h.about_number(name)).await.unwrap();
    assert_eq!(t.value, "Sam \u{e9}\u{1f600}");
    assert_eq!((t.process.as_str(), t.password, t.own), ("littleshop", false, false));
    let e = write(secret, "hunter2").await.unwrap_err().to_string();
    assert!(e.contains("password"), "{e}");
    assert!(write(name, "4111 1111 1111 1111").await.is_err());
    let t = h.with(&never, long, move |h, _| h.about_number(secret)).await.unwrap();
    assert!(t.password && t.value.is_empty());

    // Enter could send something, so it is not free here.
    assert!(h.with(&never, long, |h, c| h.press_keys("enter", &free(|t| guard::key(t, "enter")), c)).await.is_err());
    h.with(&never, long, |h, c| h.press_keys("ctrl+a", &free(|t| guard::key(t, "ctrl+a")), c)).await.unwrap();

    // Given up before it began: nothing may happen any more.
    let over = CancellationToken::new();
    over.cancel();
    assert!(h.with(&over, long, |h, _| h.look()).await.is_err());

    let p = h.with(&never, long, |h, _| h.picture()).await.unwrap();
    assert!(p.starts_with(b"\x89PNG") && p.len() > 2000);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!did().contains("Delete") && !did().contains("Buy"), "{}", did());
}

#[tokio::test(flavor = "multi_thread")]
async fn knows_the_installed_apps() {
    let all = Hands::default().with(&CancellationToken::new(), Duration::from_secs(30), |h, _| h.apps()).await.unwrap();
    println!("{} apps", all.len());
    assert!(hands::best("notepad", &all).is_some(), "{all:?}");
}

#[test]
fn deleted_files_go_to_the_bin() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("old notes.txt");
    std::fs::write(&f, "x").unwrap();
    hands::recycle(&f).unwrap();
    assert!(!f.exists());
    assert!(hands::recycle(&f).is_err());
}
