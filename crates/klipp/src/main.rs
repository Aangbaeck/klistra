//! klipp: the popup, and the command line for the daemon.
//!
//! `klipp` opens the popup. `klipp <command>` talks to the daemon; see `--help`.

mod app;
mod apps;
mod emoji;
mod gif_api;
mod i18n;
mod ocr_langs;
mod onboarding;
mod picker;
mod plugins;

mod settings;
mod style;
mod themes;
mod thumbs;

use klipp_core::ipc::{self, Reply, Request};

const HELP: &str = "klipp: clipboard history

Usage:
  klipp               open the popup (bind this, or `klipp toggle`, to Super+V)
  klipp toggle        open or close the popup through the daemon
  klipp settings      open the popup on the settings page
  klipp setup         open the onboarding guide
  klipp pause         stop recording the clipboard
  klipp resume        record again
  klipp status        show the daemon's state
  klipp list [N]      print the newest N clips (default 10)
  klipp clear         forget the history, keep favorites
  klipp reload        make the daemon re-read the configuration
  klipp quit          stop the daemon
";

fn ctl(req: Request) {
    match ipc::send(&req) {
        Ok(Reply::Error { message }) => {
            eprintln!("klippd: {message}");
            std::process::exit(1);
        }
        Ok(Reply::Status(s)) => {
            println!("klippd {}", s.version);
            println!("  backend:   {}", s.backend);
            println!("  recording: {}", if s.paused { "paused" } else { "on" });
            println!("  clips:     {}", s.items);
            println!("  hotkey:    {}", if s.hotkey.is_empty() { "(none, bind `klipp toggle`)" } else { &s.hotkey });
            println!("  paste:     {}", if s.paste_ready { "ready (uinput)" } else { "copy only" });
            for p in s.problems {
                println!("  problem:   {p}");
            }
        }
        Ok(_) => {}
        Err(e) => {
            eprintln!("cannot reach klippd: {e}. Is it running? Start it with `klippd` or `systemctl --user start klipp`.");
            std::process::exit(1);
        }
    }
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    // `klipp status | head`: Rust ignores SIGPIPE, so println! panics when
    // the reader goes away. End quietly instead, as other tools do.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = info.payload().downcast_ref::<String>().map(String::as_str).or_else(|| info.payload().downcast_ref::<&str>().copied()).unwrap_or("");
        if msg.contains("Broken pipe") {
            std::process::exit(0);
        }
        default_hook(info);
    }));
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut hidden = false;
    let page = match args.first().map(String::as_str) {
        None => app::Page::Main,
        Some("--hidden") => {
            hidden = true;
            app::Page::Main
        }
        Some("settings") => {
            if let Err(e) = settings::run(settings::Page::General) {
                eprintln!("klipp: {e}");
                std::process::exit(1);
            }
            return;
        }
        Some("setup" | "onboarding") => app::Page::Onboarding,
        Some("-h" | "--help" | "help") => {
            print!("{HELP}");
            return;
        }
        Some("--capture") => {
            let dir = std::path::PathBuf::from(args.get(1).map_or("captures", String::as_str));
            for dark in [false, true] {
                if let Err(e) = app::capture(&dir, dark) {
                    eprintln!("capture: {e}");
                    std::process::exit(1);
                }
            }
            return;
        }
        Some("-V" | "--version") => {
            println!("klipp {}", env!("CARGO_PKG_VERSION"));
            return;
        }
        Some("toggle") => {
            // A loaded popup toggles directly, without a round trip.
            if !app::poke_resident("toggle") {
                ctl(Request::Toggle);
            }
            return;
        }
        Some("pause") => return ctl(Request::SetPaused { paused: true }),
        Some("resume") => return ctl(Request::SetPaused { paused: false }),
        Some("status") => return ctl(Request::Status),
        Some("clear") => return ctl(Request::Clear { keep_pinned: true }),
        Some("reload") => return ctl(Request::Reload),
        Some("quit") => return ctl(Request::Quit),
        Some("list") => {
            let n: usize = args.get(1).and_then(|n| n.parse().ok()).unwrap_or(10);
            match ipc::send(&Request::List) {
                Ok(Reply::List { clips, .. }) => {
                    for (i, c) in clips.iter().take(n).enumerate() {
                        println!("{:>3} {}{}", i + 1, if c.pinned { "★ " } else { "" }, c.preview(100));
                    }
                }
                _ => {
                    eprintln!("cannot reach klippd");
                    std::process::exit(1);
                }
            }
            return;
        }
        Some(other) => {
            eprintln!("unknown command {other:?}\n\n{HELP}");
            std::process::exit(2);
        }
    };
    if let Err(e) = app::run(page, hidden) {
        eprintln!("klipp: {e}");
        std::process::exit(1);
    }
}
