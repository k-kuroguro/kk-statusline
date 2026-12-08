//! An item with no value returns None, so its label disappears too and no stray text is left.

use crate::config::{Config, Item};
use crate::git::Status;
use crate::input::Input;
use crate::text::{self, paint};
use crate::transcript::{self, Tail, Tokens};
use crate::{cache, external, git};
use std::cell::OnceCell;
use std::path::Path;

/// TTL is reported to the second, so go cold a few seconds early rather than show a dead cache as warm.
const SAFETY_MARGIN: i64 = 5;

pub struct Context<'a> {
   pub config: &'a Config,
   pub input: &'a Input,
   pub now: i64,
   git: OnceCell<Option<Status>>,
   tokens: OnceCell<Option<(u64, u64)>>,
}

/// Bars and truncatable text need the final width, so they are built after layout.
pub enum Content {
   Text(String),
   Bar {
      percent: f64,
      color: String,
      tail: String,
   },
   /// `body` is the only part cut when the row is too narrow, so `head` stays readable.
   Shrink {
      head: String,
      body: String,
      color: String,
   },
}

impl<'a> Context<'a> {
   pub fn new(config: &'a Config, input: &'a Input) -> Self {
      Context {
         config,
         input,
         now: cache::now(),
         git: OnceCell::new(),
         tokens: OnceCell::new(),
      }
   }

   fn git(&self) -> Option<&Status> {
      self
         .git
         .get_or_init(|| git::load(self.config, Path::new(self.input.dir()?)))
         .as_ref()
   }

   fn tokens(&self) -> Option<(u64, u64)> {
      *self.tokens.get_or_init(|| {
         let latest = || {
            Some((
               self
                  .input
                  .u64("/context_window/current_usage/input_tokens")?,
               self
                  .input
                  .u64("/context_window/current_usage/output_tokens")?,
            ))
         };
         let (Some(session), Some(path)) = (
            self.input.str("/session_id"),
            self.input.str("/transcript_path"),
         ) else {
            return latest();
         };
         // Show 0 until the first count lands, rather than hiding the item and shifting the row.
         Some(match transcript::load(session, path) {
            Tokens::Total(i, o) => (i, o),
            Tokens::Pending => (0, 0),
            Tokens::Unreadable => latest().unwrap_or_default(),
         })
      })
   }

