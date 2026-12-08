mod cache;
mod config;
mod external;
mod git;
mod input;
mod items;
mod layout;
mod run;
mod text;
mod transcript;

use std::io::{Read, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

fn read_stdin() -> Vec<u8> {
   let mut raw = Vec::new();
   let _ = std::io::stdin().take(8 << 20).read_to_end(&mut raw);
   raw
}

fn columns() -> usize {
   std::env::var("COLUMNS")
      .ok()
      .and_then(|v| v.parse().ok())
      .filter(|c| *c > 0)
      .unwrap_or(80)
}

fn render() {
   let input = input::Input::new(read_stdin());
   let config = config::Config::load();
   let context = items::Context::new(&config, &input);
   let mut lines = layout::render(&context, columns().min(1000));
   if lines.is_empty() {
      let available = columns().saturating_sub(4 + 2 * config.padding);
      lines.push(text::truncate("kk-statusline", available, "…", 1));
   }
   let mut out = std::io::stdout().lock();
   for line in lines {
      // Claude Code trims leading ASCII spaces, so use NBSP to keep indentation.
      let _ = writeln!(out, "\x1b[0m{}", line.replace(' ', "\u{a0}"));
   }
}

/// Started detached from render, so render never waits on a slow source.
fn refresh(args: &[String]) {
   let args: Vec<&str> = args.iter().map(String::as_str).collect();
   let Some((key, rest)) = args.split_first() else {
      return;
   };
   let ok = catch_unwind(AssertUnwindSafe(|| match rest {
      ["git", root] => git::refresh(key, Path::new(root)),
      ["pr", url] => external::refresh_pr(key, url),
      ["cmd", name, dir] => external::refresh_command(key, name, dir, &read_stdin()),
      ["tokens", path] => transcript::refresh(key, path),
      ["tail", path] => transcript::build(key, path),
      _ => false,
   }))
   .unwrap_or(false);
   cache::finish(key, ok);
}

fn main() {
   let args: Vec<String> = std::env::args().skip(1).collect();
   match args.first().map(String::as_str) {
      None => {
         // Always print something and exit 0, or Claude Code shows a blank status line.
         if catch_unwind(render).is_err() {
            println!("kk-statusline: internal error");
         }
      }
      Some("refresh") => refresh(&args[1..]),
      Some("clean") => clean(&args[1..]),
      Some("--version") => println!("kk-statusline {}", env!("CARGO_PKG_VERSION")),
      Some(_) => eprintln!("usage: kk-statusline [--version | clean [--days N]]"),
   }
}

/// Entries are rebuilt on demand, so deleting any of them is always safe.
fn clean(args: &[String]) {
   let args: Vec<&str> = args.iter().map(String::as_str).collect();
   let days = match args.as_slice() {
      [] => None,
      ["--days", n] => match n.parse::<u64>() {
         Ok(d) if d >= 1 => Some(d),
         _ => return eprintln!("usage: kk-statusline clean [--days N] (N must be 1 or more)"),
      },
      _ => return eprintln!("usage: kk-statusline clean [--days N]"),
   };
   match cache::clean(days) {
      Ok(n) => println!("removed {n} cache file(s)"),
      Err(e) => eprintln!("kk-statusline: clean failed: {e}"),
   }
}
