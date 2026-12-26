//! The start and the end of a long text, with a bar for what is between them.

use std::ops::Range;

#[derive(Debug, PartialEq, Eq)]
pub enum Piece<'a> {
    Text(Range<usize>, &'a str),
    /// How many lines are left out.
    Cut(usize),
}

/// A bounded text preview has an interior break, so it retains results and
/// errors that are usually printed last. Two spare lines don't warrant a bar.
pub fn kept(text: &str, head: usize, tail: usize) -> Vec<Piece<'_>> {
    let trimmed = text.trim_end_matches('\n');
    let mut starts = trimmed
        .match_indices('\n')
        .map(|(index, _)| index + 1)
        .collect::<Vec<_>>();
    starts.insert(0, 0);
    let whole = || vec![Piece::Text(0..text.len(), text)];
    let Some(cut) = starts
        .len()
        .checked_sub(head.saturating_add(tail))
        .filter(|cut| *cut > 2)
    else {
        return whole();
    };
    let mut pieces = Vec::new();
    if head > 0 {
        // The line after the head starts behind the newline that ends it.
        let end = starts.get(head).map_or(text.len(), |start| start - 1);
        let Some(first) = text.get(..end) else {
            return whole();
        };
        pieces.push(Piece::Text(0..end, first));
    }
    pieces.push(Piece::Cut(cut));
    if tail > 0 {
        let start = starts.get(head + cut).copied().unwrap_or(text.len());
        let Some(last) = text.get(start..trimmed.len()) else {
            return whole();
        };
        pieces.push(Piece::Text(start..trimmed.len(), last));
    }
    pieces
}