   fn color<'b>(&self, item: &'b Item) -> &'b str {
      item.color.as_deref().unwrap_or("default")
   }

   fn threshold_color(&self, item: &Item, percent: f64) -> String {
      if item.crit.is_some_and(|t| percent >= t) {
         "crit".into()
      } else if item.warn.is_some_and(|t| percent >= t) {
         "warn".into()
      } else {
         self.color(item).into()
      }
   }

   fn plain(&self, item: &Item, value: String) -> Option<Content> {
      let max = item.max_width.unwrap_or(usize::MAX);
      let value = text::truncate(
         &value,
         max,
         self.config.symbol("ellipsis"),
         self.config.nerd_font_width,
      );
      Some(Content::Text(paint(self.config, self.color(item), &value)))
   }

   fn cache_usage(&self, field: &str) -> Option<u64> {
      self
         .input
         .u64(&format!("/context_window/current_usage/{field}"))
   }

   pub fn content(&self, name: &str, item: &Item) -> Option<Content> {
      let short = item.format.as_deref() == Some("short");
      match name {
         "model" => {
            let full = self
               .input
               .str("/model/display_name")
               .or_else(|| self.input.str("/model/id"))
               .or_else(|| self.input.str("/model"))?;
            let name = match full.find(" (") {
               Some(i) if full.ends_with(')') => &full[..i],
               _ => full,
            };
            self.plain(item, text::clean(name))
         }
         "effort" => self.plain(item, text::clean(self.input.str("/effort/level")?)),
         "branch" => self.branch(item),
         "git_status" => self.git_status(),
         "git_lines" => self.git_lines(),
         "worktree" => {
            self.git().filter(|g| g.linked_worktree)?;
            self.plain(item, self.config.symbol("worktree").to_string())
         }
         "pr" => self.pr(item, short),
         "context" => self.context(item, short),
         "tokens_in" => self.plain(item, text::tokens(self.tokens()?.0, 1)),
         "tokens_out" => self.plain(item, text::tokens(self.tokens()?.1, 1)),
         "usage_5h" => self.usage("five_hour", item, short),
         "usage_7d" => self.usage("seven_day", item, short),
         "cache_hit" => {
            let read = self.cache_usage("cache_read_input_tokens").unwrap_or(0);
            let write = self.cache_usage("cache_creation_input_tokens").unwrap_or(0);
            if read == 0 {
               return None;
            }
            let rate = read as f64 / (read as f64 + write as f64) * 100.0;
            self.plain(item, format!("{rate:.1}%"))
         }
         "cache_read" | "cache_write" => {
            let field = if name == "cache_read" {
               "cache_read_input_tokens"
            } else {
               "cache_creation_input_tokens"
            };
            let count = self.cache_usage(field).filter(|n| *n > 0)?;
            let total: u64 = [
               "input_tokens",
               "cache_read_input_tokens",
               "cache_creation_input_tokens",
            ]
            .iter()
            .filter_map(|f| self.cache_usage(f))
            .fold(0, u64::saturating_add);
            let mut value = text::tokens(count, 1);
            if !short {
               value += &format!(" ({:.1}%)", count as f64 / total as f64 * 100.0);
            }
            self.plain(item, value)
         }
         "cache_miss" => self.cache_miss(item, short),
         "cache_timer" => self.cache_timer(item),
         _ => {
            let command = name.strip_prefix("cmd.")?;
            let spec = self.config.commands.get(command)?;
            let out = external::command_output(
               command,
               spec,
               self.input.dir().unwrap_or(""),
               self.input.raw(),
            )?;
            self.plain(item, out)
         }
      }
   }

   fn branch(&self, item: &Item) -> Option<Content> {
      let status = self.git()?;
      let symbols = self.config;
      let max = item.max_width.unwrap_or(usize::MAX);
      let cut = |s: &str| {
         text::truncate(
            &text::clean(s),
            max,
            symbols.symbol("ellipsis"),
            symbols.nerd_font_width,
         )
      };
      let (value, color, reference) = match (&status.branch, &status.sha) {
         (Some(branch), _) => (cut(branch), self.color(item), branch.as_str()),
         (None, Some(sha)) => (
            format!("{}{sha}", symbols.symbol("detached")),
            "detached",
            sha.as_str(),
         ),
         (None, None) => return None,
      };
      let mut shown = paint(self.config, color, &value);
      if let (Some(host), Some(owner), Some(repo)) = (
         self.input.str("/workspace/repo/host"),
         self.input.str("/workspace/repo/owner"),
         self.input.str("/workspace/repo/name"),
      ) {
         let kind = if status.branch.is_some() {
            "tree"
         } else {
            "commit"
         };
         let url = format!(
            "https://{host}/{owner}/{repo}/{kind}/{}",
            encode_path(reference)
         );
         shown = text::link(&url, &shown);
      }
      let prefix = paint(self.config, self.color(item), symbols.symbol("branch"));
      Some(Content::Text(format!("{prefix}{shown}")))
   }

   fn git_status(&self) -> Option<Content> {
      let status = self.git()?;
      let part = |symbol: &str, color: &str, n: u64| {
         if n == 0 {
            String::new()
         } else {
            paint(
               self.config,
               color,
               &format!("{}{n}", self.config.symbol(symbol)),
            )
         }
      };
      let tracking =
         part("behind", "behind", status.behind) + &part("ahead", "behind", status.ahead);
      let changes = [
         ("unmerged", status.unmerged),
         ("staged", status.staged),
         ("unstaged", status.unstaged),
         ("untracked", status.untracked),
         ("stash", status.stash),
      ]
      .map(|(name, n)| part(name, name, n))
      .concat();
      let parts: Vec<_> = [tracking, changes]
         .into_iter()
         .filter(|s| !s.is_empty())
         .collect();
      (!parts.is_empty()).then(|| Content::Text(parts.join(" ")))
   }

   fn git_lines(&self) -> Option<Content> {
      let status = self.git()?;
      let mut out = String::new();
      if status.insertions > 0 {
         out += &paint(self.config, "add", &format!("+{}", status.insertions));
      }
      if status.deletions > 0 {
         out += &paint(self.config, "del", &format!("-{}", status.deletions));
      }
      (!out.is_empty()).then(|| Content::Text(format!("({out})")))
   }

   fn pr(&self, item: &Item, short: bool) -> Option<Content> {
      let number = self.input.u64("/pr/number")?;
      let url = self.input.str("/pr/url").unwrap_or("");
      let color = self.color(item).to_string();
      let label = paint(self.config, &color, &format!("PR #{number}"));
      let head = text::link(url, &label);
      let title = if short {
         None
      } else {
         external::pr_title(self.config, url, number)
      };
      Some(match title.filter(|t| !t.is_empty()) {
         Some(title) => Content::Shrink {
            head,
            body: text::truncate(
               &title,
               item.max_width.unwrap_or(usize::MAX),
               self.config.symbol("ellipsis"),
               self.config.nerd_font_width,
            ),
            color,
         },
         None => Content::Text(head),
      })
   }

   fn context(&self, item: &Item, short: bool) -> Option<Content> {
      let size = self
         .input
         .u64("/context_window/context_window_size")
         .filter(|s| *s > 0)?;
      // current_usage is absent before the first response and right after compact, so fall back.
      let used = match self.cache_usage("input_tokens") {
         Some(input) => Some(
            input
               .saturating_add(self.cache_usage("cache_creation_input_tokens").unwrap_or(0))
               .saturating_add(self.cache_usage("cache_read_input_tokens").unwrap_or(0)),
         ),
         None => self
            .input
            .f64("/context_window/used_percentage")
            .map(|p| (p / 100.0 * size as f64) as u64),
      };
      let percent = used.map_or(0.0, |u| (u as f64 / size as f64 * 100.0).clamp(0.0, 100.0));
      let color = self.threshold_color(item, percent);
      let value = match used {
         Some(_) if short => format!("{percent:.0}%"),
         Some(used) => format!(
            "{}/{} ({percent:.0}%)",
            text::tokens(used, 0),
            text::tokens(size, 0)
         ),
         None if short => "??".into(),
         None => format!("??/{}", text::tokens(size, 0)),
      };
      Some(Content::Bar {
         percent,
         tail: format!(" {}", paint(self.config, &color, &value)),
         color,
      })
   }

   fn usage(&self, window: &str, item: &Item, short: bool) -> Option<Content> {
      let percent = self
         .input
         .f64(&format!("/rate_limits/{window}/used_percentage"))?;
      let resets = self
         .input
         .f64(&format!("/rate_limits/{window}/resets_at"))
         .map(|t| t as i64);
      let color = self.threshold_color(item, percent);
      // Fixed width so the usage columns line up across rows.
      let mut tail = paint(
         self.config,
         &color,
         &format!("{:>6}", format!("{percent:.1}%")),
      );
      // At 100.0% the number would touch the bar, so keep a space.
      if percent >= 99.95 {
         tail.insert(0, ' ');
      }
      if let Some(t) = resets.filter(|_| !short) {
         let reset = self.config.symbol("reset");
         // A same-width blank after the reset keeps the row from shifting.
         let rest = if t > self.now {
            format!("{reset}{:>8}", text::duration(t - self.now))
         } else {
            " ".repeat(text::width(reset, self.config.nerd_font_width) + 8)
         };
         tail += &format!(" {}", paint(self.config, "dim", &rest));
      }
      Some(Content::Bar {
         percent,
         color,
         tail,
      })
   }

   fn cache_miss(&self, item: &Item, short: bool) -> Option<Content> {
      let at = self.input.f64("/prompt_cache/last_miss_at")? as i64;
      let age = self.now - at;
      let mut value = if age < 60 {
         "just now".to_string()
      } else {
         format!("{} ago", text::duration(age))
      };
      if !short {
         let cause = self.input.value("/prompt_cache/last_miss_cause");
         let causes: Vec<String> = cause
            .and_then(|c| c["causes"].as_array())
            .map(|a| {
               a.iter()
                  .filter_map(|n| n.as_str())
                  .map(|n| miss_cause(n, cause.unwrap_or(&serde_json::Value::Null)))
                  .collect()
            })
            .unwrap_or_default();
         let causes = if causes.is_empty() {
            "cause unknown".to_string()
         } else {
            causes.join(", ")
         };
         value = format!("{value}, {}", text::clean(&causes));
      }
      self.plain(item, value)
   }

   fn cache_timer(&self, item: &Item) -> Option<Content> {
      let cache = self.input.value("/prompt_cache");
      if cache.is_some_and(|c| c["caching_observed"] == false) {
         return None;
      }
      let mut ttl = match cache.and_then(|c| c["ttl"].as_str()) {
         Some("1h") => 3600,
         _ => 300,
      };
      let reported = cache.and_then(|c| {
         if c["warm"] == false {
            Some(0)
         } else {
            c["expires_at"].as_f64().map(|e| e as i64 - self.now)
         }
      });
      let remaining = match reported {
         Some(r) => r,
         None => match transcript::tail(self.input.str("/transcript_path")?)? {
            Tail::Working => {
               return self.plain(item, format!("{} HOT", self.config.symbol("hot")));
            }
            Tail::Idle(at, written) => {
               // `prompt_cache` is missing right after resume, so the transcript's TTL is the only source.
               ttl = written.unwrap_or(ttl);
               ttl - SAFETY_MARGIN - (self.now - at)
            }
         },
      };
      let ratio = remaining as f64 / (ttl - SAFETY_MARGIN) as f64;
      let (symbol, value) = if remaining <= 0 {
         ("cold", "COLD".to_string())
      } else if ratio > 0.5 {
         ("fresh", text::countdown(remaining))
      } else if ratio > 0.2 {
         ("draining", text::countdown(remaining))
      } else {
         ("urgent", text::countdown(remaining))
      };
      self.plain(item, format!("{} {value}", self.config.symbol(symbol)))
   }
}

fn miss_cause(name: &str, details: &serde_json::Value) -> String {
   match name {
      "tools_changed" => {
         let counts: Vec<String> = [("tools_added", "+"), ("tools_removed", "−")]
            .iter()
            .filter_map(|(key, sign)| {
               details[key]
                  .as_i64()
                  .filter(|n| *n != 0)
                  .map(|n| format!("{sign}{n}"))
            })
            .collect();
         if counts.is_empty() {
            "tools changed".into()
         } else {
            format!("tools changed ({})", counts.join(", "))
         }
      }
      "system_prompt_changed" => match details["system_char_delta"].as_i64().filter(|n| *n != 0) {
         Some(n) => {
            let sign = if n < 0 { "−" } else { "+" };
            format!("system prompt changed ({sign}{} chars)", n.unsigned_abs())
         }
         None => "system prompt changed".into(),
      },
      _ => match name.strip_prefix("ttl_expired_") {
         Some(ttl) => format!("{ttl} TTL expired"),
         None => name.replace('_', " "),
      },
   }
}

fn encode_path(s: &str) -> String {
   s.bytes()
      .map(|b| {
         if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            (b as char).to_string()
         } else {
            format!("%{b:02X}")
         }
      })
      .collect()
}
