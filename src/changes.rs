//! What is different between two versions of a text, as the parts of the older one that give way to other bytes.
//!
//! Nobody has to say what was edited or in which order. A version shares the pieces that were not touched with the one
//! that it was made from, and a piece at the same place in memory is the same text. Only what lies between such pieces
//! is compared.

use std::collections::HashMap;

use floem::views::editor::core::rope::Rope;

/// The bytes from `from` to `to` of the older text give way to these.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub from: usize,
    pub to: usize,
    pub bytes: Vec<u8>,
}

/// The pieces of a text, with where each begins, and a last one that is empty.
fn pieces(text: &Rope) -> Vec<(usize, &[u8])> {
    let mut at = 0;
    let mut pieces: Vec<_> = text
        .iter_chunks(..)
        .map(|piece| {
            at += piece.len();
            (at - piece.len(), piece.as_bytes())
        })
        .collect();
    pieces.push((at, &[]));
    pieces
}

/// Nothing if there are more than `most` changes, or their bytes are more than `limit`.
pub fn between(older: &Rope, newer: &Rope, most: usize, limit: usize) -> Option<Vec<Change>> {
    let (olds, news) = (pieces(older), pieces(newer));
    let mut places = HashMap::<_, Vec<usize>>::with_capacity(olds.len());
    for (index, (_, piece)) in olds[..olds.len() - 1].iter().enumerate() {
        // One text can have the same piece twice, as when something is copied within it.
        places.entry((piece.as_ptr(), piece.len())).or_default().push(index);
    }
    let (mut changes, mut size) = (Vec::new(), 0);
    // Where the pieces begin that are not accounted for.
    let (mut old, mut new) = (0, 0);
    for (index, (_, piece)) in news.iter().enumerate() {
        let is_last = index == news.len() - 1;
        let same = if is_last {
            olds.len() - 1
        } else {
            let Some(places) = places.get(&(piece.as_ptr(), piece.len())) else { continue };
            let Some(same) = places.get(places.partition_point(|place| *place < old)) else { continue };
            *same
        };
        if let Some(change) = trimmed(&olds[old..same], &news[new..index], olds[old].0, limit)? {
            size += change.bytes.len();
            changes.push(change);
            if changes.len() > most || size > limit {
                return None;
            }
        }
        (old, new) = (same + 1, index + 1);
    }
    Some(changes)
}

/// What is left of two stretches without what is the same at both ends. Nothing at all if they are the same, and no
/// answer if there is too much of it.
fn trimmed(olds: &[(usize, &[u8])], news: &[(usize, &[u8])], from: usize, limit: usize) -> Option<Option<Change>> {
    let length = |pieces: &[(usize, &[u8])]| pieces.iter().map(|(_, piece)| piece.len()).sum::<usize>();
    let (old, new) = (length(olds), length(news));
    if old == 0 && new == 0 {
        return Some(None);
    }
    let forward = |pieces: &[(usize, &[u8])]| pieces.iter().flat_map(|(_, piece)| *piece).copied().collect::<Vec<_>>();
    // Long stretches are other text as a rule. To compare them would cost more than it brings.
    if new > 2 * limit + (1 << 20) {
        return None;
    }
    let (olds, news) = (forward(olds), forward(news));
    let start = olds.iter().zip(&news).take_while(|(one, other)| one == other).count();
    let (olds, news) = (&olds[start..], &news[start..]);
    let end = olds.iter().rev().zip(news.iter().rev()).take_while(|(one, other)| one == other).count();
    let bytes = news[..news.len() - end].to_vec();
    if bytes.len() > limit {
        return None;
    }
    let (from, to) = (from + start, from + old - end);
    Some((from < to || !bytes.is_empty()).then_some(Change { from, to, bytes }))
}

/// Whether the changes can be made to a text of this length: one after the other, and none outside.
pub fn is_sound(changes: &[Change], length: usize) -> bool {
    let mut at = 0;
    changes.iter().all(|change| {
        let is_sound = at <= change.from && change.from <= change.to && change.to <= length;
        at = change.to;
        is_sound
    })
}

/// The newer text, piece by piece. The changes have to be sound.
pub fn made<'a>(older: impl Iterator<Item = &'a [u8]>, changes: &'a [Change]) -> impl Iterator<Item = &'a [u8]> {
    Made { older, piece: &[], at: 0, changes: changes.iter(), change: None }.filter(|piece| !piece.is_empty())
}

struct Made<'a, I> {
    older: I,
    /// What is left of the piece at hand, and where that begins.
    piece: &'a [u8],
    at: usize,
    changes: std::slice::Iter<'a, Change>,
    /// The one that comes next, and up to where the older text is left out.
    change: Option<&'a Change>,
}

