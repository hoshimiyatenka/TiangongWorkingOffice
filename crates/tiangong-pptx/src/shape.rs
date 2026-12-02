// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Shape tree parsing: autoshapes, pictures, groups, graphic frames and
//! unsupported shapes.
//!
//! Children of `p:spTree` are parsed in document order, which is z-order: the
//! first shape is painted first and the last shape is on top. Groups keep their
//! children nested; the importer never flattens them, because the group
//! transform is a separate coordinate space and rewriting child coordinates is
//! an editing operation this read-only tranche does not perform.

use crate::error::{PptxError, PptxWarning};
use crate::model::{
    AutoShape, Emu, GraphicFrame, GraphicFrameKind, GroupShape, Picture, Placeholder, Point,
    PptxRelationship, Shape, ShapeCommon, Size, TargetMode, Transform, UnsupportedShape,
};
use crate::text::parse_text_body;
use crate::xml::{Node, parse_i32, parse_i64, parse_u32};

/// Parses the children of a shape tree.
///
/// `slide_number` is 1-based and used only in warning text.
pub(crate) fn parse_shape_tree(
    sp_tree: &Node,
    part: &str,
    slide_number: usize,
    relationships: &[PptxRelationship],
    warnings: &mut Vec<PptxWarning>,
) -> Result<Vec<Shape>, PptxError> {
    let mut shapes = Vec::new();
    for child in sp_tree.children() {
        match child.name() {
            "sp" => shapes.push(Shape::AutoShape(parse_auto_shape(child, part)?)),
            "pic" => shapes.push(Shape::Picture(parse_picture(
                child,
                part,
                slide_number,
                relationships,
                warnings,
            )?)),
            "grpSp" => {
                let common = shape_common(child, part)?;
                let children =
                    parse_shape_tree(child, part, slide_number, relationships, warnings)?;
                let mut group = GroupShape::new(common, children);
                // `a:chOff`/`a:chExt` live in `p:grpSpPr`, beside the group's
                // own `a:xfrm`; without them a child's coordinates cannot be
                // mapped onto the slide.
                if let Some(properties) = child.child("grpSpPr") {
                    group.set_child_space(
                        parse_child_offset(properties, part)?,
                        parse_child_extent(properties, part)?,
                    );
                }
                shapes.push(Shape::Group(group));
            }
            "graphicFrame" => shapes.push(Shape::GraphicFrame(parse_graphic_frame(
                child,
                part,
                slide_number,
                relationships,
                warnings,
            )?)),
            "nvGrpSpPr" | "grpSpPr" => {}
            _ => {
                let common = shape_common(child, part)?;
                warnings.push(PptxWarning::new(format!(
                    "slide {slide_number}: the shape element {} (id {}, name {:?}) is preserved unparsed",
                    child.qualified_name(),
                    common.id().unwrap_or("?"),
                    common.name().unwrap_or("")
                )));
                shapes.push(Shape::Unsupported(UnsupportedShape::new(
                    common,
                    child.qualified_name().to_owned(),
                )));
            }
        }
    }
    Ok(shapes)
}

/// Collects the media parts referenced by pictures, depth-first.
pub(crate) fn collect_picture_media(shapes: &[Shape], parts: &mut Vec<String>) {
    for shape in shapes {
        match shape {
            Shape::Picture(picture) => {
                if let Some(part) = picture.media_part()
                    && !parts.iter().any(|existing| existing == part)
                {
                    parts.push(part.to_owned());
                }
            }
            Shape::Group(group) => collect_picture_media(group.children(), parts),
            Shape::AutoShape(_) | Shape::GraphicFrame(_) | Shape::Unsupported(_) => {}
        }
    }
}

/// Parses a `p:sp` autoshape or text box.
fn parse_auto_shape(node: &Node, part: &str) -> Result<AutoShape, PptxError> {
    let common = shape_common(node, part)?;
    let preset = node
        .child("spPr")
        .and_then(|properties| properties.child("prstGeom"))
        .and_then(|geometry| geometry.attribute("prst"))
        .map(str::to_owned);
    let text = node.child("txBody").map(parse_text_body);
    Ok(AutoShape::new(common, preset, text))
}

