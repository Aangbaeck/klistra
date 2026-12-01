//! Tesseract's languages: which there are, which the desktop uses, how to
//! install them, and the chooser shown in the setup guide and the settings.

use crate::i18n::{tr, trf};
use klistra_core::config::Ocr;
use rust_glass::prelude::*;
use std::sync::mpsc::Receiver;

/// The most spoken languages, offered first (Tesseract codes).
pub const TOP: &[&str] = &[
    "eng", "chi_sim", "hin", "spa", "fra", "ara", "ben", "por", "rus", "jpn", "deu", "kor", "ita", "tur", "vie", "pol", "ukr", "nld", "swe", "ind",
];

pub const ALL: &[(&str, &str)] = &[
    ("afr", "Afrikaans"),
    ("amh", "Amharic"),
    ("ara", "Arabic"),
    ("asm", "Assamese"),
    ("aze", "Azerbaijani"),
    ("aze_cyrl", "Azerbaijani (Cyrillic)"),
    ("bel", "Belarusian"),
    ("ben", "Bengali"),
    ("bod", "Tibetan Standard"),
    ("bos", "Bosnian"),
    ("bre", "Breton"),
    ("bul", "Bulgarian"),
    ("cat", "Catalan"),
    ("ceb", "Cebuano"),
    ("ces", "Czech"),
    ("chi_sim", "Chinese - Simplified"),
    ("chi_sim_vert", "Chinese - Simplified (vertical)"),
    ("chi_tra", "Chinese - Traditional"),
    ("chi_tra_vert", "Chinese - Traditional (vertical)"),
    ("chr", "Cherokee"),
    ("cos", "Corsican"),
    ("cym", "Welsh"),
    ("dan", "Danish"),
    ("deu", "German"),
    ("div", "Divehi"),
    ("dzo", "Dzongkha"),
    ("ell", "Greek"),
    ("eng", "English"),
    ("enm", "English, Middle (1100-1500)"),
    ("epo", "Esperanto"),
    ("est", "Estonian"),
    ("eus", "Basque"),
    ("fao", "Faroese"),
    ("fas", "Persian"),
    ("fil", "Filipino"),
    ("fin", "Finnish"),
    ("fra", "French"),
    ("frk", "German (Fraktur)"),
    ("frm", "French, Middle (ca.1400-1600)"),
    ("fry", "Frisian (Western)"),
    ("gla", "Gaelic (Scots)"),
    ("gle", "Irish"),
    ("glg", "Galician"),
    ("grc", "Greek, Ancient (to 1453)"),
    ("guj", "Gujarati"),
    ("hat", "Haitian"),
    ("heb", "Hebrew"),
    ("hin", "Hindi"),
    ("hrv", "Croatian"),
    ("hun", "Hungarian"),
    ("hye", "Armenian"),
    ("iku", "Inuktitut"),
    ("ind", "Indonesian"),
    ("isl", "Icelandic"),
    ("ita", "Italian"),
    ("ita_old", "Italian - Old"),
    ("jav", "Javanese"),
    ("jpn", "Japanese"),
    ("jpn_vert", "Japanese (vertical)"),
    ("kan", "Kannada"),
    ("kat", "Georgian"),
    ("kat_old", "Old Georgian"),
    ("kaz", "Kazakh"),
    ("khm", "Khmer"),
    ("kir", "Kyrgyz"),
    ("kmr", "Kurmanji (Latin)"),
    ("kor", "Korean"),
    ("kor_vert", "Korean (vertical)"),
    ("lao", "Lao"),
    ("lat", "Latin"),
    ("lav", "Latvian"),
    ("lit", "Lithuanian"),
    ("ltz", "Luxembourgish"),
    ("mal", "Malayalam"),
    ("mar", "Marathi"),
    ("mkd", "Macedonian"),
    ("mlt", "Maltese"),
    ("mon", "Mongolian"),
    ("mri", "Maori"),
    ("msa", "Malay"),
    ("mya", "Burmese"),
    ("nep", "Nepali"),
    ("nld", "Dutch"),
    ("nor", "Norwegian"),
    ("oci", "Occitan (post 1500)"),
    ("ori", "Oriya"),
    ("pan", "Punjabi"),
    ("pol", "Polish"),
    ("por", "Portuguese"),
    ("pus", "Pashto"),
    ("que", "Quechua"),
    ("ron", "Romanian"),
    ("rus", "Russian"),
    ("san", "Sanskrit"),
    ("sin", "Sinhala"),
    ("slk", "Slovakian"),
    ("slv", "Slovenian"),
    ("snd", "Sindhi"),
    ("spa", "Spanish"),
    ("spa_old", "Spanish, Castilian - Old"),
    ("sqi", "Albanian"),
    ("srp", "Serbian"),
    ("srp_latn", "Serbian (Latin)"),
    ("sun", "Sundanese"),
    ("swa", "Swahili"),
    ("swe", "Swedish"),
    ("syr", "Syriac"),
    ("tam", "Tamil"),
    ("tat", "Tatar"),
    ("tel", "Telugu"),
    ("tgk", "Tajik"),
    ("tha", "Thai"),
    ("tir", "Tigrinya"),
    ("ton", "Tonga"),
    ("tur", "Turkish"),
    ("uig", "Uyghur"),
    ("ukr", "Ukrainian"),
    ("urd", "Urdu"),
    ("uzb", "Uzbek"),
    ("uzb_cyrl", "Uzbek (Cyrillic)"),
    ("vie", "Vietnamese"),
    ("yid", "Yiddish"),
    ("yor", "Yoruba"),
];

