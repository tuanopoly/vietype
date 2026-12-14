// vietype for macOS. Zero crates: raw FFI to system frameworks and the
// Objective-C runtime only. See ARCHITECTURE.md.
//
//   vietype                       the menu-bar app (settings from CFPreferences)
//   vietype --check               permissions and the process chain
//   vietype [--telex|--vni] [--no-filler] [--trace] --dry-run "<keys>"
//   vietype [--telex|--vni] [--no-filler] [--no-ax] [--keys-only] [-v] --run
//     dev mode: the same app (menu-bar item, tap, run loop) with settings in
//     memory only, so the CLI options win and nothing is saved. Exits at once
//     if Accessibility is not granted.
//     --no-ax: no Accessibility check before an edit outside Safari web fields (filler always)
//     --keys-only: no AX selection in Safari web fields (the old Backspace path)
//   vietype --previews <dir>      PNG previews of the menu-bar icons, the guide and About (P1)
//   vietype --render-shortcuts-window <file.png>
//     draws the shortcuts window to file.png (and file-error.png) for review
//   vietype --check-update            one update request now; prints the answer, saves nothing
//   vietype --login-item status|on|off|test   start at login (from vietype.app only)
//   vietype --crash-test panic|signal  writes a crash report on purpose, then crashes

mod about;
mod app;
mod apps;
mod ax;
mod crash;
mod english_words_window;
mod ffi;
mod hook;
mod inject;
mod input_source;
mod login_item;
mod menu;
mod notice;
mod objc;
mod onboarding;
mod settings;
mod shortcuts_window;
mod state;
mod tap;
mod ui;
mod update;

use std::sync::Arc;
use std::time::Instant;

use vietype::engine::InputMethod;
use vietype::lang_model::LangModel;

use hook::{parse_script, run_script, Hook};

fn usage() -> ! {
    eprintln!(
        "usage: vietype [--telex|--vni] [--no-filler] [--no-ax] [--no-model] [--keys-only] [--trace|-v] \
         [--check | --dry-run \"<keys>\" | --run | --previews <dir>]\n\
         no mode: the menu-bar app\n\
         dry-run keys: plain text, plus {{bs}} {{enter}} {{tab}} {{flip}} {{toggle}} {{click}} \
         {{left}} {{app}} {{cmd+x}} {{rep}} {{secure}} {{/secure}}"
    );
    std::process::exit(2)
}

fn load_model() -> (Option<Arc<LangModel>>, f64) {
    let t = Instant::now();
    let m = match app::load_lang_model() {
        Ok(m) => Some(Arc::new(m)),
        Err(e) => {
            eprintln!("language tables failed to load: {}", e);
            None
        }
    };
    (m, t.elapsed().as_secs_f64() * 1000.0)
}

fn check() {
    let exe = std::env::current_exe()
        .ok()
        .and_then(|p| p.canonicalize().ok())
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "?".into());
    println!("executable:                 {}", exe);
    println!("AXIsProcessTrusted (no prompt): {}", ffi::ax_trusted_no_prompt());
    println!("CGPreflightListenEventAccess:   {}", unsafe { ffi::CGPreflightListenEventAccess() });
    println!("CGPreflightPostEventAccess:     {}", unsafe { ffi::CGPreflightPostEventAccess() });
    println!("IsSecureEventInputEnabled:      {}", ffi::secure_input());
    match input_source::current() {
        Some(src) => println!(
            "keyboard input source:          {} ({:?}, conflict={})",
            src.id,
            src.name,
            input_source::is_vietnamese_im(&src.id)
        ),
        None => println!("keyboard input source:          (unknown)"),
    }

    // TCC charges a command-line tool to its "responsible" app: the terminal
    // (or IDE) it was started from. Show the chain so phase 2 knows what to allow.
    println!("process chain (pid: path):");
    let mut pid = unsafe { ffi::getpid() };
    let mut app: Option<String> = None;
    for _ in 0..16 {
        let path = ffi::pid_path(pid).unwrap_or_else(|| "?".into());
        println!("  {:>6}: {}", pid, path);
        if app.is_none() {
            if let Some(i) = path.find(".app/") {
                app = Some(path[..i + 4].to_string());
            }
        }
        match ffi::parent_pid(pid) {
            Some(p) if p > 1 && p != pid => pid = p,
            _ => break,
        }
    }
    match app {
        Some(a) => println!(
            "needs permission: {}\n  (launched from that app, macOS asks for it; a signed .app bundle of\n   this tool would need it for itself: {})",
            a, exe
        ),
        None => println!("needs permission: {}", exe),
    }
    let (m, ms) = load_model();
    println!("language tables: {} in {:.1} ms", if m.is_some() { "loaded" } else { "FAILED" }, ms);
}

