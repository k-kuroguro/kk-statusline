//! キャッシュの読み書き、ロック、裏の更新の起動。

use serde_json::Value;
use std::fs;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

/// 現在の UNIX 秒。テストは `KK_STATUSLINE_NOW` で固定する。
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

/// FNV-1a。キャッシュのファイル名に使う。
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

/// 同じディレクトリの一時ファイルに書いて rename する。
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

/// `key` の更新が実行中か、失敗した直後か。
pub fn busy(key: &str, retry: u64, expiry: u64) -> bool {
   let Some(dir) = dir() else { return false };
   let recent = |ext, limit| age(&dir.join(format!("{key}.{ext}"))).is_some_and(|a| a < limit);
   recent("lock", expiry) || recent("fail", retry)
}

/// `key` の更新を別セッションで始める。実行中か失敗直後なら何もしない。
/// `payload` は標準入力で渡したい内容で、一時ファイル経由で渡る。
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
      // 描画がキャンセルされても更新が続くように切り離す
      // SAFETY: setsid は async-signal-safe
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

/// 更新の終了を記録してロックを外す。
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