/// The name of a Tesseract code in klistra's language (English when there
/// is no translation).
pub fn name(code: &str) -> &str {
    ALL.iter().find(|(c, _)| *c == code).map_or(code, |(_, n)| crate::i18n::tr_any(n))
}

/// Why pkexec or the package manager stopped, from its exit code.
fn failure(code: Option<i32>, apt: bool) -> String {
    match code {
        // pkexec: the password dialog was closed, or no agent could show one.
        Some(126) => tr("cancelled").into(),
        Some(127) => tr("no authentication agent; run the command above in a terminal").into(),
        // apt-get: often a package list that is out of date.
        Some(100) if apt => tr("the package manager failed; run `sudo apt-get update` in a terminal, then try again").into(),
        Some(c) => trf("the installer stopped (exit code {code})", &[("code", &c.to_string())]),
        None => tr("the installer was stopped").into(),
    }
}

/// Tesseract's code for a two letter language code.
fn from_two(two: &str) -> Option<&'static str> {
    Some(match two {
        "en" => "eng",
        "sv" => "swe",
        "de" => "deu",
        "fr" => "fra",
        "es" => "spa",
        "fi" => "fin",
        "nb" | "nn" | "no" => "nor",
        "da" => "dan",
        "nl" => "nld",
        "it" => "ita",
        "pl" => "pol",
        "pt" => "por",
        "ru" => "rus",
        "uk" => "ukr",
        "zh" => "chi_sim",
        "ja" => "jpn",
        "ko" => "kor",
        "ar" => "ara",
        "hi" => "hin",
        "bn" => "ben",
        "tr" => "tur",
        "vi" => "vie",
        "id" => "ind",
        "cs" => "ces",
        "sk" => "slk",
        "hu" => "hun",
        "ro" => "ron",
        "el" => "ell",
        "he" => "heb",
        "et" => "est",
        "lv" => "lav",
        "lt" => "lit",
        "is" => "isl",
        "hr" => "hrv",
        "sl" => "slv",
        "bg" => "bul",
        "sr" => "srp",
        "th" => "tha",
        "fa" => "fas",
        "ca" => "cat",
        _ => return None,
    })
}

/// The languages of the desktop, English left out: the interface language
/// and the regional formats (a desktop in English with Swedish dates and
/// numbers still copies Swedish text).
pub fn desktop() -> Vec<&'static str> {
    let vars = ["LC_ALL", "LC_MESSAGES", "LANG", "LC_TIME", "LC_NUMERIC", "LC_MONETARY", "LC_PAPER", "LC_ADDRESS"];
    let mut locales: Vec<String> = std::env::var("LANGUAGE").unwrap_or_default().split(':').map(String::from).collect();
    locales.extend(vars.iter().filter_map(|v| std::env::var(v).ok()));
    let mut out = Vec::new();
    for l in locales {
        if let Some(code) = l.get(..2).and_then(from_two)
            && code != "eng"
            && !out.contains(&code)
        {
            out.push(code);
        }
    }
    out
}

