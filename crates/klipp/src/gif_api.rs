//! GIF providers behind one interface.
//!
//! Tenor's API closed on 30 June 2026. Klipy is the first choice; GIPHY and
//! any Tenor v2 compatible service (such as a self hosted proxy that holds
//! the key) are alternatives. Responses are parsed leniently: the URLs are
//! looked up by the shapes each provider documents, with a fallback that
//! takes any `.gif` URL found in the item.

use klipp_core::config::GifsPlugin;
use serde_json::Value;

#[derive(Clone, Debug)]
pub struct Gif {
    pub id: String,
    pub title: String,
    /// Small animated preview.
    pub preview: String,
    pub preview_size: (f32, f32),
    /// The GIF to paste.
    pub full: String,
}

#[derive(Clone, Debug, Default)]
pub struct Page {
    pub gifs: Vec<Gif>,
    /// Token or page number for the next page, if there is one.
    pub next: Option<String>,
}

pub trait Provider: Send + Sync {
    fn name(&self) -> &'static str;
    /// Empty query lists trending GIFs.
    fn search(&self, query: &str, next: Option<&str>) -> Result<Page, String>;
}

pub fn provider(cfg: &GifsPlugin) -> Result<Box<dyn Provider>, String> {
    if cfg.api_key.trim().is_empty() && cfg.base_url.trim().is_empty() {
        return Err("Add an API key for the GIF provider in Settings → Plugins → GIFs.".into());
    }
    let base = |default: &str| if cfg.base_url.trim().is_empty() { default.to_string() } else { cfg.base_url.trim().trim_end_matches('/').to_string() };
    Ok(match cfg.provider.as_str() {
        "giphy" => Box::new(Giphy { base: base("https://api.giphy.com/v1"), cfg: cfg.clone() }),
        "tenor_compatible" => Box::new(TenorCompatible { base: base("https://api.klipy.com/v2"), cfg: cfg.clone() }),
        _ => Box::new(Klipy { base: base("https://api.klipy.com/api/v1"), cfg: cfg.clone() }),
    })
}

fn get(url: &str, query: &[(&str, String)]) -> Result<Value, String> {
    let mut req = ureq::get(url).header("User-Agent", concat!("klipp/", env!("CARGO_PKG_VERSION")));
    for (k, v) in query {
        req = req.query(*k, v);
    }
    let mut resp = req.call().map_err(|e| e.to_string())?;
    resp.body_mut().read_json::<Value>().map_err(|e| e.to_string())
}

fn s(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn f(v: &Value) -> f32 {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(0.0) as f32
}

/// Any `.gif` URL inside `v`, depth first.
fn any_gif(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if s.starts_with("https://") && s.contains(".gif") => Some(s.clone()),
        Value::Object(m) => m.values().find_map(any_gif),
        Value::Array(a) => a.iter().find_map(any_gif),
        _ => None,
    }
}

struct Klipy {
    base: String,
    cfg: GifsPlugin,
}

impl Klipy {
    fn content_filter(&self) -> &'static str {
        match self.cfg.rating.as_str() {
            "g" => "high",
            "pg" => "medium",
            "r" => "off",
            _ => "low",
        }
    }
}

impl Provider for Klipy {
    fn name(&self) -> &'static str {
        "Klipy"
    }

    fn search(&self, query: &str, next: Option<&str>) -> Result<Page, String> {
        let page = next.and_then(|n| n.parse::<u32>().ok()).unwrap_or(1);
        let what = if query.trim().is_empty() { "trending" } else { "search" };
        let url = format!("{}/{}/gifs/{what}", self.base, self.cfg.api_key.trim());
        let mut q = vec![
            ("page", page.to_string()),
            ("per_page", self.cfg.limit.clamp(8, 50).to_string()),
            ("locale", self.cfg.locale.clone()),
            ("content_filter", self.content_filter().to_string()),
        ];
        if !self.cfg.customer_id.is_empty() {
            q.push(("customer_id", self.cfg.customer_id.clone()));
        }
        if what == "search" {
            q.push(("q", query.trim().to_string()));
        }
        let v = get(&url, &q)?;
        if v.get("result").and_then(Value::as_bool) == Some(false) {
            let m: String = s(v.get("message").unwrap_or(&Value::Null)).chars().take(200).collect();
            return Err(if m.is_empty() { "Klipy refused the request".into() } else { m });
        }
        let data = v.get("data").unwrap_or(&Value::Null);
        let items = data.get("data").or(Some(data)).and_then(Value::as_array).cloned().unwrap_or_default();
        let gifs = items
            .iter()
            .filter_map(|it| {
                let file = it.get("file").unwrap_or(it);
                let pick = |sizes: &[&str]| {
                    sizes.iter().find_map(|sz| {
                        let g = file.get(*sz)?.get("gif")?;
                        let url = s(g.get("url")?);
                        (!url.is_empty()).then(|| (url, (f(g.get("width").unwrap_or(&Value::Null)), f(g.get("height").unwrap_or(&Value::Null)))))
                    })
                };
                let (preview, size) = pick(&["sm", "xs", "md"]).or_else(|| any_gif(it).map(|u| (u, (0.0, 0.0))))?;
                let full = pick(&["hd", "md", "sm"]).map(|p| p.0).unwrap_or_else(|| preview.clone());
                Some(Gif { id: s(it.get("id").or(it.get("slug")).unwrap_or(&Value::Null)), title: s(it.get("title").unwrap_or(&Value::Null)), preview, preview_size: size, full })
            })
            .collect();
        let more = data.get("has_next").and_then(Value::as_bool).unwrap_or(false);
        Ok(Page { gifs, next: more.then(|| (page + 1).to_string()) })
    }
}

