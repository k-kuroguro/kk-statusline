//! git can be slow on large repos, so renders read the cache and refresh in the background.
//! A cold cache is the only case that calls git inline, and only up to a deadline.

use crate::{cache, config::Config, run::run};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, UNIX_EPOCH};

/// A crashed refresh leaves its lock behind; expire it so the cache can recover.
const LOCK_EXPIRY: u64 = 60;

#[derive(Serialize, Deserialize, Default, Debug, PartialEq)]
#[serde(default)]
pub struct Status {
   /// None when HEAD is detached; the short sha is shown instead.
   pub branch: Option<String>,
   pub sha: Option<String>,
   pub ahead: u64,
   pub behind: u64,
   pub unmerged: u64,
   pub staged: u64,
   pub unstaged: u64,
   pub untracked: u64,
   pub stash: u64,
   pub insertions: u64,
   pub deletions: u64,
   pub linked_worktree: bool,
   git_dir: PathBuf,
   mtimes: [u128; 2],
   fetched_at: i64,
}

/// Walking up for `.git` avoids spawning git just to find the repo root.
pub fn root(dir: &Path) -> Option<&Path> {
   dir.ancestors().find(|d| d.join(".git").exists())
}

fn mtimes(git_dir: &Path) -> [u128; 2] {
   ["HEAD", "index"].map(|name| {
      std::fs::metadata(git_dir.join(name))
         .and_then(|m| m.modified())
         .ok()
         .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
         .map_or(0, |d| d.as_nanos())
   })
}

fn cache_key(root: &Path) -> String {
   cache::key("git", &[&root.to_string_lossy()])
}

/// Stale data is returned on purpose: an old value beats blocking the render.
pub fn load(config: &Config, dir: &Path) -> Option<Status> {
   let root = root(dir)?;
   let key = cache_key(root);
   let mut status: Option<Status> = cache::read(&key).and_then(|v| serde_json::from_value(v).ok());
   // A refresh is already running or just failed, so don't block the render on git again.
   if status.is_none() && !cache::busy(&key, config.git.retry, LOCK_EXPIRY) {
      // No lock here: a render cancelled mid-collect must not leave one behind.
      status = collect(
         root,
         Instant::now() + Duration::from_millis(config.git.wait_ms),
      );
      if let Some(s) = &status {
         store(&key, s);
      }
   }
   let stale = status.as_ref().is_none_or(|s| {
      cache::now() - s.fetched_at >= config.git.ttl as i64 || mtimes(&s.git_dir) != s.mtimes
   });
   if stale {
      cache::spawn(
         &key,
         config.git.retry,
         LOCK_EXPIRY,
         &["git", &root.to_string_lossy()],
         None,
      );
   }
   status
}

fn git(root: &Path, args: &[&str], deadline: Instant) -> Option<String> {
   let mut command = Command::new("git");
   command
      .arg("--no-optional-locks")
      .arg("-C")
      .arg(root)
      .args(args)
      // A parent git process may export these, which would point us at another repo.
      .env_remove("GIT_DIR")
      .env_remove("GIT_WORK_TREE")
      .env_remove("GIT_INDEX_FILE");
   let timeout = deadline.saturating_duration_since(Instant::now());
   if timeout.is_zero() {
      return None;
   }
   run(command, b"", timeout)
}

fn parse_status(text: &str, status: &mut Status) {
   let mut oid = None;
   for line in text.lines() {
      let mut words = line.split(' ');
      match words.next() {
         Some("#") => match words.next() {
            Some("branch.oid") => oid = words.next().filter(|o| *o != "(initial)"),
            Some("branch.head") => {
               status.branch = words
                  .next()
                  .filter(|h| *h != "(detached)")
                  .map(String::from);
            }
            Some("branch.ab") => {
               let mut count = || {
                  words
                     .next()
                     .and_then(|w| w.get(1..)?.parse().ok())
                     .unwrap_or(0)
               };
               status.ahead = count();
               status.behind = count();
            }
            _ => {}
         },
         Some("1" | "2") => {
            let mut xy = words.next().unwrap_or("..").chars();
            status.staged += u64::from(xy.next() != Some('.'));
            status.unstaged += u64::from(xy.next() != Some('.'));
         }
         Some("u") => status.unmerged += 1,
         Some("?") => status.untracked += 1,
         _ => {}
      }
   }
   status.sha = oid.map(|o| o.chars().take(7).collect());
}

fn parse_shortstat(text: &str, status: &mut Status) {
   for part in text.split(',') {
      let mut words = part.split_whitespace();
      let n = words.next().and_then(|w| w.parse().ok()).unwrap_or(0);
      match words.next() {
         Some(w) if w.starts_with("insertion") => status.insertions = n,
         Some(w) if w.starts_with("deletion") => status.deletions = n,
         _ => {}
      }
   }
}

fn collect(root: &Path, deadline: Instant) -> Option<Status> {
   let dirs = git(
      root,
      &[
         "rev-parse",
         "--path-format=absolute",
         "--git-dir",
         "--git-common-dir",
      ],
      deadline,
   )?;
   let mut dirs = dirs.lines();
   let git_dir = PathBuf::from(dirs.next()?);
   let common = PathBuf::from(dirs.next()?);
   // Read mtimes before git runs, so a change made during collection still looks stale next render.
   let mut status = Status {
      linked_worktree: git_dir != common,
      mtimes: mtimes(&git_dir),
      fetched_at: cache::now(),
      git_dir,
      ..Status::default()
   };
   parse_status(
      &git(root, &["status", "--porcelain=v2", "--branch"], deadline)?,
      &mut status,
   );
   // Repos without any stash fail this command; that means zero, not an error.
   status.stash = git(
      root,
      &["rev-list", "--walk-reflogs", "--count", "refs/stash", "--"],
      deadline,
   )
   .and_then(|s| s.trim().parse().ok())
   .unwrap_or(0);
   let base = if status.sha.is_some() {
      "HEAD".to_string()
   } else {
      git(root, &["hash-object", "-t", "tree", "/dev/null"], deadline)?
         .trim()
         .to_string()
   };
   parse_shortstat(
      &git(
         root,
         &["diff", "--no-ext-diff", "--shortstat", &base, "--"],
         deadline,
      )?,
      &mut status,
   );
   // The stash call ignores failure, so the deadline has to be checked here.
   (Instant::now() < deadline).then_some(status)
}

fn store(key: &str, status: &Status) -> bool {
   serde_json::to_value(status).is_ok_and(|v| cache::write(key, &v).is_ok())
}

pub fn refresh(key: &str, root: &Path) -> bool {
   collect(root, Instant::now() + Duration::from_secs(20)).is_some_and(|s| store(key, &s))
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn parses_porcelain_v2() {
      let mut s = Status::default();
      parse_status(
         "# branch.oid e053533aaaa\n# branch.head main\n# branch.ab +2 -3\n1 M. x\n1 .M y\n2 RM z\nu UU c\n? new\n",
         &mut s,
      );
      assert_eq!(
         (s.branch.as_deref(), s.sha.as_deref()),
         (Some("main"), Some("e053533"))
      );
      assert_eq!(
         (
            s.ahead,
            s.behind,
            s.staged,
            s.unstaged,
            s.unmerged,
            s.untracked
         ),
         (2, 3, 2, 2, 1, 1)
      );
   }

   #[test]
   fn parses_shortstat() {
      let mut s = Status::default();
      parse_shortstat(" 1 file changed, 5 insertions(+), 1 deletion(-)\n", &mut s);
      assert_eq!((s.insertions, s.deletions), (5, 1));
   }
}
