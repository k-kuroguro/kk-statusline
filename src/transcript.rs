//! Long sessions make a full recount too slow for every render, so counts resume from the last offset.

use crate::cache;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;

/// Bump when the cache shape changes. An older entry can't be verified, so it is recounted.
const FORMAT: u8 = 2;

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Totals {
   format: u8,
   /// Rotation or an editor's save can replace the file; a new inode makes the offset meaningless.
   ident: Ident,
   offset: u64,
   /// The same inode can still be rewritten in place, so the content is checked too.
   fingerprint: u64,
   pub input: u64,
   pub output: u64,
   /// A message can be written more than once (resume, retry), so each ID counts once.
   seen: HashSet<String>,
}

impl Totals {
   fn fresh(ident: Ident) -> Self {
      Totals {
         format: FORMAT,
         ident,
         ..Totals::default()
      }
   }
}

/// Stamp after consuming, or the next check compares against stale state.
fn stamp(totals: &mut Totals, path: &str) -> std::io::Result<()> {
   let mut file = File::open(path)?;
   let meta = file.metadata()?;
   totals.ident = Ident::new(path, &meta);
   totals.fingerprint = fingerprint(&mut file, totals.offset)?;
   Ok(())
}

/// Matching identity and prefix make the saved offset safe. Same length alone isn't enough, since a rewrite can keep the size.
fn reusable(totals: &Totals, file: &mut File, ident: &Ident, len: u64) -> bool {
   totals.format == FORMAT
      && totals.ident.same_file(ident)
      && totals.offset <= len
      && (totals.offset < len || totals.ident == *ident)
      && fingerprint(file, totals.offset).ok() == Some(totals.fingerprint)
}

pub enum Tokens {
   Total(u64, u64),
   /// The first full read is slow, so it runs in the background and the render shows nothing yet.
   Pending,
   Unreadable,
}

pub fn key_for(session: &str) -> String {
   cache::key("tokens", &[session])
}

fn consume(totals: &mut Totals, path: &Path) -> std::io::Result<()> {
   let mut file = File::open(path)?;
   file.seek(SeekFrom::Start(totals.offset))?;
   let mut reader = BufReader::new(file);
   let mut line = Vec::new();
   loop {
      line.clear();
      let n = reader.read_until(b'\n', &mut line)?;
      // Claude Code may still be writing this line, so leave it for the next read.
      if n == 0 || line.last() != Some(&b'\n') {
         return Ok(());
      }
      totals.offset += n as u64;
      if !line.windows(7).any(|w| w == b"\"usage\"") {
         continue;
      }
      let Ok(row) = serde_json::from_slice::<Value>(&line) else {
         continue;
      };
      let message = &row["message"];
      let usage = &message["usage"];
      if row["type"] != "assistant" || !usage.is_object() {
         continue;
      }
      if let Some(id) = message["id"].as_str()
         && !totals.seen.insert(id.to_string())
      {
         continue;
      }
      totals.input = totals
         .input
         .saturating_add(usage["input_tokens"].as_u64().unwrap_or(0));
      totals.output = totals
         .output
         .saturating_add(usage["output_tokens"].as_u64().unwrap_or(0));
   }
}

pub fn load(session: &str, path: &str) -> Tokens {
   let Ok(meta) = std::fs::metadata(path) else {
      return Tokens::Unreadable;
   };
   if !meta.is_file() {
      return Tokens::Unreadable;
   }
   let key = key_for(session);
   let totals: Option<Totals> = cache::read(&key).and_then(|v| serde_json::from_value(v).ok());
   let Ok(mut file) = File::open(path) else {
      return Tokens::Unreadable;
   };
   let ident = Ident::new(path, &meta);
   match totals.filter(|t| reusable(t, &mut file, &ident, meta.len())) {
      Some(mut totals) => {
         let before = totals.offset;
         if meta.len() > before {
            if consume(&mut totals, Path::new(path)).is_err() || stamp(&mut totals, path).is_err() {
               return Tokens::Unreadable;
            }
            if totals.offset != before
               && let Ok(value) = serde_json::to_value(&totals)
            {
               let _ = cache::write(&key, &value);
            }
         }
         Tokens::Total(totals.input, totals.output)
      }
      None => {
         cache::spawn(&key, 30, 60, &["tokens", path], None);
         Tokens::Pending
      }
   }
}