/// Parses a `p:pic` picture and resolves its blip relationship.
fn parse_picture(
    node: &Node,
    part: &str,
    slide_number: usize,
    relationships: &[PptxRelationship],
    warnings: &mut Vec<PptxWarning>,
) -> Result<Picture, PptxError> {
    let common = shape_common(node, part)?;
    let blip_relationship_id = node
        .first_descendant("blip")
        .and_then(|blip| blip.prefixed_attribute_local("embed"))
        .map(str::to_owned);
    let media_part = blip_relationship_id
        .as_deref()
        .and_then(|id| relationship_target(relationships, id))
        .map(str::to_owned);
    if let Some(id) = &blip_relationship_id
        && media_part.is_none()
    {
        warnings.push(PptxWarning::new(format!(
                "slide {slide_number}: picture id {} references relationship {id} which is not declared in the slide relationships; its image part is unknown",
                common.id().unwrap_or("?"),
            )));
    }
    Ok(Picture::new(common, blip_relationship_id, media_part))
}

/// Parses a `p:graphicFrame` and classifies its graphic.
fn parse_graphic_frame(
    node: &Node,
    part: &str,
    slide_number: usize,
    relationships: &[PptxRelationship],
    warnings: &mut Vec<PptxWarning>,
) -> Result<GraphicFrame, PptxError> {
    let common = shape_common(node, part)?;
    let data = node.first_descendant("graphicData");
    let uri = data
        .and_then(|data| data.attribute("uri"))
        .map(str::to_owned);
    let mut kind = GraphicFrameKind::Other(uri.clone().unwrap_or_default());
    let mut relationship_id = None;
    if let Some(data) = data {
        if let Some(chart) = data.first_descendant("chart") {
            kind = GraphicFrameKind::Chart;
            relationship_id = chart.prefixed_attribute_local("id").map(str::to_owned);
        } else if data.first_descendant("tbl").is_some() {
            kind = GraphicFrameKind::Table;
        } else if let Some(rel_ids) = data.first_descendant("relIds") {
            kind = GraphicFrameKind::SmartArt;
            relationship_id = rel_ids.prefixed_attribute_local("dm").map(str::to_owned);
        } else if let Some(ole) = data.first_descendant("oleObj") {
            kind = GraphicFrameKind::OleObject;
            relationship_id = ole.prefixed_attribute_local("id").map(str::to_owned);
        }
    }
    let target_part = relationship_id
        .as_deref()
        .and_then(|id| relationship_target(relationships, id))
        .map(str::to_owned);
    if relationship_id.is_some() && target_part.is_none() {
        warnings.push(PptxWarning::new(format!(
            "slide {slide_number}: graphic frame id {} references relationship {} which is not declared in the slide relationships",
            common.id().unwrap_or("?"),
            relationship_id.as_deref().unwrap_or("?"),
        )));
    }
    match &kind {
        GraphicFrameKind::Chart => warnings.push(PptxWarning::new(match &target_part {
            Some(part) => format!(
                "slide {slide_number}: the chart part {part} is preserved; its contents are not parsed"
            ),
            None => format!(
                "slide {slide_number}: a chart is preserved; its package part could not be resolved"
            ),
        })),
        GraphicFrameKind::Table => warnings.push(PptxWarning::new(format!(
            "slide {slide_number}: a table is preserved; its cells are not imported"
        ))),
        GraphicFrameKind::SmartArt => warnings.push(PptxWarning::new(format!(
            "slide {slide_number}: a SmartArt diagram is preserved; its parts are not parsed"
        ))),
        GraphicFrameKind::OleObject => warnings.push(PptxWarning::new(format!(
            "slide {slide_number}: an embedded OLE object is preserved; its contents are not parsed"
        ))),
        GraphicFrameKind::Other(_) => warnings.push(PptxWarning::new(format!(
            "slide {slide_number}: a graphic frame ({}) is preserved unparsed",
            uri.as_deref().unwrap_or("unknown graphic")
        ))),
    }
    Ok(GraphicFrame::new(
        common,
        kind,
        uri,
        relationship_id,
        target_part,
    ))
}

/// Returns the resolved target of a declared internal relationship.
fn relationship_target<'a>(relationships: &'a [PptxRelationship], id: &str) -> Option<&'a str> {
    relationships
        .iter()
        .find(|relationship| {
            relationship.id() == id && relationship.target_mode() == TargetMode::Internal
        })
        .map(PptxRelationship::target)
}

