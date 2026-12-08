//! Compares plain text, so any layout change shows up as a readable diff.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const NOW: &str = "1796342400";

fn root() -> &'static Path {
   Path::new(env!("CARGO_MANIFEST_DIR"))
}

struct Case {
   dir: PathBuf,
   input: String,
   columns: usize,
}

impl Case {
   fn new(name: &str, json: &str, scenario: &str, columns: usize) -> Case {
      let dir =
         std::env::temp_dir().join(format!("kk-statusline-test-{}-{name}", std::process::id()));
      let _ = fs::remove_dir_all(&dir);
      fs::create_dir_all(dir.join("work")).unwrap();
      let out = Command::new(root().join("scripts/scenario.sh"))
         .arg(scenario)
         .arg(dir.join("work"))
         .output()
         .unwrap();
      assert!(
         out.status.success(),
         "{}",
         String::from_utf8_lossy(&out.stderr)
      );
      let cwd = String::from_utf8(out.stdout)
         .unwrap()
         .lines()
         .last()
         .unwrap()
         .to_string();
      // Use the real transcript so the first read is covered, not only a resume.
      let transcript = root().join("tests/fixtures/transcript.jsonl");
      let input = fs::read_to_string(root().join(format!("tests/fixtures/{json}.json")))
         .unwrap()
         .replace("__CWD__", &cwd)
         .replace("__TRANSCRIPT__", transcript.to_str().unwrap());
      Case {
         dir,
         input,
         columns,
      }
   }

   fn config(&self, text: &str) {
      let path = self.dir.join("config/kk-statusline");
      fs::create_dir_all(&path).unwrap();
      fs::write(path.join("config.toml"), text).unwrap();
   }

   fn run(&self) -> (String, String) {
      let path = format!(
         "{}:{}",
         root().join("tests/fixtures").display(),
         std::env::var("PATH").unwrap()
      );
      let mut child = Command::new(env!("CARGO_BIN_EXE_kk-statusline"))
         .env("PATH", path)
         .env("COLUMNS", self.columns.to_string())
         .env("KK_STATUSLINE_NOW", NOW)
         .env("XDG_CACHE_HOME", self.dir.join("cache"))
         .env("XDG_CONFIG_HOME", self.dir.join("config"))
         .env("GIT_CONFIG_GLOBAL", "/dev/null")
         .env("GIT_CONFIG_SYSTEM", "/dev/null")
         .stdin(Stdio::piped())
         .stdout(Stdio::piped())
         .stderr(Stdio::piped())
         .spawn()
         .unwrap();
      child
         .stdin
         .take()
         .unwrap()
         .write_all(self.input.as_bytes())
         .unwrap();
      let out = child.wait_with_output().unwrap();
      assert!(out.status.success());
      (
         String::from_utf8(out.stdout).unwrap(),
         String::from_utf8(out.stderr).unwrap(),
      )
   }

   /// Refreshes outlive the render, so wait for their locks before reading results.
   fn settle(&self) {
      let cache = self.dir.join("cache/kk-statusline");
      let deadline = Instant::now() + Duration::from_secs(20);
      while fs::read_dir(&cache).is_ok_and(|d| {
         d.flatten()
            .any(|e| e.path().extension().is_some_and(|x| x == "lock"))
      }) {
         assert!(Instant::now() < deadline, "refresh did not finish");
         std::thread::sleep(Duration::from_millis(10));
      }
   }

   /// The first render only starts the refresh; the second one shows its result.
   fn warm(&self) -> String {
      self.run();
      self.settle();
      self.run().0
   }
}

impl Drop for Case {
   fn drop(&mut self) {
      self.settle();
      let _ = fs::remove_dir_all(&self.dir);
   }
}

/// Escapes and OSC 8 links would make the snapshots unreadable.
fn plain(s: &str) -> String {
   let mut out = String::new();
   let mut chars = s.chars().peekable();
   while let Some(c) = chars.next() {
      match c {
         '\x1b' => match chars.next() {
            Some('[') => {
               chars.by_ref().find(|c| ('@'..='~').contains(c));
            }
            Some(']') => {
               chars.by_ref().find(|c| *c == '\\');
            }
            _ => {}
         },
         '\u{a0}' => out.push(' '),
         c => out.push(c),
      }
   }
   out
}

fn check(name: &str, actual: &str) {
   let path = root().join(format!("tests/snapshots/{name}.txt"));
   if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
      fs::write(&path, actual).unwrap();
   }
   let expected = fs::read_to_string(&path).unwrap_or_default();
   assert_eq!(actual, expected, "snapshot {name}");
}

macro_rules! snapshot {
   ($test:ident, $json:literal, $scenario:literal, $columns:literal) => {
      #[test]
      fn $test() {
         let case = Case::new(stringify!($test), $json, $scenario, $columns);
         check(stringify!($test), &plain(&case.warm()));
      }
   };
}