pub fn refresh(key: &str, path: &str) -> bool {
   let Ok(meta) = std::fs::metadata(path) else {
      return false;
   };
   let mut totals = Totals::fresh(Ident::new(path, &meta));
   consume(&mut totals, Path::new(path)).is_ok()
      && stamp(&mut totals, path).is_ok()
      && serde_json::to_value(totals).is_ok_and(|v| cache::write(key, &v).is_ok())
}

/// Fallback for when `prompt_cache` is missing, such as right after a resume.
pub enum Tail {
   Working,
   /// The TTL from the latest cache write decides how long the cache is still warm.
   Idle(i64, Option<i64>),
}

/// Length and content can match after a rewrite, so inode and mtime catch what they miss.
#[derive(Serialize, Deserialize, Default, PartialEq, Clone, Debug)]
#[serde(default)]
struct Ident {
   path: String,
   dev: u64,
   ino: u64,
   /// Nanoseconds too: a rewrite within the same second must still change the identity.
   mtime: (i64, i64),
}

impl Ident {
   fn new(path: &str, meta: &std::fs::Metadata) -> Self {
      use std::os::unix::fs::MetadataExt;
      Ident {
         path: path.to_string(),
         dev: meta.dev(),
         ino: meta.ino(),
         mtime: (meta.mtime(), meta.mtime_nsec()),
      }
   }

   fn same_file(&self, other: &Ident) -> bool {
      self.path == other.path && self.dev == other.dev && self.ino == other.ino
   }
}

/// Hashes only the head and the window before `end`, so the check stays cheap on large files.
/// Edits in the middle go unseen; that is the trade-off for append-only resumes.
fn fingerprint(file: &mut File, end: u64) -> std::io::Result<u64> {
   const HEAD: u64 = 4 << 10;
   const WINDOW: u64 = 64 << 10;
   let head = read_range(file, 0, end.min(HEAD))?;
   let window = read_range(file, end.saturating_sub(WINDOW), end)?;
   let mut hash: u64 = 0xcbf29ce484222325;
   for byte in head.iter().chain(window.iter()) {
      hash ^= u64::from(*byte);
      hash = hash.wrapping_mul(0x100000001b3);
   }
   Ok(hash)
}

/// Lets a render read only the bytes appended since the last scan.
/// An unfinished last line stays out of `scanned`, so the next scan picks it up whole.
#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct TailCache {
   ident: Ident,
   /// Same length and identity means nothing changed, so the cached answer is reused.
   len: u64,
   /// A user message after the last response means the model is busy, not idle.
   working: bool,
   /// Idle time counts from the last response, not from the last write to the file.
   at: Option<i64>,
   scanned: u64,
   /// Detects a rewrite of bytes that were already scanned.
   fingerprint: u64,
   /// Kept so an append without a TTL can still use the last known one.
   latest_ttl: Option<i64>,
}

impl TailCache {
   fn tail(&self) -> Option<Tail> {
      match (self.working, self.at) {
         (true, _) => Some(Tail::Working),
         (false, Some(at)) => Some(Tail::Idle(at, self.latest_ttl)),
         (false, None) => None,
      }
   }
}

/// Caps the IO on the render path. A bigger append is rebuilt in the background instead.
const ADVANCE_LIMIT: u64 = 1 << 20;