struct TenorCompatible {
    base: String,
    cfg: GifsPlugin,
}

impl Provider for TenorCompatible {
    fn name(&self) -> &'static str {
        "Tenor compatible"
    }

    fn search(&self, query: &str, next: Option<&str>) -> Result<Page, String> {
        let what = if query.trim().is_empty() { "featured" } else { "search" };
        let mut q = vec![
            ("key", self.cfg.api_key.trim().to_string()),
            ("limit", self.cfg.limit.clamp(8, 50).to_string()),
            ("locale", self.cfg.locale.clone()),
            ("media_filter", "gif,tinygif".to_string()),
            ("contentfilter", match self.cfg.rating.as_str() { "g" => "high", "pg" => "medium", "r" => "off", _ => "low" }.to_string()),
        ];
        if what == "search" {
            q.push(("q", query.trim().to_string()));
        }
        if let Some(n) = next {
            q.push(("pos", n.to_string()));
        }
        if !self.cfg.customer_id.is_empty() {
            q.push(("customer_id", self.cfg.customer_id.clone()));
        }
        let v = get(&format!("{}/{what}", self.base), &q)?;
        let gifs = v
            .get("results")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|it| {
                        let m = it.get("media_formats")?;
                        let tiny = m.get("tinygif").or(m.get("gif"))?;
                        let dims = tiny.get("dims").and_then(Value::as_array);
                        let size = dims.map_or((0.0, 0.0), |d| (f(&d[0]), f(d.get(1).unwrap_or(&Value::Null))));
                        let full = m.get("gif").map(|g| s(g.get("url").unwrap_or(&Value::Null))).unwrap_or_default();
                        let preview = s(tiny.get("url")?);
                        Some(Gif { id: s(it.get("id").unwrap_or(&Value::Null)), title: s(it.get("content_description").unwrap_or(&Value::Null)), full: if full.is_empty() { preview.clone() } else { full }, preview, preview_size: size })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let next = v.get("next").map(s).filter(|n| !n.is_empty() && n != "0");
        Ok(Page { gifs, next })
    }
}

struct Giphy {
    base: String,
    cfg: GifsPlugin,
}

impl Provider for Giphy {
    fn name(&self) -> &'static str {
        "GIPHY"
    }

    fn search(&self, query: &str, next: Option<&str>) -> Result<Page, String> {
        let offset: u32 = next.and_then(|n| n.parse().ok()).unwrap_or(0);
        let limit = self.cfg.limit.clamp(8, 50);
        let what = if query.trim().is_empty() { "trending" } else { "search" };
        let mut q = vec![
            ("api_key", self.cfg.api_key.trim().to_string()),
            ("limit", limit.to_string()),
            ("offset", offset.to_string()),
            ("rating", self.cfg.rating.clone()),
            ("lang", self.cfg.locale.split('_').next().unwrap_or("en").to_string()),
        ];
        if what == "search" {
            q.push(("q", query.trim().to_string()));
        }
        let v = get(&format!("{}/gifs/{what}", self.base), &q)?;
        let gifs: Vec<Gif> = v
            .get("data")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|it| {
                        let im = it.get("images")?;
                        let small = im.get("fixed_width_small").or(im.get("fixed_width")).or(im.get("downsized"))?;
                        let full = im.get("original").or(im.get("downsized")).map(|o| s(o.get("url").unwrap_or(&Value::Null))).unwrap_or_default();
                        let preview = s(small.get("url")?);
                        Some(Gif {
                            id: s(it.get("id").unwrap_or(&Value::Null)),
                            title: s(it.get("title").unwrap_or(&Value::Null)),
                            preview_size: (f(small.get("width").unwrap_or(&Value::Null)), f(small.get("height").unwrap_or(&Value::Null))),
                            full: if full.is_empty() { preview.clone() } else { full },
                            preview,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let total = v.pointer("/pagination/total_count").and_then(Value::as_u64).unwrap_or(0);
        let next = (offset as u64 + limit as u64) < total;
        Ok(Page { next: next.then(|| (offset + limit).to_string()), gifs })
    }
}
