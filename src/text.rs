//! Every width decision goes through here, so columns stay consistent across items.

use crate::config::Config;
use unicode_width::UnicodeWidthChar;

fn is_private_use(c: char) -> bool {
   matches!(c as u32, 0xE000..=0xF8FF | 0xF0000..=0x10FFFD)
}

fn char_width(c: char, nerd: usize) -> usize {
   if is_private_use(c) {
      nerd
   } else {
      c.width().unwrap_or(0)
   }
}

/// Escapes take no columns, so widths must be measured on the visible text only.
pub fn width(s: &str, nerd: usize) -> usize {
   let mut chars = s.chars().peekable();
   let mut total = 0;
   while let Some(c) = chars.next() {
      if c != '\x1b' {
         total += char_width(c, nerd);
         continue;
      }
      match chars.next() {
         Some('[') => {
            for c in chars.by_ref() {
               if ('@'..='~').contains(&c) {
                  break;
               }
            }
         }
         Some(']') => {
            while let Some(c) = chars.next() {
               if c == '\x07' || (c == '\x1b' && chars.next() == Some('\\')) {
                  break;
               }
            }
         }
         _ => {}
      }
   }
   total
}

/// Untrusted text (session names, command output) could move the cursor or flip bidi order.
pub fn clean(s: &str) -> String {
   s.chars()
      .filter(|c| {
         !c.is_control() && !matches!(*c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
      })
      .collect()
}

/// Counts columns, not bytes or chars: CJK and Nerd Font glyphs take more than one.
pub fn truncate(s: &str, max: usize, ellipsis: &str, nerd: usize) -> String {
   if width(s, nerd) <= max {
      return s.to_string();
   }
   let room = max.saturating_sub(width(ellipsis, nerd));
   let mut out = String::new();
   let mut used = 0;
   for c in s.chars() {
      used += char_width(c, nerd);
      if used > room {
         break;
      }
      out.push(c);
   }
   if max > 0 {
      out.push_str(ellipsis);
   }
   out
}

fn sgr(config: &Config, name: &str) -> String {
   const NAMES: [&str; 8] = [
      "black", "red", "green", "yellow", "blue", "magenta", "cyan", "white",
   ];
   let value = config.colors.get(name);
   if let Some(n) = value.and_then(toml::Value::as_integer) {
      return if (0..=255).contains(&n) {
         format!("38;5;{n}")
      } else {
         String::new()
      };
   }
   let text = value.and_then(toml::Value::as_str).unwrap_or(name);
   if let Some(hex) = text.strip_prefix('#') {
      return match u32::from_str_radix(hex, 16) {
         Ok(v) if hex.len() == 6 => format!("38;2;{};{};{}", v >> 16, (v >> 8) & 255, v & 255),
         _ => String::new(),
      };
   }
   let (base, bare) = match text.strip_prefix("bright_") {
      Some(rest) => (90, rest),
      None => (30, text),
   };
   NAMES
      .iter()
      .position(|n| *n == bare)
      .map_or(String::new(), |i| (base + i).to_string())
}

pub fn paint(config: &Config, color: &str, text: &str) -> String {
   let code = sgr(config, color);
   if code.is_empty() || text.is_empty() {
      text.to_string()
   } else {
      format!("\x1b[{code}m{text}\x1b[39m")
   }
}

pub fn link(url: &str, text: &str) -> String {
   let url = clean(url);
   if url.starts_with("https://") || url.starts_with("http://") {
      format!("\x1b]8;;{url}\x1b\\{text}\x1b]8;;\x1b\\")
   } else {
      text.to_string()
   }
}

pub fn tokens(count: u64, decimals: usize) -> String {
   let n = count as f64;
   if n >= 1_000_000.0 - 500.0 / 10f64.powi(decimals as i32) {
      format!("{:.1}M", n / 1_000_000.0)
   } else if count >= 1000 {
      format!("{:.decimals$}k", n / 1000.0)
   } else {
      count.to_string()
   }
}

/// Compact form, so reset times fit in a narrow row.
pub fn duration(seconds: i64) -> String {
   let s = seconds.max(0);
   let (d, h, m) = (s / 86400, s % 86400 / 3600, s % 3600 / 60);
   let out: String = [(d, 'd'), (h, 'h'), (m, 'm')]
      .iter()
      .filter(|(v, _)| *v > 0)
      .map(|(v, u)| format!("{v}{u}"))
      .collect();
   if out.is_empty() { "0m".into() } else { out }
}

/// Seconds are shown because the last minute before a cache expires is what matters.
pub fn countdown(seconds: i64) -> String {
   let (h, m, s) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
   if h > 0 {
      format!("{h}hr {m}m {s}s")
   } else if m > 0 {
      format!("{m}m {s}s")
   } else {
      format!("{s}s")
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn width_ignores_escapes() {
      let s = format!("\x1b[31m{}\x1b[39m", link("https://example.com", "日本a"));
      assert_eq!(width(&s, 1), 5);
      assert_eq!(width("󰈸", 2), 2);
   }

   #[test]
   fn truncates_by_columns() {
      assert_eq!(truncate("日本語テキスト", 6, "…", 1), "日本…");
      assert_eq!(truncate("abc", 3, "…", 1), "abc");
   }

   #[test]
   fn formats_numbers() {
      assert_eq!(tokens(999, 1), "999");
      assert_eq!(tokens(999_950, 1), "1.0M");
      assert_eq!(tokens(50_000, 0), "50k");
      assert_eq!(duration(2 * 86400 + 60), "2d1m");
      assert_eq!(duration(30), "0m");
      assert_eq!(countdown(61), "1m 1s");
   }
}