pub fn tail(path: &str) -> Option<Tail> {
   let mut file = File::open(path).ok()?;
   let meta = file.metadata().ok()?;
   let ident = Ident::new(path, &meta);
   let len = meta.len();
   let key = cache::key("tail", &[path]);
   let cached = cache::read(&key).and_then(|v| serde_json::from_value::<TailCache>(v).ok());
   if let Some(c) = cached.as_ref().filter(|c| c.ident == ident && c.len == len) {
      return c.tail();
   }
   // A small append is cheap to read inline, and reading it now keeps the answer current.
   let small_append = cached
      .as_ref()
      .is_some_and(|c| resumable(c, &ident, len, &mut file) && len - c.scanned <= ADVANCE_LIMIT);
   if small_append {
      let state = advance(&mut file, cached.unwrap_or_default(), &ident, len).ok()?;
      if let Ok(value) = serde_json::to_value(&state) {
         let _ = cache::write(&key, &value);
      }
      return state.tail();
   }
   // A full read is too slow for render, so build it in the background and read only the tail now.
   let fallback = cached
      .as_ref()
      .filter(|c| c.ident.same_file(&ident))
      .and_then(|c| c.latest_ttl);
   cache::spawn(&key, 30, 60, &["tail", path], None);
   match search_idle(&mut file, len).ok()? {
      Some(Tail::Working) => Some(Tail::Working),
      Some(Tail::Idle(at, ttl)) => Some(Tail::Idle(at, ttl.or(fallback))),
      None => None,
   }
}

/// Uses the same key as `tail`, so the result lands in the cache that the next render reads.
pub fn build(key: &str, path: &str) -> bool {
   let Ok(mut file) = File::open(path) else {
      return false;
   };
   let Ok(meta) = file.metadata() else {
      return false;
   };
   let ident = Ident::new(path, &meta);
   let len = meta.len();
   let Ok(state) = advance(&mut file, TailCache::default(), &ident, len) else {
      return false;
   };
   serde_json::to_value(&state).is_ok_and(|v| cache::write(key, &v).is_ok())
}

/// An append keeps the prefix intact. A shorter or rewritten file can't be resumed.
fn resumable(prior: &TailCache, ident: &Ident, len: u64, file: &mut File) -> bool {
   prior.ident.same_file(ident)
      && prior.len < len
      && prior.scanned <= len
      && fingerprint(file, prior.scanned).ok() == Some(prior.fingerprint)
}

/// Reads only complete lines. A partial tail is left for the next scan.
fn advance(
   file: &mut File,
   mut state: TailCache,
   ident: &Ident,
   len: u64,
) -> std::io::Result<TailCache> {
   file.seek(SeekFrom::Start(state.scanned))?;
   let mut reader = BufReader::new((&mut *file).take(len.saturating_sub(state.scanned)));
   let mut line = Vec::new();
   loop {
      line.clear();
      let n = reader.read_until(b'\n', &mut line)?;
      if n == 0 || line.last() != Some(&b'\n') {
         break;
      }
      state.scanned += n as u64;
      apply(&mut state, &line);
   }
   // Update identity here, or the next render sees a mismatch and rescans from zero.
   state.ident = ident.clone();
   state.len = len;
   state.fingerprint = fingerprint(file, state.scanned)?;
   Ok(state)
}

/// Must agree with `scan`, which is the reference that the tests compare against.
fn apply(state: &mut TailCache, line: &[u8]) {
   let Ok(row) = serde_json::from_slice::<Value>(line) else {
      return;
   };
   if row["isSidechain"] == true {
      return;
   }
   match row["type"].as_str() {
      Some("assistant") => {
         state.working = false;
         let usage = &row["message"]["usage"];
         if let Some(ttl) = written_ttl(usage) {
            state.latest_ttl = Some(ttl);
         }
         let active = !usage.is_object()
            || ["cache_read_input_tokens", "cache_creation_input_tokens"]
               .iter()
               .any(|k| usage[k].as_u64().unwrap_or(0) > 0);
         if row["isApiErrorMessage"] != true
            && active
            && let Some(at) = row["timestamp"].as_str().and_then(parse_timestamp)
         {
            state.at = Some(at);
         }
      }
      Some("user") => state.working = !is_local_command(&row),
      _ => {}
   }
}

/// Render must not scan the whole file; the search stops at the first idle marker.
fn search_idle(file: &mut File, len: u64) -> std::io::Result<Option<Tail>> {
   let mut size: u64 = 32 * 1024;
   loop {
      let start = len.saturating_sub(size);
      let buf = read_range(file, start, len)?;
      if let Some(tail) = scan(&String::from_utf8_lossy(&buf)) {
         return Ok(Some(tail));
      }
      // A long transcript with no response must not stall the render.
      if start == 0 || size >= 4 << 20 {
         return Ok(None);
      }
      size *= 4;
   }
}