/// The package manager command that installs these languages' data, with
/// Tesseract itself when `with_tesseract`.
pub fn install_command(langs: &[&str], with_tesseract: bool) -> Option<Vec<String>> {
    let os = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let ids: String = os.lines().filter(|l| l.starts_with("ID=") || l.starts_with("ID_LIKE=")).map(|l| l.split_once('=').map_or("", |x| x.1).trim_matches('"').to_string() + " ").collect();
    let (cmd, base, pack, dash): (&[&str], &[&str], &str, bool) = if ids.contains("debian") || ids.contains("ubuntu") {
        (&["apt-get", "install", "-y"], &["tesseract-ocr"], "tesseract-ocr-", true)
    } else if ids.contains("fedora") || ids.contains("rhel") {
        (&["dnf", "install", "-y"], &["tesseract"], "tesseract-langpack-", false)
    } else if ids.contains("arch") {
        (&["pacman", "-S", "--noconfirm"], &["tesseract"], "tesseract-data-", false)
    } else if ids.contains("suse") {
        (&["zypper", "--non-interactive", "install"], &["tesseract-ocr"], "tesseract-ocr-traineddata-", false)
    } else {
        return None;
    };
    let mut v: Vec<String> = cmd.iter().map(|s| s.to_string()).collect();
    if with_tesseract {
        v.extend(base.iter().map(|s| s.to_string()));
    }
    // Debian names packages with dashes (chi_sim is tesseract-ocr-chi-sim);
    // English comes with Tesseract there.
    let debian_eng = dash && !with_tesseract;
    v.extend(langs.iter().filter(|l| !(dash && **l == "eng") || debian_eng).map(|l| format!("{pack}{}", if dash { l.replace('_', "-") } else { l.to_string() })));
    Some(v)
}

/// Languages being installed through pkexec, and how the last install went.
#[derive(Default)]
pub struct Installer {
    running: Option<(Receiver<Result<(), String>>, Vec<String>)>,
    pub error: Option<String>,
    /// The last install went through.
    pub installed: bool,
    /// Typed in "Find a language".
    query: String,
}

impl Installer {
    pub fn busy(&self) -> bool {
        self.running.is_some()
    }

    /// Starts `cmd`; `langs` are turned on when it succeeds.
    pub fn start(&mut self, cmd: Vec<String>, langs: Vec<String>, waker: Option<rust_glass::app::Waker>) {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let apt = cmd.first().is_some_and(|c| c == "apt-get");
            let r = std::process::Command::new("pkexec").args(&cmd).status();
            let _ = tx.send(match r {
                Ok(s) if s.success() => Ok(()),
                Ok(s) => Err(failure(s.code(), apt)),
                Err(e) => Err(format!("pkexec: {e}")),
            });
            if let Some(w) = waker {
                w.wake();
            }
        });
        self.running = Some((rx, langs));
        self.error = None;
        self.installed = false;
    }

    /// Done now: the languages to turn on, or None while running or failed.
    pub fn poll(&mut self, ocr: &mut Ocr) -> bool {
        let Some((rx, _)) = &self.running else { return false };
        let Ok(r) = rx.try_recv() else { return false };
        let (_, langs) = self.running.take().unwrap();
        match r {
            Ok(()) => {
                self.installed = true;
                for l in langs {
                    if !ocr.languages.contains(&l) {
                        ocr.languages.push(l);
                    }
                }
                true
            }
            Err(e) => {
                self.error = Some(e);
                false
            }
        }
    }
}

