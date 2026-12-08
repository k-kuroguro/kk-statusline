//! Renders must stay fast, so every slow value is read from a cache file and refreshed elsewhere.

use serde_json::Value;
use std::fs;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

/// Tests pin the clock through `KK_STATUSLINE_NOW`, so TTL and age checks are deterministic.
pub fn now() -> i64 {
   std::env::var("KK_STATUSLINE_NOW")
      .ok()
      .and_then(|v| v.parse().ok())
      .unwrap_or_else(|| {
         SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64)
      })
}

pub fn dir() -> Option<PathBuf> {
   let base = std::env::var_os("XDG_CACHE_HOME")
      .filter(|v| !v.is_empty())
      .map(PathBuf::from)
      .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
   let dir = base.join("kk-statusline");
   use std::os::unix::fs::DirBuilderExt;
   fs::DirBuilder::new()
      .recursive(true)
      .mode(0o700)
      .create(&dir)
      .ok()?;
   Some(dir)
}

/// FNV-1a is small and needs no dependency. The hash only has to be stable across runs.
pub fn key(kind: &str, parts: &[&str]) -> String {
   let mut hash: u64 = 0xcbf29ce484222325;
   for part in parts {
      for b in part.bytes().chain([0]) {
         hash = (hash ^ u64::from(b)).wrapping_mul(0x100000001b3);
      }
   }
   format!("{kind}-{hash:016x}")
}

pub fn read(key: &str) -> Option<Value> {
   serde_json::from_slice(&fs::read(dir()?.join(format!("{key}.json"))).ok()?).ok()
}

/// A reader must never see a half-written file, so write a temp file and rename it into place.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
   let tmp = path.with_extension(format!("tmp{}", std::process::id()));
   fs::File::create(&tmp)?.write_all(bytes)?;
   fs::rename(&tmp, path)
}

pub fn write(key: &str, value: &Value) -> std::io::Result<()> {
   let dir = dir().ok_or(std::io::ErrorKind::NotFound)?;
   write_atomic(
      &dir.join(format!("{key}.json")),
      value.to_string().as_bytes(),
   )
}

fn age(path: &Path) -> Option<u64> {
   let modified = fs::metadata(path).ok()?.modified().ok()?;
   Some(
      SystemTime::now()
         .duration_since(modified)
         .map_or(0, |d| d.as_secs()),
   )
}

/// Age is taken from mtime because reads don't update it, so it is the only "last used" signal.
pub fn clean(max_age_days: Option<u64>) -> std::io::Result<usize> {
   let Some(dir) = dir() else { return Ok(0) };
   let limit = max_age_days.map(|d| d.saturating_mul(86_400));
   let mut removed = 0;
   for entry in fs::read_dir(&dir)? {
      let path = entry?.path();
      if !path.is_file() {
         continue;
      }
      if let Some(limit) = limit
         && !age(&path).is_some_and(|a| a >= limit)
      {
         continue;
      }
      if fs::remove_file(&path).is_ok() {
         removed += 1;
      }
   }
   Ok(removed)
}

/// A fresh lock or fail marker means a refresh is running or just failed, so don't start another.
pub fn busy(key: &str, retry: u64, expiry: u64) -> bool {
   let Some(dir) = dir() else { return false };
   let recent = |ext, limit| age(&dir.join(format!("{key}.{ext}"))).is_some_and(|a| a < limit);
   recent("lock", expiry) || recent("fail", retry)
}

/// The lock file is the claim, so concurrent renders start only one refresh.
/// The payload goes through a file because the detached child can't read our stdin.
pub fn spawn(key: &str, retry: u64, expiry: u64, args: &[&str], payload: Option<&[u8]>) {
   let Some(dir) = dir() else { return };
   if age(&dir.join(format!("{key}.fail"))).is_some_and(|a| a < retry) {
      return;
   }
   let lock = dir.join(format!("{key}.lock"));
   if age(&lock).is_some_and(|a| a >= expiry) {
      let _ = fs::remove_file(&lock);
   }
   if fs::OpenOptions::new()
      .write(true)
      .create_new(true)
      .open(&lock)
      .is_err()
   {
      return;
   }
   let started = (|| {
      let input = match payload {
         Some(bytes) => {
            let path = dir.join(format!("{key}.in"));
            write_atomic(&path, bytes)?;
            Stdio::from(fs::File::open(path)?)
         }
         None => Stdio::null(),
      };
      let mut command = Command::new(std::env::current_exe()?);
      command
         .arg("refresh")
         .arg(key)
         .args(args)
         .stdin(input)
         .stdout(Stdio::null())
         .stderr(Stdio::null());
      // A render cancelled by the host must not take the refresh down with it.
      // SAFETY: setsid is async-signal-safe, so it is allowed between fork and exec.
      unsafe {
         command.pre_exec(|| {
            libc::setsid();
            Ok(())
         });
      }
      command.spawn().map(drop)
   })();
   if started.is_err() {
      let _ = fs::remove_file(lock);
   }
}

/// Runs even on failure, so the lock never outlives the refresh.
pub fn finish(key: &str, ok: bool) {
   let Some(dir) = dir() else { return };
   let fail = dir.join(format!("{key}.fail"));
   if ok {
      let _ = fs::remove_file(fail);
   } else {
      let _ = fs::write(fail, "");
   }
   let _ = fs::remove_file(dir.join(format!("{key}.in")));
   let _ = fs::remove_file(dir.join(format!("{key}.lock")));
}
