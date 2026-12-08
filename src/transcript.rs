//! transcript から in / out のセッション累計を差分で数える。

use crate::cache;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::Path;

/// 同じ message ID の行は近くに並ぶので、直近の分だけ覚えれば足りる。
const REMEMBERED_IDS: usize = 256;

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Totals {
   path: String,
   offset: u64,
   pub input: u64,
   pub output: u64,
   recent: Vec<String>,
}

pub enum Tokens {
   Total(u64, u64),
   /// 初回の全体読み込みを裏で実行中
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
      // 書きかけの行は次回読む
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
      if let Some(id) = message["id"].as_str() {
         if totals.recent.iter().any(|seen| seen == id) {
            continue;
         }
         totals.recent.push(id.to_string());
         if totals.recent.len() > REMEMBERED_IDS {
            totals.recent.remove(0);
         }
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
   match totals.filter(|t| t.path == path && t.offset <= meta.len()) {
      Some(mut totals) => {
         let before = totals.offset;
         if meta.len() > before {
            if consume(&mut totals, Path::new(path)).is_err() {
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
   let mut totals = Totals {
      path: path.to_string(),
      ..Totals::default()
   };
   consume(&mut totals, Path::new(path)).is_ok()
      && serde_json::to_value(totals).is_ok_and(|v| cache::write(key, &v).is_ok())
}

/// transcript の末尾が応答待ちかどうか (`prompt_cache` がないときの代替)。
pub enum Tail {
   Working,
   /// 最後にキャッシュを読み書きした応答の時刻と、直近の書き込みの TTL (秒)
   Idle(i64, Option<i64>),
}

pub fn tail(path: &str) -> Option<Tail> {
   use std::io::Read;
   let mut file = File::open(path).ok()?;
   let len = file.metadata().ok()?.len();
   let mut size: u64 = 32 * 1024;
   loop {
      let start = len.saturating_sub(size);
      file.seek(SeekFrom::Start(start)).ok()?;
      let mut buf = Vec::new();
      (&mut file).take(len - start).read_to_end(&mut buf).ok()?;
      if let Some(tail) = scan(&String::from_utf8_lossy(&buf)) {
         return Some(tail);
      }
      // 描画を遅くしないよう読む量に上限を置く
      if start == 0 || size >= 4 << 20 {
         return None;
      }
      size *= 4;
   }
}

/// 応答の usage から、書き込んだキャッシュの TTL を読む。読むだけの応答にはない。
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
            // 時刻が決まった後は、TTL が分かる書き込みまでさかのぼる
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
            let content = &row["message"]["content"];
            let first = content
               .as_str()
               .or_else(|| content[0]["text"].as_str())
               .unwrap_or("");
            let local = [
               "[Request interrupted by user",
               "<command-name>",
               "<local-command-",
            ]
            .iter()
            .any(|p| first.trim_start().starts_with(p));
            if local {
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

/// `YYYY-MM-DDTHH:MM:SS(.fff)Z` を UNIX 秒にする。
fn parse_timestamp(s: &str) -> Option<i64> {
   let num = |from: usize, to: usize| s.get(from..to)?.parse::<i64>().ok();
   if !s.ends_with('Z') {
      return None;
   }
   let (y, m, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
   // days_from_civil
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
   fn parses_timestamps() {
      assert_eq!(
         parse_timestamp("2026-12-04T00:00:01.123Z"),
         Some(1_796_342_401)
      );
   }
}