/// Reads the non-visual properties shared by every shape kind.
fn shape_common(node: &Node, part: &str) -> Result<ShapeCommon, PptxError> {
    let non_visual = node
        .children()
        .iter()
        .find(|child| child.name().starts_with("nv") && child.name().ends_with("Pr"));
    let non_visual_shape_properties = non_visual
        .and_then(|container| container.child("cNvPr"))
        .or_else(|| node.first_descendant("cNvPr"));
    let id = non_visual_shape_properties
        .and_then(|properties| properties.attribute("id"))
        .map(str::to_owned);
    let name = non_visual_shape_properties
        .and_then(|properties| properties.attribute("name"))
        .map(str::to_owned);
    let placeholder = non_visual
        .and_then(|container| container.child("nvPr"))
        .and_then(|properties| properties.child("ph"))
        .map(|placeholder| {
            Placeholder::new(
                placeholder.attribute("type").map(str::to_owned),
                placeholder.attribute("idx").and_then(parse_u32),
            )
        });
    let transform = match transform_element(node) {
        Some(transform) => parse_transform(transform, part)?,
        None => Transform::default(),
    };
    Ok(ShapeCommon::new(id, name, placeholder, transform))
}

/// Returns the transform element of a shape, whichever container holds it.
fn transform_element(node: &Node) -> Option<&Node> {
    if let Some(properties) = node.child("spPr").or_else(|| node.child("grpSpPr"))
        && let Some(transform) = properties.child("xfrm")
    {
        return Some(transform);
    }
    node.child("xfrm")
}

/// Parses an `a:xfrm` or `p:xfrm` transform.
///
/// A transform element that declares `a:off`/`a:ext` but not a usable number
/// is rejected with [`PptxError::InvalidShapeGeometry`]: dropping the geometry
/// would silently move a shape. Absent geometry is not an error.
fn parse_transform(xfrm: &Node, part: &str) -> Result<Transform, PptxError> {
    let offset = match xfrm.child("off") {
        Some(off) => Some(Point::new(
            emu_attribute(off, "x", part)?,
            emu_attribute(off, "y", part)?,
        )),
        None => None,
    };
    let extent = match xfrm.child("ext") {
        Some(ext) => {
            let width = emu_attribute(ext, "cx", part)?;
            let height = emu_attribute(ext, "cy", part)?;
            if width.value() < 0 || height.value() < 0 {
                return Err(PptxError::InvalidShapeGeometry {
                    part: part.to_owned(),
                    reason: format!(
                        "the extent declares a negative size ({} x {})",
                        width.value(),
                        height.value()
                    ),
                });
            }
            Some(Size::new(width, height))
        }
        None => None,
    };
    let rotation = match xfrm.attribute("rot") {
        Some(raw) => Some(
            parse_i32(raw).ok_or_else(|| PptxError::InvalidShapeGeometry {
                part: part.to_owned(),
                reason: format!("the rotation {raw:?} is not an integer"),
            })?,
        ),
        None => None,
    };
    Ok(Transform::new(offset, extent, rotation))
}

/// Reads `a:chOff`, the origin of a group's child coordinate space.
///
/// A malformed `chOff` is rejected like any other geometry: silently dropping
/// it would place every child of the group at the wrong position.
fn parse_child_offset(properties: &Node, part: &str) -> Result<Option<Point>, PptxError> {
    let Some(element) = child_space_element(properties, "chOff") else {
        return Ok(None);
    };
    Ok(Some(Point::new(
        emu_attribute(element, "x", part)?,
        emu_attribute(element, "y", part)?,
    )))
}

/// Reads `a:chExt`, the size of a group's child coordinate space.
fn parse_child_extent(properties: &Node, part: &str) -> Result<Option<Size>, PptxError> {
    let Some(element) = child_space_element(properties, "chExt") else {
        return Ok(None);
    };
    let width = emu_attribute(element, "cx", part)?;
    let height = emu_attribute(element, "cy", part)?;
    Ok(Some(Size::new(width, height)))
}

/// Finds `a:chOff` or `a:chExt` under `p:grpSpPr`.
///
/// DrawingML puts both inside the group's `a:xfrm`, beside `a:off` and
/// `a:ext`, so a direct child lookup misses them. Some producers hoist them
/// out, hence the fallback.
fn child_space_element<'node>(properties: &'node Node, name: &str) -> Option<&'node Node> {
    properties.child(name).or_else(|| {
        properties
            .child("xfrm")
            .and_then(|transform| transform.child(name))
    })
}

/// Reads a required EMU attribute of a geometry element.
fn emu_attribute(element: &Node, name: &str, part: &str) -> Result<Emu, PptxError> {
    let raw = element
        .attribute(name)
        .ok_or_else(|| PptxError::InvalidShapeGeometry {
            part: part.to_owned(),
            reason: format!(
                "{} is missing the {name} attribute",
                element.qualified_name()
            ),
        })?;
    let value = parse_i64(raw).ok_or_else(|| PptxError::InvalidShapeGeometry {
        part: part.to_owned(),
        reason: format!("{name}={raw:?} is not an integer"),
    })?;
    Ok(Emu::new(value))
}