snapshot!(full, "full", "dirty", 160);
snapshot!(first_response, "first", "dirty", 160);
snapshot!(after_compact, "compact", "dirty", 160);
snapshot!(no_rate_limits, "no_limits", "dirty", 160);
snapshot!(outside_git, "full", "nongit", 160);
snapshot!(linked_worktree, "full", "worktree", 160);
snapshot!(detached, "full", "detached", 160);
snapshot!(rebasing, "full", "rebase", 160);
snapshot!(merging, "full", "merge", 160);
snapshot!(unborn, "full", "unborn", 160);
snapshot!(conflict, "full", "conflict", 160);
snapshot!(wide_characters, "full", "wide", 160);
snapshot!(columns_120, "full", "wide", 120);
snapshot!(columns_80, "full", "dirty", 80);
snapshot!(columns_50, "full", "dirty", 50);

#[test]
fn no_line_exceeds_the_available_width() {
   use unicode_width::UnicodeWidthStr;
   let mut case = Case::new("width", "full", "wide", 160);
   case.warm();
   for columns in 10..200 {
      case.columns = columns;
      for line in plain(&case.run().0).lines() {
         // Nerd Font glyphs live in the private use area and are one column wide.
         assert!(line.width() <= columns - 4, "{columns}: {line}");
      }
   }
}

#[test]
fn cold_cache_omits_slow_items_without_failing() {
   let case = Case::new("cold", "full", "dirty", 160);
   case.config("[git]\nwait_ms = 0\n");
   let out = plain(&case.run().0);
   assert!(
      out.contains("PR #1234")
         && !out.contains("feat:")
         && !out.contains('⎇')
         && out.contains("in 0 out 0")
   );
}

#[test]
fn cold_cache_waits_for_git() {
   let case = Case::new("cold-git", "full", "dirty", 160);
   let out = plain(&case.run().0);
   assert!(out.contains('⎇') && !out.contains("feat:"), "{out}");
}

#[test]
fn broken_input_and_config_still_print_something() {
   let mut case = Case::new("broken", "full", "nongit", 120);
   case.config("padding = \"x\"");
   let (out, err) = case.run();
   assert!(plain(&out).contains("Opus 5.5") && err.contains("config"));
   for input in [
      "",
      "not json",
      "[1]",
      r#"{"model":3,"rate_limits":null,"context_window":{"context_window_size":0}}"#,
   ] {
      case.input = input.into();
      assert!(!case.run().0.is_empty());
   }
}

#[test]
fn custom_commands_run_in_the_background_and_time_out() {
   let case = Case::new("command", "full", "nongit", 160);
   case.config(concat!(
      "lines = [{ left = [[\"cmd.echo\", \"cmd.slow\"]] }]\n",
      "[commands.echo]\ncommand = \"grep -o fixture | head -n1; echo second\"\n",
      "[commands.slow]\ncommand = \"sleep 30; echo late\"\ntimeout = 1\n",
   ));
   let started = Instant::now();
   assert_eq!(plain(&case.warm()), "fixture\n");
   assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn breakpoints_move_and_hide_items() {
   let mut case = Case::new("breakpoints", "full", "nongit", 80);
   case.config(
      "[items.effort]\nat.md.show = false\n[items.model]\nat.lg.line = 2\nat.lg.side = \"right\"\n",
   );
   let narrow = plain(&case.run().0);
   assert!(narrow.lines().next().unwrap().contains("high"));
   case.columns = 160;
   let wide = plain(&case.run().0);
   assert!(!wide.contains("high"));
   assert!(
      wide
         .lines()
         .find(|l| l.contains("ctx"))
         .unwrap()
         .ends_with("Opus 5.5")
   );
}

/// Before the first response there is no context size, so 0 would be a lie. Show `??`.
#[test]
fn unknown_context_shows_question_marks() {
   for fixture in ["first", "compact"] {
      let mut case = Case::new(&format!("unknown-{fixture}"), fixture, "nongit", 160);
      let wide = plain(&case.run().0);
      assert!(wide.contains("??/200k"), "{wide}");
      assert!(!wide.contains("(0%)"), "{wide}");
      case.columns = 50;
      let narrow = plain(&case.run().0);
      assert!(narrow.contains("??") && !narrow.contains("??/"), "{narrow}");
   }
}

/// A blank of the same width keeps the columns aligned after the reset time passes.
#[test]
fn expired_usage_window_keeps_columns_aligned() {
   let mut case = Case::new("expired", "full", "nongit", 160);
   case.input = case.input.replace("1796351400", "1796342000");
   let out = plain(&case.run().0);
   let find = |label: &str| out.lines().find(|l| l.contains(label)).unwrap();
   let (five, seven) = (find("5h "), find("7d "));
   assert!(five.contains("23.5%") && !five.contains('↺'), "{out}");
   assert_eq!(
      five.chars().count() - five.split("5h ").next().unwrap().chars().count(),
      seven.chars().count() - seven.split("7d ").next().unwrap().chars().count(),
      "{out}"
   );
}
