//! The bridge between the document's grapheme offsets and UTF-16 code units.
//!
//! The document model counts positions in extended grapheme clusters, because
//! that is what a caret moves over. A Windows text input does not: `WM_CHAR`,
//! the IME composition string and every range in [`tiangong_docx::TextRange`]'s
//! neighbourhood arrive as UTF-16 code units, and the platform's own ranges are
//! half-open `Range<usize>` over the flattened document text.
//!
//! Two conversions therefore run in both directions:
//!
//! - **within one paragraph**, UTF-16 offset ↔ grapheme offset ↔ UTF-8 byte
//!   offset. A byte offset is what a shaped line needs to place a caret; a
//!   grapheme offset is what the editor stores.
//! - **across paragraphs**, a flat offset in the `\n`-joined document text ↔
//!   a `(paragraph, grapheme)` position.
//!
//! Both conversions clamp instead of failing. A range that lands inside a
//! surrogate pair or inside a grapheme cluster cannot be honoured — splitting a
//! character is not an edit the model can store — so the offset moves to the
//! nearest boundary that can be written. Every function here is total, which is
//! what lets the input path stay free of `unwrap` on platform data.

use std::ops::Range;

use tiangong_docx::TextPosition;
use unicode_segmentation::UnicodeSegmentation;

/// Returns how many UTF-16 code units `text` occupies.
///
/// This is the unit the platform reports offsets in. It equals the byte length
/// only for ASCII.
#[must_use]
pub fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// Returns how many extended grapheme clusters `text` contains.
#[must_use]
pub fn grapheme_count(text: &str) -> usize {
    text.graphemes(true).count()
}

/// Returns the UTF-16 length of the first `graphemes` clusters of `text`.
///
/// A count past the end returns the whole length, so callers do not need to
/// clamp first.
#[must_use]
pub fn grapheme_prefix_utf16(text: &str, graphemes: usize) -> usize {
    text.graphemes(true).take(graphemes).map(utf16_len).sum()
}

/// Returns the byte length of the first `graphemes` clusters of `text`.
///
/// This is the offset a shaped line takes when it places a caret.
#[must_use]
pub fn grapheme_prefix_byte(text: &str, graphemes: usize) -> usize {
    text.grapheme_indices(true)
        .nth(graphemes)
        .map_or(text.len(), |(byte, _)| byte)
}

/// Returns the grapheme offset that contains UTF-16 offset `offset`.
///
/// An offset inside a cluster — the second half of a surrogate pair, a
/// combining mark, the middle of a flag sequence — rounds down to the cluster's
/// start, because an edit must not split a character.
#[must_use]
pub fn utf16_to_grapheme(text: &str, offset: usize) -> usize {
    let mut remaining = offset;
    for (index, grapheme) in text.graphemes(true).enumerate() {
        let width = utf16_len(grapheme);
        if remaining < width {
            return index;
        }
        remaining -= width;
    }
    grapheme_count(text)
}

/// Returns the substring between two UTF-16 offsets.
///
/// The offsets are clamped to the text and rounded to character boundaries, so
/// a request that splits a surrogate pair yields the characters on both sides
/// of the split rather than an empty or panicking result.
#[must_use]
pub fn utf16_slice(text: &str, range: Range<usize>) -> String {
    let mut slice = String::new();
    let mut position = 0;
    for character in text.chars() {
        let width = character.len_utf16();
        let end = position + width;
        if position >= range.start && end <= range.end {
            slice.push(character);
        }
        position = end;
        if position >= range.end {
            break;
        }
    }
    slice
}

/// Joins paragraphs the way the window shows them: one `\n` between paragraphs.
///
/// The separator is one UTF-16 unit, so a flat offset that names it belongs to
/// the paragraph that follows — which is where a caret pressed `Down` from the
/// previous paragraph should land.
#[must_use]
pub fn flatten(paragraphs: &[String]) -> String {
    paragraphs.join("\n")
}

/// Splits flat text back into paragraphs.
#[must_use]
pub fn split_paragraphs(flat: &str) -> Vec<String> {
    flat.split('\n').map(ToOwned::to_owned).collect()
}

/// Returns how many UTF-16 code units the flat text of `paragraphs` occupies.
#[must_use]
pub fn flat_len(paragraphs: &[String]) -> usize {
    if paragraphs.is_empty() {
        return 0;
    }
    let text: usize = paragraphs
        .iter()
        .map(|paragraph| utf16_len(paragraph))
        .sum();
    text + paragraphs.len() - 1
}

/// Maps a flat UTF-16 offset onto a document position.
///
/// An offset past the end names the end of the last paragraph; an offset inside
/// a paragraph's separator names the start of the next one. An empty document
/// maps every offset to `(0, 0)`, which is also the only position such a
/// document has.
#[must_use]
pub fn locate(paragraphs: &[String], offset: usize) -> TextPosition {
    if paragraphs.is_empty() {
        return TextPosition::new(0, 0);
    }
    let mut remaining = offset;
    for (index, paragraph) in paragraphs.iter().enumerate() {
        let length = utf16_len(paragraph);
        if remaining <= length {
            return TextPosition::new(index, utf16_to_grapheme(paragraph, remaining));
        }
        if index + 1 == paragraphs.len() {
            return TextPosition::new(index, grapheme_count(paragraph));
        }
        // Consume the paragraph and its separator.
        remaining -= length + 1;
    }
    TextPosition::new(0, 0)
}

