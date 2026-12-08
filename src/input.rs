//! The payload shape changes across Claude Code versions, so every field is optional.

use serde_json::Value;

pub struct Input {
   raw: Vec<u8>,
   json: Value,
}

impl Input {
   pub fn new(raw: Vec<u8>) -> Self {
      let json = serde_json::from_slice(&raw).unwrap_or_else(|e| {
         eprintln!("kk-statusline: stdin: {e}");
         Value::Null
      });
      Input { raw, json }
   }

   pub fn raw(&self) -> &[u8] {
      &self.raw
   }

   pub fn value(&self, pointer: &str) -> Option<&Value> {
      self.json.pointer(pointer).filter(|v| !v.is_null())
   }

   pub fn str(&self, pointer: &str) -> Option<&str> {
      self.value(pointer)?.as_str().filter(|s| !s.is_empty())
   }

   pub fn u64(&self, pointer: &str) -> Option<u64> {
      self.value(pointer)?.as_u64()
   }

   pub fn f64(&self, pointer: &str) -> Option<f64> {
      self.value(pointer)?.as_f64().filter(|f| f.is_finite())
   }

   pub fn dir(&self) -> Option<&str> {
      self
         .str("/workspace/current_dir")
         .or_else(|| self.str("/cwd"))
   }
}
