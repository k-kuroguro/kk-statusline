//! Widths depend on the final text, so layout runs only after every item has its content.

use crate::config::{Config, Group, Item};
use crate::items::{Content, Context};
use crate::text::{self, paint};

struct Piece {
   item: Item,
   content: Content,
   /// The place is what keeps items in their configured order across moves.
   place: (usize, bool, usize),
}

struct GroupLabel {
   place: (usize, bool, usize),
   label: String,
}

/// A typo in `bar_max` must not allocate an absurdly long bar.
const MAX_BAR: usize = 200;

/// Keeps left and right text from touching when the row is full.
const GAP: usize = 2;

fn collect(context: &Context, columns: usize) -> (Vec<Piece>, Vec<GroupLabel>, usize) {
   let config = context.config;
   let mut pieces = Vec::new();
   let mut labels = Vec::new();
   let mut rows = config.lines.len();
   // A moved item gets its own group, so it doesn't merge into the target's existing one.
   let mut moved = 1000;
   for (row, line) in config.lines.iter().enumerate() {
      for (right, groups) in [(false, &line.left), (true, &line.right)] {
         for (index, group) in groups.iter().enumerate() {
            let names = match group {
               Group::Items(names) => names,
               Group::Labeled { label, items } => {
                  labels.push(GroupLabel {
                     place: (row, right, index),
                     label: label.clone(),
                  });
                  items
               }
            };
            for name in names {
               let item = config.item(name, columns);
               if item.show == Some(false) {
                  continue;
               }
               let Some(content) = context.content(name, &item) else {
                  continue;
               };
               let mut place = (row, right, index);
               if item.line.is_some() || item.side.is_some() {
                  let to_row = item.line.map_or(row, |l| l.clamp(1, 16) - 1);
                  let to_right = item.side.as_deref().map_or(right, |s| s == "right");
                  if (to_row, to_right) != (row, right) {
                     moved += 1;
                     place = (to_row, to_right, moved);
                  }
               }
               rows = rows.max(place.0 + 1);
               pieces.push(Piece {
                  item,
                  content,
                  place,
               });
            }
         }
      }
   }
   pieces.sort_by_key(|p| p.place);
   (pieces, labels, rows)
}

fn bar(config: &Config, percent: f64, length: usize, color: &str) -> String {
   let filled = ((percent.clamp(0.0, 100.0) / 100.0) * length as f64).round() as usize;
   let bar = config.symbol("bar_filled").repeat(filled)
      + &config.symbol("bar_empty").repeat(length - filled);
   paint(config, color, &bar)
}

/// A bar can shrink to zero when space runs out; the tail then stands alone.
fn render_piece(config: &Config, piece: &Piece, bar_length: usize, limit: usize) -> String {
   let mut out = String::new();
   if let Some(label) = &piece.item.label {
      out += &paint(config, "dim", label);
      out.push(' ');
   }
   match &piece.content {
      Content::Text(text) => out += text,
      Content::Bar {
         percent,
         color,
         tail,
      } => {
         if bar_length > 0 {
            out += &bar(config, *percent, bar_length, color);
            out += tail;
         } else {
            out += tail.trim_start();
         }
      }
      Content::Shrink { head, body, color } => {
         let body = text::truncate(
            body,
            limit,
            config.symbol("ellipsis"),
            config.nerd_font_width,
         );
         let body = paint(config, color, &body);
         out += head;
         out.push(' ');
         out += &body;
      }
   }
   if piece.item.bold {
      out = format!("\x1b[1m{out}\x1b[22m");
   }
   out
}

fn render_side(
   config: &Config,
   pieces: &[Piece],
   labels: &[GroupLabel],
   row: usize,
   right: bool,
   lengths: &[usize],
   limits: &[usize],
) -> String {
   let mut groups: Vec<(usize, Vec<String>)> = Vec::new();
   for (i, piece) in pieces.iter().enumerate() {
      if piece.place.0 != row || piece.place.1 != right {
         continue;
      }
      let text = render_piece(config, piece, lengths[i], limits[i]);
      match groups.last_mut() {
         Some((index, texts)) if *index == piece.place.2 => texts.push(text),
         _ => groups.push((piece.place.2, vec![text])),
      }
   }
   let separator = format!(" {} ", paint(config, "dim", config.symbol("separator")));
   groups
      .into_iter()
      .map(|(index, texts)| {
         let body = texts.join(" ");
         match labels.iter().find(|l| l.place == (row, right, index)) {
            Some(l) => format!("{} {body}", paint(config, "dim", &l.label)),
            None => body,
         }
      })
      .collect::<Vec<_>>()
      .join(&separator)
}