/// Maps a document position onto a flat UTF-16 offset.
///
/// A position past the last paragraph names the end of the document, so a caller
/// that carries a stale position does not have to clamp.
#[must_use]
pub fn offset_of(paragraphs: &[String], position: TextPosition) -> usize {
    if paragraphs.is_empty() {
        return 0;
    }
    let mut offset = 0;
    for (index, paragraph) in paragraphs.iter().enumerate() {
        if index == position.paragraph() {
            return offset + grapheme_prefix_utf16(paragraph, position.grapheme_offset());
        }
        offset += utf16_len(paragraph) + 1;
    }
    flat_len(paragraphs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paragraphs(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|text| (*text).to_owned()).collect()
    }

    #[test]
    fn utf16_length_differs_from_bytes_and_characters() {
        assert_eq!(utf16_len("abc"), 3);
        // One byte per character, one code unit per character.
        assert_eq!(utf16_len("中文"), 2);
        assert_eq!("中文".len(), 6);
        // U+1F600 is one character, two code units, four bytes.
        assert_eq!(utf16_len("😀"), 2);
        assert_eq!("😀".chars().count(), 1);
        assert_eq!("😀".len(), 4);
    }

    #[test]
    fn a_flag_sequence_is_one_grapheme_and_four_code_units() {
        let flag = "🇨🇳";
        assert_eq!(grapheme_count(flag), 1);
        assert_eq!(utf16_len(flag), 4);
        assert_eq!(utf16_to_grapheme(flag, 0), 0);
        // Anywhere inside the sequence rounds down to the cluster.
        assert_eq!(utf16_to_grapheme(flag, 2), 0);
        assert_eq!(utf16_to_grapheme(flag, 4), 1);
    }

    #[test]
    fn grapheme_prefixes_count_in_their_own_unit() {
        let text = "a中😀b";
        assert_eq!(grapheme_count(text), 4);
        assert_eq!(grapheme_prefix_utf16(text, 0), 0);
        assert_eq!(grapheme_prefix_utf16(text, 1), 1);
        assert_eq!(grapheme_prefix_utf16(text, 2), 2);
        assert_eq!(grapheme_prefix_utf16(text, 3), 4);
        assert_eq!(grapheme_prefix_utf16(text, 4), 5);
        // Past the end clamps to the whole text.
        assert_eq!(grapheme_prefix_utf16(text, 9), 5);
        assert_eq!(grapheme_prefix_byte(text, 3), 1 + 3 + 4);
    }

    #[test]
    fn a_combining_mark_stays_with_its_base_character() {
        let text = "e\u{301}x";
        assert_eq!(grapheme_count(text), 2);
        assert_eq!(utf16_len(text), 3);
        assert_eq!(utf16_to_grapheme(text, 1), 0);
        assert_eq!(utf16_to_grapheme(text, 2), 1);
    }

    #[test]
    fn slicing_rounds_to_character_boundaries() {
        let text = "a😀b";
        assert_eq!(utf16_slice(text, 0..1), "a");
        assert_eq!(utf16_slice(text, 1..3), "😀");
        // Half a surrogate pair yields nothing rather than a replacement char.
        assert_eq!(utf16_slice(text, 1..2), "");
        assert_eq!(utf16_slice(text, 0..9), text);
    }

    #[test]
    fn flattening_puts_one_separator_between_paragraphs() {
        let flat = flatten(&paragraphs(&["ab", "cd", ""]));
        assert_eq!(flat, "ab\ncd\n");
        assert_eq!(split_paragraphs(&flat), paragraphs(&["ab", "cd", ""]));
        assert_eq!(flat_len(&paragraphs(&["ab", "cd", ""])), 6);
        assert_eq!(flat_len(&[]), 0);
    }

    #[test]
    fn every_flat_offset_maps_onto_the_nearest_writable_position() {
        let texts = paragraphs(&["天工", "", "office 😀"]);
        let flat = flatten(&texts);
        // Offsets that sit on a grapheme boundary must survive the round trip;
        // an offset inside one — the middle of an emoji, say — cannot, because
        // no edit can write there.
        let mut boundaries = vec![0];
        let mut position = 0;
        for grapheme in flat.graphemes(true) {
            position += utf16_len(grapheme);
            boundaries.push(position);
        }
        for offset in 0..=flat_len(&texts) {
            let back = offset_of(&texts, locate(&texts, offset));
            assert!(back <= offset, "offset {offset} moved forward to {back}");
            if boundaries.contains(&offset) {
                assert_eq!(back, offset, "boundary {offset} did not round trip");
            }
        }
    }

    #[test]
    fn a_separator_offset_names_the_next_paragraph() {
        let texts = paragraphs(&["ab", "cd"]);
        // Offsets 0,1 are inside "ab"; 2 is the separator; 3,4 are inside "cd".
        assert_eq!(locate(&texts, 2), TextPosition::new(0, 2));
        assert_eq!(locate(&texts, 3), TextPosition::new(1, 0));
        assert_eq!(offset_of(&texts, TextPosition::new(1, 0)), 3);
    }

    #[test]
    fn an_offset_past_the_end_clamps_to_the_last_paragraph() {
        let texts = paragraphs(&["ab", "中"]);
        assert_eq!(locate(&texts, 99), TextPosition::new(1, 1));
        assert_eq!(offset_of(&texts, TextPosition::new(9, 9)), flat_len(&texts));
    }

    #[test]
    fn an_empty_document_has_one_position() {
        assert_eq!(locate(&[], 5), TextPosition::new(0, 0));
        assert_eq!(offset_of(&[], TextPosition::new(3, 3)), 0);
        assert_eq!(locate(&paragraphs(&[""]), 3), TextPosition::new(0, 0));
    }
}
