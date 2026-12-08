//! Children run in their own process group, since a shell can leave grandchildren behind.

use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const MAX_OUTPUT: u64 = 1 << 20;

fn kill_group(id: u32) {
   // SAFETY: the group was created by process_group(0) above, so it is our own child's.
   unsafe {
      libc::kill(-(id as i32), libc::SIGKILL);
   }
}

/// Only stdout on success. A timeout kills the whole group, not just the leader.
pub fn run(mut command: Command, input: &[u8], timeout: Duration) -> Option<String> {
   let mut child = command
      .process_group(0)
      .stdin(Stdio::piped())
      .stdout(Stdio::piped())
      .stderr(Stdio::null())
      .spawn()
      .ok()?;
   let mut stdin = child.stdin.take()?;
   let input = input.to_vec();
   thread::spawn(move || {
      let _ = stdin.write_all(&input);
   });
   let stdout = child.stdout.take()?;
   let reader = thread::spawn(move || {
      let mut out = Vec::new();
      let _ = stdout.take(MAX_OUTPUT).read_to_end(&mut out);
      out
   });
   let deadline = Instant::now() + timeout;
   let status = loop {
      match child.try_wait() {
         Ok(Some(status)) if reader.is_finished() => break Some(status),
         Ok(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(2)),
         _ => break None,
      }
   };
   // A leftover grandchild would keep the stdout pipe open and block the reader forever.
   kill_group(child.id());
   let _ = child.wait();
   let out = reader.join().ok()?;
   status?
      .success()
      .then(|| String::from_utf8_lossy(&out).into_owned())
}