fn read_range(file: &mut File, start: u64, end: u64) -> std::io::Result<Vec<u8>> {
   file.seek(SeekFrom::Start(start))?;
   let mut buf = vec![0; (end - start) as usize];
   file.read_exact(&mut buf)?;
   Ok(buf)
}

/// Only responses that wrote the cache report a TTL; read-only responses don't.
fn written_ttl(usage: &Value) -> Option<i64> {
   let written = |k: &str| usage["cache_creation"][k].as_u64().unwrap_or(0) > 0;
   if written("ephemeral_1h_input_tokens") {
      Some(3600)
   } else if written("ephemeral_5m_input_tokens") {
      Some(300)
   } else {
      None
   }
}

/// Slash commands and interrupts are logged as user lines but don't mean the model is working.
fn is_local_command(row: &Value) -> bool {
   let content = &row["message"]["content"];
   let first = content
      .as_str()
      .or_else(|| content[0]["text"].as_str())
      .unwrap_or("");
   [
      "[Request interrupted by user",
      "<command-name>",
      "<local-command-",
   ]
   .iter()
   .any(|p| first.trim_start().starts_with(p))
}

fn scan(text: &str) -> Option<Tail> {
   let mut finished = false;
   let mut idle = None;
   for line in text.lines().rev() {
      let Ok(row) = serde_json::from_str::<Value>(line) else {
         continue;
      };
      if row["isSidechain"] == true {
         continue;
      }
      match row["type"].as_str() {
         Some("assistant") => {
            finished = true;
            let usage = &row["message"]["usage"];
            // The idle time is known; walk back only far enough to find a TTL.
            if let Some(at) = idle {
               if let Some(ttl) = written_ttl(usage) {
                  return Some(Tail::Idle(at, Some(ttl)));
               }
               continue;
            }
            let active = !usage.is_object()
               || ["cache_read_input_tokens", "cache_creation_input_tokens"]
                  .iter()
                  .any(|k| usage[k].as_u64().unwrap_or(0) > 0);
            if row["isApiErrorMessage"] != true
               && active
               && let Some(at) = row["timestamp"].as_str().and_then(parse_timestamp)
            {
               match written_ttl(usage) {
                  Some(ttl) => return Some(Tail::Idle(at, Some(ttl))),
                  None => idle = Some(at),
               }
            }
         }
         Some("user") if idle.is_none() => {
            if is_local_command(&row) {
               finished = true;
            } else if !finished {
               return Some(Tail::Working);
            }
         }
         _ => {}
      }
   }
   idle.map(|at| Tail::Idle(at, None))
}

