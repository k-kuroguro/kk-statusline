//! Users write only the keys they change, so the embedded defaults fill in the rest.

use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::PathBuf;
use toml::{Table, Value};

const DEFAULT: &str = include_str!("default.toml");

#[derive(Deserialize)]
pub struct Config {
   pub padding: usize,
   pub nerd_font_width: usize,
   pub colors: BTreeMap<String, Value>,
   pub breakpoints: BTreeMap<String, usize>,
   pub symbols: BTreeMap<String, String>,
   pub git: Refresh,
   pub pr: Refresh,
   pub lines: Vec<Line>,
   items: BTreeMap<String, Table>,
   #[serde(default)]
   pub commands: BTreeMap<String, Command>,
}

#[derive(Deserialize, Clone, Copy)]
pub struct Refresh {
   pub ttl: u64,
   pub retry: u64,
   /// Only git may block a render on a cold cache; this caps how long.
   #[serde(default)]
   pub wait_ms: u64,
}

#[derive(Deserialize, Clone)]
pub struct Command {
   pub command: String,
   #[serde(default = "ttl")]
   pub ttl: u64,
   #[serde(default = "timeout")]
   pub timeout: u64,
   #[serde(default = "retry")]
   pub retry: u64,
}

fn ttl() -> u64 {
   60
}
fn timeout() -> u64 {
   5
}
fn retry() -> u64 {
   30
}

#[derive(Deserialize)]
pub struct Line {
   #[serde(default)]
   pub left: Vec<Group>,
   #[serde(default)]
   pub right: Vec<Group>,
}

#[derive(Deserialize, Clone)]
#[serde(untagged)]
pub enum Group {
   Items(Vec<String>),
   Labeled { label: String, items: Vec<String> },
}

/// Breakpoints change item settings by width, so an item is resolved for the current width.
#[derive(Deserialize, Default, Clone)]
#[serde(default)]
pub struct Item {
   pub show: Option<bool>,
   /// "short" exists for narrow terminals where the full form doesn't fit.
   pub format: Option<String>,
   pub color: Option<String>,
   pub label: Option<String>,
   pub bold: bool,
   pub priority: i64,
   pub max_width: Option<usize>,
   pub min_width: Option<usize>,
   pub bar_min: usize,
   pub bar_max: usize,
   pub warn: Option<f64>,
   pub crit: Option<f64>,
   /// Lets an item move rows at a breakpoint without rewriting the whole layout.
   pub line: Option<usize>,
   pub side: Option<String>,
}

impl Config {
   pub fn path() -> Option<PathBuf> {
      let base = std::env::var_os("XDG_CONFIG_HOME")
         .filter(|v| !v.is_empty())
         .map(PathBuf::from)
         .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
      Some(base.join("kk-statusline/config.toml"))
   }

   /// A broken user config must not blank the status line, so fall back to the defaults.
   pub fn load() -> Config {
      let user = Self::path().and_then(|p| match std::fs::read_to_string(&p) {
         Ok(s) => Some(s),
         Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
               eprintln!("kk-statusline: {}: {e}", p.display());
            }
            None
         }
      });
      match Self::parse(user.as_deref().unwrap_or("")) {
         Ok(c) => c,
         Err(e) => {
            eprintln!("kk-statusline: config: {e}");
            Self::default()
         }
      }
   }

   pub fn parse(user: &str) -> Result<Config, toml::de::Error> {
      let mut base: Table = toml::from_str(DEFAULT)?;
      merge(&mut base, toml::from_str(user)?);
      let config: Config = Value::Table(base).try_into()?;
      // Item type errors only appear after breakpoints are merged, so check them here.
      for table in config.items.values() {
         for width in config.breakpoints.values().chain([&0]) {
            config.resolve(table, *width)?;
         }
      }
      Ok(config)
   }

   fn resolve(&self, table: &Table, columns: usize) -> Result<Item, toml::de::Error> {
      let mut merged = table.clone();
      let at = merged.remove("at");
      let mut points: Vec<_> = self
         .breakpoints
         .iter()
         .filter(|(_, w)| **w <= columns)
         .collect();
      points.sort_by_key(|(_, w)| **w);
      for (name, _) in points {
         if let Some(Value::Table(over)) = at.as_ref().and_then(|a| a.get(name)) {
            merge(&mut merged, over.clone());
         }
      }
      Value::Table(merged).try_into()
   }

   pub fn item(&self, name: &str, columns: usize) -> Item {
      self
         .items
         .get(name)
         .and_then(|t| self.resolve(t, columns).ok())
         .unwrap_or_default()
   }

   pub fn symbol(&self, name: &str) -> &str {
      self.symbols.get(name).map_or("", String::as_str)
   }
}

impl Default for Config {
   fn default() -> Self {
      // A panic here would blank every render, so a test guards the built-in defaults instead.
      Self::parse("").expect("built-in default.toml")
   }
}

fn merge(base: &mut Table, over: Table) {
   for (key, value) in over {
      match (base.get_mut(&key), value) {
         (Some(Value::Table(b)), Value::Table(o)) => merge(b, o),
         (_, value) => {
            base.insert(key, value);
         }
      }
   }
}
