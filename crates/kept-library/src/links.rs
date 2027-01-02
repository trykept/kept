//! Where clips go to get a link, and the user's keys for it.

use crate::app::{later, open, with, App};
use crate::share::After;
use crate::*;
use kept_core::links::{sharex, Service, Uploader};
use kept_core::tr;
use kept_platform::{copy_text, secret, shell, web, PlatformError};
use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;

/// The places in the list: the ones Kept sends to, then Imgur, where the user drops the clip, and
/// then the user's own.
const IMGUR: usize = Service::ALL.len();
const OWN: usize = IMGUR + 1;
const IMGUR_PAGE: &str = "https://imgur.com/upload";
const TIKTOK_PAGE: &str = "https://www.tiktok.com/upload";

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    host: String,
    premium: bool,
    /// By place. Hidden by Windows, and written as hex.
    keys: BTreeMap<String, String>,
    own: String,
}

#[derive(Default)]
pub struct Links {
    file: PathBuf,
    saved: Saved,
    stop: Option<Arc<AtomicBool>>,
    link: String,
}

fn hide(text: &str) -> Option<String> {
    Some(secret::hide(text)?.iter().map(|b| format!("{b:02x}")).collect())
}

fn show(hex: &str) -> Option<String> {
    let pairs = hex.as_bytes().chunks(2).map(|p| std::str::from_utf8(p).ok());
    let bytes: Option<Vec<u8>> = pairs.map(|p| u8::from_str_radix(p?, 16).ok()).collect();
    secret::show(&bytes?)
}

impl Links {
    pub fn open(file: &Path) -> Self {
        let text = std::fs::read_to_string(file).unwrap_or_default();
        Self {
            file: file.into(),
            saved: serde_json::from_str(&text).unwrap_or_default(),
            ..Default::default()
        }
    }

    fn save(&self) -> Result<(), PlatformError> {
        let wrong = |e: String| PlatformError::Os(e);
        let text = serde_json::to_string_pretty(&self.saved).map_err(|e| wrong(e.to_string()))?;
        if let Some(d) = self.file.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        std::fs::write(&self.file, text).map_err(|e| wrong(e.to_string()))
    }

    fn host(&self) -> usize {
        match self.saved.host.as_str() {
            "imgur" => IMGUR,
            "own" => OWN,
            id => Service::ALL.iter().position(|s| s.id() == id).unwrap_or(0),
        }
    }

    fn own(&self) -> Option<Uploader> {
        sharex(&show(&self.saved.own)?).ok()
    }

    fn uploader(&self) -> Option<Uploader> {
        let service = match self.host() {
            OWN => return self.own(),
            n => *Service::ALL.get(n)?,
        };
        let key = self.saved.keys.get(service.id()).and_then(|k| show(k));
        if service.needs_key() && key.is_none() {
            return None;
        }
        Some(service.uploader(&key.unwrap_or_default()))
    }

    /// The most bytes that the chosen place takes.
    pub fn limit(&self) -> u64 {
        match Service::ALL.get(self.host()) {
            Some(Service::EzHost) if !self.saved.premium => 25_000_000,
            Some(Service::EzHost | Service::Nest) => 100_000_000,
            Some(Service::Litterbox) => 500_000_000,
            // What another place takes is only known once it says no.
            None if self.host() == OWN => 1_000_000_000,
            _ => 200_000_000,
        }
    }

    /// Whether the user gives the file to the place by dragging it.
    pub fn by_hand(&self) -> bool {
        self.host() == IMGUR
    }
}

pub fn connect(window: &Main) {
    let e = window.global::<Editor>();
    e.on_choose_place(|place| {
        with(|a| {
            a.ui(|w| w.global::<Editor>().set_place(place));
            a.forget_link();
            a.share(true);
        })
    });
    e.on_choose_shape(|whole| {
        with(|a| {
            a.ui(|w| w.global::<Editor>().set_whole(whole));
            a.share(true);
        })
    });
    e.on_choose_host(|n| {
        with(|a| {
            a.links.saved.host = match n as usize {
                IMGUR => "imgur".into(),
                OWN => "own".into(),
                n => Service::ALL.get(n).map(|s| s.id().to_string()).unwrap_or_default(),
            };
            a.links_changed();
        })
    });
    e.on_set_premium(|on| {
        with(|a| {
            a.links.saved.premium = on;
            a.links_changed();
        })
    });
    e.on_save_key(|key| {
        with(|a| {
            let (key, Some(s)) = (key.trim(), Service::ALL.get(a.links.host())) else { return };
            // A header cannot hold anything else.
            if key.is_empty() || !key.bytes().all(|b| b.is_ascii_graphic()) {
                return;
            }
            match hide(key) {
                Some(h) => {
                    a.links.saved.keys.insert(s.id().into(), h);
                    a.links_changed();
                }
                None => a.report(Err(PlatformError::Os(tr!("Windows could not hide the key.")))),
            }
        })
    });
    e.on_forget_key(|| {
        with(|a| {
            match Service::ALL.get(a.links.host()) {
                Some(s) => drop(a.links.saved.keys.remove(s.id())),
                None => a.links.saved.own.clear(),
            }
            a.links_changed();
        })
    });
    e.on_choose_file(|| {
        std::thread::spawn(|| {
            let Some(path) = shell::pick(shell::Pick::Sharex) else { return };
            later(move |a| a.take_sharex(&path));
        });
    });
    e.on_upload(|| {
        with(|a| {
            if let Some(r) = a.open_recipe() {
                a.link_step(LinkStep::Preparing, "");
                a.make(r, After::Upload);
            }
        })
    });
    e.on_stop_upload(|| {
        with(|a| {
            a.stop_copy();
            a.forget_link();
        })
    });
    e.on_copy_link(|| with(App::copy_link));
    e.on_open_link(|| with(|a| open(a.links.link.clone().into())));
    e.on_open_page(|| {
        with(|a| {
            let mut tiktok = false;
            a.ui(|w| tiktok = w.global::<Editor>().get_place() == Place::Tiktok);
            open(if tiktok { TIKTOK_PAGE } else { IMGUR_PAGE }.into());
        })
    });
}

