//! `gh` and user commands can be slow or hang, so their values come from the background.

use crate::{cache, config, run::run, text};
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

fn fresh(entry: Option<&Value>, ttl: u64) -> bool {
   entry
      .and_then(|e| e["at"].as_i64())
      .is_some_and(|at| cache::now() - at < ttl as i64)
}

fn stored(key: &str, value: &str) -> bool {
   cache::write(key, &json!({ "at": cache::now(), "value": value })).is_ok()
}

pub fn pr_key(url: &str, number: u64) -> String {
   cache::key("pr", &[url, &number.to_string()])
}

pub fn pr_title(config: &config::Config, url: &str, number: u64) -> Option<String> {
   if !url.starts_with("https://") {
      return None;
   }
   let key = pr_key(url, number);
   let entry = cache::read(&key);
   if !fresh(entry.as_ref(), config.pr.ttl) {
      cache::spawn(&key, config.pr.retry, 60, &["pr", url], None);
   }
   Some(text::clean(entry?["value"].as_str()?))
}

pub fn refresh_pr(key: &str, url: &str) -> bool {
   let mut command = Command::new("gh");
   command.args(["pr", "view", url, "--json", "title", "--jq", ".title"]);
   run(command, b"", Duration::from_secs(20)).is_some_and(|out| stored(key, out.trim()))
}

pub fn command_output(
   name: &str,
   spec: &config::Command,
   dir: &str,
   stdin: &[u8],
) -> Option<String> {
   let key = cache::key("cmd", &[name, &spec.command, dir]);
   let entry = cache::read(&key);
   if !fresh(entry.as_ref(), spec.ttl) {
      cache::spawn(
         &key,
         spec.retry,
         spec.timeout + 10,
         &["cmd", name, dir],
         Some(stdin),
      );
   }
   Some(text::clean(entry?["value"].as_str()?)).filter(|s| !s.is_empty())
}

/// Re-read the config here, so a command changed after the spawn isn't run from a stale copy.
pub fn refresh_command(key: &str, name: &str, dir: &str, stdin: &[u8]) -> bool {
   let config = config::Config::load();
   let Some(spec) = config.commands.get(name) else {
      return false;
   };
   let mut command = Command::new("sh");
   command.args(["-c", &spec.command]);
   if Path::new(dir).is_dir() {
      command.current_dir(dir);
   }
   run(command, stdin, Duration::from_secs(spec.timeout)).is_some_and(|out| {
      stored(
         key,
         &text::clean(&strip_ansi(out.lines().next().unwrap_or(""))),
      )
   })
}

fn strip_ansi(s: &str) -> String {
   let mut out = String::new();
   let mut chars = s.chars();
   while let Some(c) = chars.next() {
      if c == '\x1b' {
         if chars.next() == Some('[') {
            chars.by_ref().find(|c| ('@'..='~').contains(c));
         }
      } else {
         out.push(c);
      }
   }
   out
}
