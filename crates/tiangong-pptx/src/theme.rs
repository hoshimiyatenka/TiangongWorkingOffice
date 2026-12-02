// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Theme part parsing: color scheme slots and major/minor Latin typefaces.

use crate::error::PptxError;
use crate::model::{Theme, ThemeColor, ThemeColors};
use crate::xml::{Node, invalid_package, parse_tree};

/// Parses a theme part.
///
/// The root must be `a:theme`. The color scheme contributes one entry per
/// scheme slot (`dk1`, `lt1`, `dk2`, `lt2`, `accent1`..`accent6`, and any
/// hyperlink slots a producer adds), and the font scheme contributes the major
/// and minor Latin typefaces. Every other theme element is left in the package
/// snapshot.
pub(crate) fn parse_theme(part: &str, xml: &[u8]) -> Result<Theme, PptxError> {
    let root = parse_tree(part, xml)?;
    if root.name() != "theme" {
        return Err(invalid_package(part, "the root element must be a:theme"));
    }
    let name = root.attribute("name").map(str::to_owned);
    let colors = root
        .first_descendant("clrScheme")
        .map(parse_color_scheme)
        .unwrap_or_default();
    let font_scheme = root.first_descendant("fontScheme");
    let major_font_latin = font_scheme
        .and_then(|scheme| scheme.child("majorFont"))
        .and_then(typeface_of)
        .map(str::to_owned);
    let minor_font_latin = font_scheme
        .and_then(|scheme| scheme.child("minorFont"))
        .and_then(typeface_of)
        .map(str::to_owned);
    Ok(Theme::new(
        part.to_owned(),
        name,
        colors,
        major_font_latin,
        minor_font_latin,
    ))
}

/// Parses the `a:clrScheme` child list into named entries.
fn parse_color_scheme(scheme: &Node) -> ThemeColors {
    let mut entries = Vec::new();
    for slot in scheme.children() {
        let Some(value) = slot.children().first().and_then(color_text) else {
            continue;
        };
        entries.push(ThemeColor::new(slot.name().to_owned(), value));
    }
    ThemeColors::new(entries)
}

/// Returns the Latin typeface of a major or minor font group.
fn typeface_of(font_group: &Node) -> Option<&str> {
    let typeface = font_group.child("latin")?.attribute("typeface")?;
    if typeface.is_empty() {
        None
    } else {
        Some(typeface)
    }
}

/// Reads a color element of a scheme slot as text.
///
/// Literal sRGB and preset colors contribute their `val`; a system color
/// contributes its `lastClr` (the value a renderer without the platform color
/// would use) and falls back to `val`; any other form contributes its `val` or
/// its element name so the slot is never silently dropped.
fn color_text(element: &Node) -> Option<String> {
    match element.name() {
        "srgbClr" | "schemeClr" | "prstClr" => element.attribute("val").map(str::to_owned),
        "sysClr" => element
            .attribute("lastClr")
            .or_else(|| element.attribute("val"))
            .map(str::to_owned),
        _ => Some(
            element
                .attribute("val")
                .map_or_else(|| element.name().to_owned(), str::to_owned),
        ),
    }
}