impl<'a, I: Iterator<Item = &'a [u8]>> Iterator for Made<'a, I> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<&'a [u8]> {
        if self.change.is_none() {
            self.change = self.changes.next();
        }
        let from = self.change.map_or(usize::MAX, |change| change.from);
        if self.at < from {
            if self.piece.is_empty() {
                self.piece = self.older.next()?;
            }
            let (now, rest) = self.piece.split_at(self.piece.len().min(from - self.at));
            (self.piece, self.at) = (rest, self.at + now.len());
            return Some(now);
        }
        let change = self.change.take()?;
        while self.at < change.to {
            if self.piece.is_empty() {
                self.piece = self.older.next()?;
            }
            let gone = self.piece.len().min(change.to - self.at);
            (self.piece, self.at) = (&self.piece[gone..], self.at + gone);
        }
        Some(&change.bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(text: &Rope) -> Vec<u8> {
        text.iter_chunks(..).flat_map(str::bytes).collect()
    }

    /// The changes make the newer one of the older one.
    fn check(older: &Rope, newer: &Rope) -> Vec<Change> {
        let changes = between(older, newer, usize::MAX, usize::MAX / 8).unwrap();
        assert!(is_sound(&changes, older.len()));
        assert_eq!(made(older.iter_chunks(..).map(str::as_bytes), &changes).collect::<Vec<_>>().concat(), bytes(newer));
        changes
    }

    fn long() -> Rope {
        Rope::from((0..20_000).map(|line| format!("line {line} of a text ✓\r\n")).collect::<String>())
    }

    #[test]
    fn each_place_that_was_edited_is_a_change() {
        let older = long();
        let mut newer = older.clone();
        for at in [500_000, 300_000, 7] {
            let at = (at..).find(|at| newer.is_codepoint_boundary(*at)).unwrap();
            newer.edit(at..at, "new ");
        }
        newer.edit(0..5, "");
        newer.edit(newer.len()..newer.len(), "the end");
        let changes = check(&older, &newer);
        assert!((4..=5).contains(&changes.len()), "{}", changes.len());
        assert!(changes.iter().map(|change| change.bytes.len()).sum::<usize>() < 40);
        assert_eq!(check(&newer, &newer.clone()), []);
        assert_eq!(check(&older, &Rope::from(String::from(&older))), [], "the same, in other pieces");
    }

    #[test]
    fn whatever_is_edited_comes_out_right() {
        // The same each time, and in no order.
        let mut seed = 7u64;
        let mut random = |below: usize| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) as usize % below.max(1)
        };
        for text in [Rope::from(""), Rope::from("é✓😀"), long()] {
            let (mut older, mut newer) = (text.clone(), text);
            for round in 0..300 {
                let (one, two) = (random(newer.len() + 1), random(newer.len() + 1));
                let two = if round % 3 == 0 { two } else { one + random(40) };
                let snap = |at: usize| (at.min(newer.len())..).find(|at| newer.is_codepoint_boundary(*at)).unwrap();
                let (from, to) = (snap(one.min(two)), snap(one.max(two)));
                match random(5) {
                    // Copied within it, so that it has the same pieces twice.
                    0 if newer.len() < 1_000_000 => {
                        let part = newer.slice(from..to);
                        newer.edit(to..to, part);
                    }
                    1 if round % 7 == 0 => newer.edit(from..to, ""),
                    2 => newer.edit(from..from, "\r\n✓ more"),
                    3 => newer.edit(from..snap(from + 9), "é"),
                    _ => newer.edit(from..from, "x".repeat(random(3000)).as_str()),
                }
                check(&older, &newer);
                if random(9) == 0 {
                    older = newer.clone();
                }
            }
        }
    }

    #[test]
    fn too_much_is_no_answer() {
        let older = long();
        let mut newer = older.clone();
        for line in 0..10 {
            newer.edit(line * 40_000..line * 40_000, "x");
        }
        assert_eq!(between(&older, &newer, 10, 10).map(|changes| changes.len()), Some(10));
        assert_eq!(between(&older, &newer, 9, 1000), None);
        assert_eq!(between(&older, &newer, 100, 9), None);
        assert_eq!(between(&older, &Rope::from("y".repeat(3_000_000)), 100, 1000), None);
        // What is only taken away needs no bytes.
        assert_eq!(
            between(&older, &Rope::from(""), 1, 0),
            Some(vec![Change { from: 0, to: older.len(), bytes: vec![] }])
        );
    }

    #[test]
    fn changes_that_do_not_fit_are_seen() {
        let change = |from, to| Change { from, to, bytes: vec![1] };
        assert!(is_sound(&[change(0, 2), change(2, 2), change(5, 9)], 9));
        for bad in [[change(0, 3), change(2, 4)], [change(3, 2), change(5, 6)], [change(0, 1), change(9, 10)]] {
            assert!(!is_sound(&bad, 9));
        }
    }
}