/// Language chips: the most spoken, the desktop's and any chosen, each on
/// or off; chosen ones that are not installed get an install button.
/// `more`: a list of every language to add one from. Returns (changed,
/// installed now).
pub fn chooser(ui: &mut Ui, ocr: &mut Ocr, installed: &[String], inst: &mut Installer, more: bool) -> (bool, bool) {
    let mut changed = false;
    let done = inst.poll(ocr);
    changed |= done;
    let desk = desktop();
    let mut shown: Vec<String> = Vec::new();
    for c in desk.iter().copied().chain(TOP.iter().copied()) {
        if !shown.iter().any(|s| s == c) {
            shown.push(c.to_string());
        }
    }
    for c in ocr.languages.iter().chain(installed.iter()) {
        if c != "osd" && !shown.contains(c) {
            shown.push(c.clone());
        }
    }
    let accent = ui.ctx.theme.accent;
    let _ = &accent;
    let w = ui.available_width();
    // Chips in rows that wrap.
    let mut row: Vec<String> = Vec::new();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut x = 0.0;
    let st = TextStyle::new(ui.ctx.theme.body).weight(Weight::Semibold);
    for c in &shown {
        let on = ocr.languages.contains(c);
        let lw = ui.layout_text(name(c), &st).size.x + if on { 62.0 } else { 36.0 };
        if x + lw > w && !row.is_empty() {
            rows.push(std::mem::take(&mut row));
            x = 0.0;
        }
        x += lw + 6.0;
        row.push(c.clone());
    }
    rows.push(row);
    for r in rows {
        ui.horizontal(|ui| {
            ui.spacing = 6.0;
            for c in r {
                let on = ocr.languages.contains(&c);
                let have = installed.contains(&c);
                let label = if on && !have { format!("{} ↓", name(&c)) } else { name(&c).to_string() };
                let mut b = Button::new(&label).small();
                b = if on { b.tinted(accent) } else { b.kind(ButtonKind::Glass) };
                if on {
                    b = b.icon(Icon::Check);
                }
                let resp = ui.add(b);
                if resp.hovered {
                    let tip = match (on, have) {
                        (true, true) => tr("Read. Click to stop reading it."),
                        (true, false) => tr("Chosen, not installed yet: install below."),
                        (false, true) => tr("Installed. Click to read it too."),
                        (false, false) => tr("Click to choose it; it is installed below."),
                    };
                    tooltip(ui.ctx, resp.id, resp.rect, tip);
                }
                if resp.clicked() {
                    ocr.languages.retain(|l| *l != c);
                    if !on {
                        ocr.languages.push(c.clone());
                    }
                    changed = true;
                }
            }
        });
    }
    if more {
        // Every other language, found by typing its name.
        ui.add(TextEdit::new(&mut inst.query).hint(tr("Find another language…")).icon(Icon::Search).width(260.0));
        let q = inst.query.trim().to_lowercase();
        if !q.is_empty() {
            let hits: Vec<&(&str, &str)> =
                ALL.iter().filter(|(c, n)| !shown.iter().any(|s| s == c) && (n.to_lowercase().contains(&q) || name(c).to_lowercase().contains(&q) || *c == q)).take(8).collect();
            ui.horizontal(|ui| {
                ui.spacing = 6.0;
                for (c, _) in &hits {
                    if ui.add(Button::new(name(c)).small().icon(Icon::Plus).plain()).clicked() {
                        ocr.languages.push(c.to_string());
                        inst.query.clear();
                        changed = true;
                    }
                }
                if hits.is_empty() {
                    ui.caption(tr("No such language in Tesseract."));
                }
            });
        }
    }
    let missing: Vec<&str> = ocr.languages.iter().map(String::as_str).filter(|l| !installed.iter().any(|i| i == l)).collect();
    if inst.busy() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.caption(tr("Installing…"));
        });
        ui.ctx.request_repaint();
    } else if !missing.is_empty() {
        let tesseract = installed.is_empty();
        if let Some(cmd) = install_command(&missing, tesseract) {
            let names: Vec<&str> = missing.iter().map(|l| name(l)).collect();
            let label = if tesseract { tr("Install Tesseract").to_string() } else if names.len() == 1 { trf("Install {language}", &[("language", names[0])]) } else { trf("Install {n} languages", &[("n", &names.len().to_string())]) };
            if ui.add(Button::new(&label).icon(Icon::Plus)).clicked() {
                inst.start(cmd.clone(), Vec::new(), ui.ctx.waker.clone());
            }
            ui.text_with(&format!("  sudo {}", cmd.join(" ")), TextStyle::new(ui.ctx.theme.caption).mono(), ui.surface.secondary());
        } else {
            ui.caption(tr("Install Tesseract and its language data with your package manager."));
        }
    }
    if let Some(e) = &inst.error {
        ui.caption(&trf("Not installed: {error}", &[("error", e)]));
    } else if inst.installed && !inst.busy() {
        ui.caption(tr("Installed."));
    }
    (changed, done)
}