impl App {
    fn take_sharex(&mut self, path: &Path) {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let hidden = sharex(&text).and_then(|_| hide(&text).ok_or(tr!("Windows could not hide the key.")));
        match hidden {
            Ok(h) => {
                self.links.saved.own = h;
                self.links_changed();
            }
            Err(e) => self.report(Err(PlatformError::Os(e))),
        }
    }

    fn links_changed(&mut self) {
        let saved = self.links.save();
        self.report(saved);
        self.forget_link();
        self.show_links();
        self.share(true);
    }

    pub fn show_links(&self) {
        let l = &self.links;
        let own = l.own().map(|u| u.name);
        let names = Service::ALL.iter().map(|s| s.uploader("").name);
        let names = names.chain(["Imgur".into(), own.unwrap_or_else(|| tr!("Another one (ShareX file)"))]);
        let names: Vec<SharedString> = names.map(Into::into).collect();
        let needs = Service::ALL.get(l.host()).map_or(l.host() == OWN, |s| s.needs_key());
        let to = l.uploader().map(|u| u.name).unwrap_or_default();
        self.ui(|w| {
            let e = w.global::<Editor>();
            e.set_hosts(ModelRc::new(VecModel::from(names)));
            e.set_host(l.host() as i32);
            e.set_needs_key(needs);
            e.set_ready_to_send(!to.is_empty());
            e.set_host_name(to.into());
            e.set_premium(l.saved.premium);
        });
    }

    /// Also stops a clip that is on its way.
    pub fn forget_link(&mut self) {
        if let Some(s) = self.links.stop.take() {
            s.store(true, Relaxed);
        }
        self.links.link.clear();
        self.link_step(LinkStep::None, "");
    }

    pub fn link_step(&self, step: LinkStep, words: &str) {
        self.ui(|w| {
            let e = w.global::<Editor>();
            e.set_link_step(step);
            e.set_link(words.into());
            e.set_sent(0.0);
        });
    }

    /// Sends a copy that is ready.
    pub fn upload(&mut self, path: PathBuf, size: u64) {
        let Some(u) = self.links.uploader() else { return self.link_step(LinkStep::None, "") };
        self.link_step(LinkStep::Sending, "");
        let stop = Arc::new(AtomicBool::new(false));
        if let Some(old) = self.links.stop.replace(stop.clone()) {
            old.store(true, Relaxed);
        }
        std::thread::spawn(move || {
            let sent = send(&u, &path, size, &stop);
            later(move |a| {
                if stop.load(Relaxed) {
                    return;
                }
                a.links.stop = None;
                match sent {
                    Ok(link) => {
                        a.link_step(LinkStep::Done, &link);
                        a.links.link = link;
                        a.copy_link();
                    }
                    Err(e) => a.link_step(LinkStep::Failed, &e),
                }
            });
        });
    }

    fn copy_link(&mut self) {
        // Tests have a folder of their own, and must leave the user's clipboard alone.
        let test = std::env::var_os("KEPT_DATA").is_some();
        match if test { Ok(()) } else { copy_text(&self.links.link) } {
            Ok(()) => self.tell(Notice::LinkCopied, ""),
            Err(e) => self.report(Err(e)),
        }
    }
}

fn send(u: &Uploader, path: &Path, size: u64, stop: &Arc<AtomicBool>) -> Result<String, String> {
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let now = std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_nanos();
    let form = u.form(&name, &format!("kept{now:032x}"));
    let (url, headers) = u.ask(&name);
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let shown = std::cell::Cell::new(0.0);
    let go_on = |gone: u64| {
        let part = gone as f32 / size.max(1) as f32;
        if part - shown.get() > 0.01 {
            shown.set(part);
            let stop = stop.clone();
            later(move |a| {
                if !stop.load(Relaxed) {
                    a.ui(|w| w.global::<Editor>().set_sent(part));
                }
            });
        }
        !stop.load(Relaxed)
    };
    let (status, answer) =
        web::send(&u.method, &url, &headers, &form, &mut file, size, &go_on).map_err(|e| e.to_string())?;
    u.answer(status, &answer)
}