/// `--previews <dir>`: renders the menu-bar icons, the guide pages and the
/// About window to PNG files (P1). Nothing is shown and nothing is saved.
fn previews(dir: &str) -> i32 {
    if std::fs::create_dir_all(dir).is_err() {
        eprintln!("cannot create {}", dir);
        return 1;
    }
    settings::use_memory();
    state::init(state::AppState::default());
    objc::autoreleasepool(|| unsafe {
        let app: objc::Id = objc::msg0(objc::class("NSApplication"), objc::sel("sharedApplication"));
        objc::msg1::<objc::Bool, isize>(app, objc::sel("setActivationPolicy:"), 1);
        let mut files = Vec::new();
        for r in [menu::write_icon_previews(dir), onboarding::write_previews(dir), about::write_previews(dir)] {
            match r {
                Ok(f) => files.extend(f),
                Err(e) => {
                    eprintln!("{}", e);
                    return 1;
                }
            }
        }
        for f in files {
            println!("{}", f);
        }
        0
    })
}

/// P4 dev flags, each alone on the command line. Some(exit code) if one ran.
fn p4_flags() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match (args.first().map(|s| s.as_str()), args.get(1).map(|s| s.as_str()), args.len()) {
        (Some("--check-update"), None, 1) => {
            let code = update::fetch();
            let text = vietype::update_check::text(code);
            println!(
                "answer: {} (code 0x{:08x}); running {}; newer: {}",
                match (code, text) {
                    (update::NO_MAC_BUILD, _) => "the newest release has no Mac build".to_string(),
                    (_, Some(v)) => format!("version {} with a Mac build", v),
                    _ => "no answer".to_string(),
                },
                code,
                app::VERSION,
                vietype::update_check::newer(code, update::current())
            );
            Some(if code == vietype::update_check::NO_ANSWER { 1 } else { 0 })
        }
        (Some("--login-item"), Some(a), 2) => Some(login_item::cli(a)),
        (Some("--crash-test"), Some(a), 2) => crash::test(a),
        _ => None,
    }
}

fn main() {
    if let Some(code) = p4_flags() {
        std::process::exit(code);
    }
    let mut method = InputMethod::Telex;
    // Only an explicit flag overrides the saved method in the app.
    let mut method_flag: Option<InputMethod> = None;
    let mut filler = true;
    let mut trace = false;
    let mut with_model = true;
    let mut with_ax = true;
    let mut ax_edits = true;
    let mut mode: Option<&str> = None;
    let mut script = String::new();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--telex" => {
                method = InputMethod::Telex;
                method_flag = Some(method);
            }
            "--vni" => {
                method = InputMethod::Vni;
                method_flag = Some(method);
            }
            "--no-filler" => filler = false,
            "--no-model" => with_model = false,
            "--no-ax" => with_ax = false,
            "--keys-only" => ax_edits = false,
            "--trace" | "-v" => trace = true,
            "--check" => mode = Some("check"),
            "--previews" => {
                mode = Some("previews");
                i += 1;
                script = args.get(i).cloned().unwrap_or_else(|| usage());
            }
            "--run" => mode = Some("run"),
            "--render-shortcuts-window" => {
                mode = Some("render-shortcuts");
                i += 1;
                script = args.get(i).cloned().unwrap_or_else(|| usage());
            }
            "--dry-run" => {
                mode = Some("dry");
                i += 1;
                script = args.get(i).cloned().unwrap_or_else(|| usage());
            }
            _ => usage(),
        }
        i += 1;
    }
    match mode {
        Some("check") => check(),
        Some("previews") => std::process::exit(previews(&script)),
        Some("dry") => {
            let (model, ms) = if with_model { load_model() } else { (None, 0.0) };
            let mut hook = Hook::new(method, model);
            hook.filler = filler;
            let steps = match parse_script(&script) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("{}", e);
                    std::process::exit(2)
                }
            };
            let t = Instant::now();
            let sim = run_script(&mut hook, &steps, trace);
            let us = t.elapsed().as_secs_f64() * 1e6;
            let shown: String = sim.string().chars().filter(|&c| c != hook::FILLER).collect();
            println!("{}", shown);
            eprintln!(
                "[{:?}, tables {:.1} ms, {} steps in {:.0} us, {} keys swallowed, {} events posted]",
                method, ms, steps.len(), us, sim.swallowed, sim.posted
            );
        }
        Some("render-shortcuts") => {
            if let Err(e) = shortcuts_window::render_png(&script) {
                eprintln!("render failed: {}", e);
                std::process::exit(1);
            }
        }
        Some("run") => {
            if !ffi::ax_trusted_no_prompt() {
                eprintln!("not trusted for Accessibility; run --check");
                std::process::exit(1);
            }
            let o = app::Options { dev: true, method: Some(method), filler, with_model, with_ax, ax_edits, verbose: trace };
            std::process::exit(app::run(o));
        }
        None => {
            let o = app::Options { method: method_flag, filler, with_model, with_ax, ax_edits, verbose: trace, ..Default::default() };
            std::process::exit(app::run(o));
        }
        _ => usage(),
    }
}