/// Right-side bars share one length across rows so their edges line up.
fn bar_lengths(
   config: &Config,
   pieces: &[Piece],
   labels: &[GroupLabel],
   rows: usize,
   limits: &[usize],
   available: usize,
) -> Vec<usize> {
   let is_bar = |p: &Piece| matches!(p.content, Content::Bar { .. });
   let mut lengths: Vec<usize> = pieces
      .iter()
      .map(|p| {
         if is_bar(p) {
            p.item.bar_min.min(MAX_BAR)
         } else {
            0
         }
      })
      .collect();
   for row in 0..rows {
      // Symbol widths don't scale linearly, so measure the real row after each cell.
      let mut frozen = vec![false; pieces.len()];
      loop {
         let mut grew = false;
         for (i, p) in pieces.iter().enumerate() {
            if frozen[i]
               || p.place.0 != row
               || !is_bar(p)
               || lengths[i] >= p.item.bar_max.min(MAX_BAR)
            {
               continue;
            }
            lengths[i] += 1;
            if row_width(config, pieces, labels, row, &lengths, limits) <= available {
               grew = true;
            } else {
               lengths[i] -= 1;
               frozen[i] = true;
            }
         }
         if !grew {
            break;
         }
      }
   }
   // Right-side bars must line up vertically.
   let aligned = |p: &Piece| p.place.1 && is_bar(p);
   if let Some(shortest) = pieces
      .iter()
      .zip(&lengths)
      .filter(|(p, _)| aligned(p))
      .map(|(_, l)| *l)
      .min()
   {
      for (i, p) in pieces.iter().enumerate() {
         if aligned(p) {
            lengths[i] = shortest.max(p.item.bar_min.min(MAX_BAR));
         }
      }
   }
   lengths
}

fn row_width(
   config: &Config,
   pieces: &[Piece],
   labels: &[GroupLabel],
   row: usize,
   lengths: &[usize],
   limits: &[usize],
) -> usize {
   let [left, right] = [false, true].map(|side| {
      text::width(
         &render_side(config, pieces, labels, row, side, lengths, limits),
         config.nerd_font_width,
      )
   });
   left + right + if left > 0 && right > 0 { GAP } else { 0 }
}

pub fn render(context: &Context, columns: usize) -> Vec<String> {
   let config = context.config;
   let available = columns.saturating_sub(4 + 2 * config.padding);
   let (mut pieces, labels, rows) = collect(context, columns);
   let mut limits = vec![usize::MAX; pieces.len()];

   // Bars can't shrink much, so text is cut first and low-priority items are dropped last.
   for row in 0..rows {
      loop {
         let minimum: Vec<usize> = pieces
            .iter()
            .map(|p| {
               if matches!(p.content, Content::Bar { .. }) {
                  p.item.bar_min.min(MAX_BAR)
               } else {
                  0
               }
            })
            .collect();
         let used = row_width(config, &pieces, &labels, row, &minimum, &limits);
         if used <= available {
            break;
         }
         let shrinkable = pieces
            .iter()
            .enumerate()
            .find_map(|(i, p)| match &p.content {
               Content::Shrink { body, .. } if p.place.0 == row => {
                  let now = text::width(body, config.nerd_font_width).min(limits[i]);
                  let min = p.item.min_width.unwrap_or(10);
                  (now > min).then(|| (i, now.saturating_sub(used - available).max(min)))
               }
               _ => None,
            });
         if let Some((i, limit)) = shrinkable {
            limits[i] = limit;
            continue;
         }
         let lowest = pieces
            .iter()
            .enumerate()
            .filter(|(_, p)| p.place.0 == row)
            .min_by_key(|(i, p)| (p.item.priority, usize::MAX - i))
            .map(|(i, _)| i);
         match lowest {
            Some(i) => {
               pieces.remove(i);
               limits.remove(i);
            }
            None => break,
         }
      }
   }

   let lengths = bar_lengths(config, &pieces, &labels, rows, &limits, available);
   (0..rows)
      .filter_map(|row| {
         let [left, right] = [false, true]
            .map(|side| render_side(config, &pieces, &labels, row, side, &lengths, &limits));
         if right.is_empty() {
            return (!left.is_empty()).then_some(left);
         }
         let used = text::width(&left, config.nerd_font_width)
            + text::width(&right, config.nerd_font_width);
         let pad = available.saturating_sub(used);
         Some(format!("{left}{}{right}", " ".repeat(pad)))
      })
      .collect()
}