/// Parses the one UTC form transcripts use, which avoids pulling in a date crate.
fn parse_timestamp(s: &str) -> Option<i64> {
   let num = |from: usize, to: usize| s.get(from..to)?.parse::<i64>().ok();
   if !s.ends_with('Z') {
      return None;
   }
   let (y, m, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
   // Howard Hinnant's days_from_civil, which avoids a date dependency.
   let y = if m <= 2 { y - 1 } else { y };
   let era = y.div_euclid(400);
   let yoe = y - era * 400;
   let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
   let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
   let days = era * 146097 + doe - 719468;
   Some(days * 86400 + num(11, 13)? * 3600 + num(14, 16)? * 60 + num(17, 19)?)
}

#[cfg(test)]
mod tests {
   use super::*;

   fn row(id: &str) -> String {
      format!(
         r#"{{"type":"assistant","message":{{"id":"{id}","usage":{{"input_tokens":10,"output_tokens":3}}}}}}"#
      )
   }

   /// Builds the state the way a render would, resuming from `prior` when that is safe.
   fn state_of(path: &Path, prior: Option<TailCache>) -> TailCache {
      let mut file = File::open(path).unwrap();
      let meta = file.metadata().unwrap();
      let ident = Ident::new(path.to_str().unwrap(), &meta);
      let len = meta.len();
      // Reuse the prior state only when it is resumable, or a stale prefix gets counted.
      let state = match prior {
         Some(c) if resumable(&c, &ident, len, &mut file) => c,
         _ => TailCache::default(),
      };
      advance(&mut file, state, &ident, len).unwrap()
   }

   fn set_mtime(path: &Path, secs: u64) {
      let file = File::options().write(true).open(path).unwrap();
      let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
      file
         .set_times(std::fs::FileTimes::new().set_modified(at))
         .unwrap();
   }

   /// Reference result from the incremental path, to compare against `scan`.
   fn folded(text: &str) -> Option<Tail> {
      let mut state = TailCache::default();
      for line in text.lines() {
         apply(&mut state, format!("{line}\n").as_bytes());
      }
      state.tail()
   }

   fn shape(tail: Option<Tail>) -> Option<(Option<i64>, Option<i64>)> {
      match tail {
         Some(Tail::Working) => Some((None, None)),
         Some(Tail::Idle(at, ttl)) => Some((Some(at), ttl)),
         None => None,
      }
   }

   #[test]
   fn counts_each_message_once_and_resumes() {
      let path =
         std::env::temp_dir().join(format!("kk-statusline-transcript-{}", std::process::id()));
      std::fs::write(&path, format!("{0}\n{0}\n{1}", row("a"), row("b"))).unwrap();
      let mut totals = Totals::default();
      consume(&mut totals, &path).unwrap();
      assert_eq!((totals.input, totals.output), (10, 3));
      std::fs::write(&path, format!("{0}\n{0}\n{1}\n", row("a"), row("b"))).unwrap();
      consume(&mut totals, &path).unwrap();
      assert_eq!((totals.input, totals.output), (20, 6));
      std::fs::remove_file(path).unwrap();
   }

   #[test]
   fn reads_ttl_from_the_latest_write() {
      let row = |at: &str, cache: &str| {
         format!(
            r#"{{"type":"assistant","timestamp":"2026-12-04T{at}Z","message":{{"usage":{{"cache_read_input_tokens":10,{cache}}}}}}}"#
         )
      };
      let write =
         r#""cache_creation_input_tokens":5,"cache_creation":{"ephemeral_1h_input_tokens":5}"#;
      let read_only = r#""cache_creation_input_tokens":0"#;
      let text = [row("00:00:00", write), row("00:10:00", read_only)].join("\n");
      let Some(Tail::Idle(at, ttl)) = scan(&text) else {
         panic!("not idle");
      };
      assert_eq!(
         (Some(at), ttl),
         (parse_timestamp("2026-12-04T00:10:00Z"), Some(3600))
      );
   }

   #[test]
   fn forward_state_matches_the_backward_scan() {
      let assistant = |at: &str| {
         format!(
            r#"{{"type":"assistant","timestamp":"2026-12-04T{at}Z","message":{{"usage":{{"cache_read_input_tokens":10,"cache_creation_input_tokens":0}}}}}}"#
         )
      };
      let user = |text: &str| format!(r#"{{"type":"user","message":{{"content":"{text}"}}}}"#);
      let system = r#"{"type":"system","content":"x"}"#;
      let cases = [
         vec![assistant("00:10:00"), user("hello")],
         vec![assistant("00:10:00"), user("<command-name>/x")],
         vec![user("hi"), assistant("00:10:00")],
         vec![assistant("00:10:00"), system.to_string()],
         vec![user("hi"), assistant("00:10:00"), user("again")],
         vec![system.to_string()],
      ];
      for lines in cases {
         let text = lines.join("\n");
         assert_eq!(shape(scan(&text)), shape(folded(&text)), "{text}");
      }
   }

   #[test]
   fn counts_a_repeated_id_once_across_the_session() {
      let mut totals = Totals::default();
      let path = std::env::temp_dir().join(format!("kk-statusline-seen-{}", std::process::id()));
      let mut text: Vec<String> = (0..257).map(|i| row(&i.to_string())).collect();
      text.push(row("0"));
      std::fs::write(&path, text.join("\n") + "\n").unwrap();
      consume(&mut totals, &path).unwrap();
      std::fs::remove_file(path).unwrap();
      assert_eq!(totals.input, 257 * 10);
   }

   #[test]
   fn ignores_a_cache_written_before_the_seen_format() {
      let legacy = serde_json::json!({
         "path": "/t.jsonl", "offset": 100, "input": 257, "output": 0, "recent": ["x"]
      });
      let totals: Totals = serde_json::from_value(legacy).unwrap();
      assert_ne!(totals.format, FORMAT);
   }

   #[test]
   fn keeps_looking_for_the_ttl_beyond_the_first_window() {
      let path = std::env::temp_dir().join(format!("kk-statusline-tail-{}", std::process::id()));
      let write =
         r#""cache_creation_input_tokens":5,"cache_creation":{"ephemeral_1h_input_tokens":5}"#;
      let read_only = r#""cache_creation_input_tokens":0"#;
      let row = |at: &str, cache: &str| {
         format!(
            r#"{{"type":"assistant","timestamp":"2026-12-04T{at}Z","message":{{"usage":{{"cache_read_input_tokens":10,{cache}}}}}}}"#
         )
      };
      let filler = format!(r#"{{"type":"system","content":"{}"}}"#, "x".repeat(40_000));
      let text = [row("00:00:00", write), filler, row("00:10:00", read_only)].join("\n") + "\n";
      std::fs::write(&path, text).unwrap();
      let found = state_of(&path, None).tail();
      std::fs::remove_file(path).unwrap();
      let Some(Tail::Idle(at, ttl)) = found else {
         panic!("not idle");
      };
      assert_eq!(
         (Some(at), ttl),
         (parse_timestamp("2026-12-04T00:10:00Z"), Some(3600))
      );
   }

   #[test]
   fn a_same_size_rewrite_is_not_served_from_the_old_state() {
      let path = std::env::temp_dir().join(format!("kk-statusline-rewrite-{}", std::process::id()));
      let row = |at: &str| {
         format!(
            r#"{{"type":"assistant","timestamp":"2026-12-04T{at}Z","message":{{"usage":{{"cache_read_input_tokens":10,"cache_creation_input_tokens":0}}}}}}"#
         )
      };
      std::fs::write(&path, row("00:10:00") + "\n").unwrap();
      set_mtime(&path, 1_000_000_000);
      let before = state_of(&path, None);
      std::fs::write(&path, row("00:20:00") + "\n").unwrap();
      set_mtime(&path, 2_000_000_000);
      let after = state_of(&path, Some(before));
      std::fs::remove_file(path).unwrap();
      assert_eq!(after.at, parse_timestamp("2026-12-04T00:20:00Z"));
   }

   #[test]
   fn an_append_only_reads_the_new_part_for_the_ttl() {
      let path = std::env::temp_dir().join(format!("kk-statusline-append-{}", std::process::id()));
      let read_only = r#"{"type":"assistant","timestamp":"2026-12-04T00:10:00Z","message":{"usage":{"cache_read_input_tokens":10,"cache_creation_input_tokens":0}}}"#;
      let write = r#"{"type":"assistant","timestamp":"2026-12-04T00:20:00Z","message":{"usage":{"cache_read_input_tokens":0,"cache_creation_input_tokens":5,"cache_creation":{"ephemeral_1h_input_tokens":5}}}}"#;
      std::fs::write(&path, format!("{read_only}\n")).unwrap();
      let before = state_of(&path, None);
      assert_eq!(before.latest_ttl, None);
      let mut text = std::fs::read_to_string(&path).unwrap();
      text.push_str(write);
      text.push('\n');
      std::fs::write(&path, text).unwrap();
      let after = state_of(&path, Some(before));
      std::fs::remove_file(path).unwrap();
      assert_eq!(
         shape(after.tail()),
         Some((parse_timestamp("2026-12-04T00:20:00Z"), Some(3600)))
      );
   }

   #[test]
   fn a_partial_last_line_waits_for_its_newline() {
      let path = std::env::temp_dir().join(format!("kk-statusline-partial-{}", std::process::id()));
      let first = r#"{"type":"assistant","timestamp":"2026-12-04T00:10:00Z","message":{"usage":{"cache_read_input_tokens":10}}}"#;
      let second = r#"{"type":"user","message":{"content":"hello"}}"#;
      std::fs::write(&path, format!("{first}\n{}", &second[..10])).unwrap();
      let partial = state_of(&path, None);
      assert_eq!(partial.scanned, first.len() as u64 + 1);
      std::fs::write(&path, format!("{first}\n{second}\n")).unwrap();
      let done = state_of(&path, Some(partial));
      std::fs::remove_file(path).unwrap();
      assert!(matches!(done.tail(), Some(Tail::Working)));
   }

   #[test]
   fn an_append_updates_the_identity_it_resumes_from() {
      let path = std::env::temp_dir().join(format!("kk-statusline-ident-{}", std::process::id()));
      let read_only = r#"{"type":"assistant","timestamp":"2026-12-04T00:10:00Z","message":{"usage":{"cache_read_input_tokens":10}}}"#;
      std::fs::write(&path, format!("{read_only}\n")).unwrap();
      set_mtime(&path, 1_000_000_000);
      let before = state_of(&path, None);
      let mut text = std::fs::read_to_string(&path).unwrap();
      text.push_str(read_only);
      text.push('\n');
      std::fs::write(&path, text).unwrap();
      set_mtime(&path, 2_000_000_000);
      let after = state_of(&path, Some(before));
      let meta = std::fs::metadata(&path).unwrap();
      std::fs::remove_file(path.clone()).unwrap();
      assert_eq!(after.ident, Ident::new(path.to_str().unwrap(), &meta));
   }

   #[test]
   fn a_rewrite_that_grows_past_the_old_length_is_not_resumed() {
      let path = std::env::temp_dir().join(format!("kk-statusline-grow-{}", std::process::id()));
      let old = r#"{"type":"assistant","timestamp":"2026-12-04T00:10:00Z","message":{"usage":{"cache_read_input_tokens":10,"cache_creation_input_tokens":0}}}"#;
      std::fs::write(&path, format!("{old}\n")).unwrap();
      set_mtime(&path, 1_000_000_000);
      let before = state_of(&path, None);
      let write = r#"{"type":"assistant","timestamp":"2026-12-04T00:30:00Z","message":{"usage":{"cache_read_input_tokens":0,"cache_creation_input_tokens":5,"cache_creation":{"ephemeral_1h_input_tokens":5}}}}"#;
      let newer = r#"{"type":"assistant","timestamp":"2026-12-04T00:40:00Z","message":{"usage":{"cache_read_input_tokens":10,"cache_creation_input_tokens":0}}}"#;
      std::fs::write(&path, format!("{write}\n{newer}\n")).unwrap();
      set_mtime(&path, 2_000_000_000);
      let after = state_of(&path, Some(before));
      std::fs::remove_file(path).unwrap();
      assert_eq!(
         shape(after.tail()),
         Some((parse_timestamp("2026-12-04T00:40:00Z"), Some(3600)))
      );
   }

   #[test]
   fn totals_are_reused_only_for_the_same_content() {
      let path = std::env::temp_dir().join(format!("kk-statusline-totals-{}", std::process::id()));
      std::fs::write(&path, format!("{}\n", row("a"))).unwrap();
      let meta = std::fs::metadata(&path).unwrap();
      let mut totals = Totals::fresh(Ident::new(path.to_str().unwrap(), &meta));
      consume(&mut totals, &path).unwrap();
      stamp(&mut totals, path.to_str().unwrap()).unwrap();
      let check = |totals: &Totals| {
         let mut file = File::open(&path).unwrap();
         let meta = file.metadata().unwrap();
         let ident = Ident::new(path.to_str().unwrap(), &meta);
         reusable(totals, &mut file, &ident, meta.len())
      };
      assert!(check(&totals));
      std::fs::write(&path, format!("{}\n", row("z"))).unwrap();
      set_mtime(&path, 2_000_000_000);
      let replaced = check(&totals);
      std::fs::remove_file(path).unwrap();
      assert!(!replaced);
   }

   #[test]
   fn parses_timestamps() {
      assert_eq!(
         parse_timestamp("2026-12-04T00:00:01.123Z"),
         Some(1_796_342_401)
      );
   }
}
