// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 hoshimiyatenka
//
// This file is part of Tiangong Office. See LICENSE and
// LICENSE-ATTRIBUTION.md for the applicable license and attribution terms.

//! Small in-memory PPTX package builder for the import tests.
//!
//! A PPTX package is a presentation part plus slides, layouts, masters, notes,
//! themes and media, all connected by relationships. The builder therefore
//! keeps an ordered part list and lets each test decide which relationships
//! exist, so resolution can be tested rather than assumed.

// The builder is shared by several test binaries, and no binary uses all of it.
#![allow(dead_code)]

use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// PresentationML main namespace.
pub const PRESENTATION_NAMESPACE: &str =
    "http://schemas.openxmlformats.org/presentationml/2006/main";
/// DrawingML main namespace.
pub const DRAWING_NAMESPACE: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
/// Chart namespace.
pub const CHART_NAMESPACE: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
/// Office document relationship namespace used by `r:id`.
pub const RELATIONSHIP_NAMESPACE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
/// OPC package relationship namespace.
pub const PACKAGE_RELATIONSHIPS_NAMESPACE: &str =
    "http://schemas.openxmlformats.org/package/2006/relationships";
/// OPC content-types namespace.
pub const CONTENT_TYPES_NAMESPACE: &str =
    "http://schemas.openxmlformats.org/package/2006/content-types";

pub const PRESENTATION_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml";
pub const MACRO_PRESENTATION_CONTENT_TYPE: &str =
    "application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml";
pub const SLIDE_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.slide+xml";
pub const SLIDE_LAYOUT_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml";
pub const SLIDE_MASTER_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml";
pub const NOTES_SLIDE_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml";
pub const NOTES_MASTER_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.notesMaster+xml";
pub const THEME_CONTENT_TYPE: &str = "application/vnd.openxmlformats-officedocument.theme+xml";

pub const OFFICE_DOCUMENT_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
pub const SLIDE_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide";
pub const SLIDE_LAYOUT_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout";
pub const SLIDE_MASTER_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster";
pub const NOTES_SLIDE_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide";
pub const NOTES_MASTER_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesMaster";
pub const THEME_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme";
pub const IMAGE_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";
pub const CHART_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart";
pub const VIDEO_RELATIONSHIP: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/video";
/// Spreadsheet-style default slide size (16:9, 12192000 x 6858000 EMU).
pub const SLIDE_WIDTH: i64 = 12_192_000;
/// Spreadsheet-style default slide height.
pub const SLIDE_HEIGHT: i64 = 6_858_000;

/// Zips the given parts in order.
pub fn zip_parts(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    for (name, contents) in parts {
        archive.start_file(*name, options).unwrap();
        archive.write_all(contents).unwrap();
    }
    archive.finish().unwrap().into_inner()
}

/// Builds `[Content_Types].xml` with the `rels`/`xml` defaults and the given
/// part overrides.
pub fn content_types(overrides: &[(&str, &str)]) -> String {
    let mut xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="{CONTENT_TYPES_NAMESPACE}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>"#
    );
    for (part, content_type) in overrides {
        xml.push_str(&format!(
            r#"<Override PartName="/{part}" ContentType="{content_type}"/>"#
        ));
    }
    xml.push_str("</Types>");
    xml
}

/// Builds the root `_rels/.rels` pointing at the presentation part.
pub fn root_relationships(presentation_part: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PACKAGE_RELATIONSHIPS_NAMESPACE}"><Relationship Id="rId1" Type="{OFFICE_DOCUMENT_RELATIONSHIP}" Target="{presentation_part}"/></Relationships>"#
    )
}

/// Builds a relationships part from `(id, type, target)` triples.
pub fn relationships(items: &[(&str, &str, &str)]) -> String {
    let items: Vec<(&str, &str, &str, Option<&str>)> = items
        .iter()
        .map(|(id, relationship_type, target)| (*id, *relationship_type, *target, None))
        .collect();
    relationships_with_modes(&items)
}

/// Builds a relationships part with optional `TargetMode` attributes.
pub fn relationships_with_modes(items: &[(&str, &str, &str, Option<&str>)]) -> String {
    let mut xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PACKAGE_RELATIONSHIPS_NAMESPACE}">"#
    );
    for (id, relationship_type, target, target_mode) in items {
        let mode = target_mode
            .map(|mode| format!(r#" TargetMode="{mode}""#))
            .unwrap_or_default();
        xml.push_str(&format!(
            r#"<Relationship Id="{id}" Type="{relationship_type}" Target="{target}"{mode}/>"#
        ));
    }
    xml.push_str("</Relationships>");
    xml
}

/// Returns the relationships part name belonging to a part.
pub fn relationships_part_name(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((directory, file)) => format!("{directory}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

/// Builds a presentation part with the standard 16:9 slide size.
///
/// `slides` are `(slide id, relationship id)` pairs in presentation order.
pub fn presentation(
    slides: &[(u32, &str)],
    masters: &[&str],
    notes_master: Option<&str>,
) -> String {
    let mut master_list = String::new();
    for relationship_id in masters {
        master_list.push_str(&format!(
            r#"<p:sldMasterId id="2147483648" r:id="{relationship_id}"/>"#
        ));
    }
    let master_list = if master_list.is_empty() {
        String::new()
    } else {
        format!("<p:sldMasterIdLst>{master_list}</p:sldMasterIdLst>")
    };
    let notes_master_list = match notes_master {
        Some(relationship_id) => format!(
            r#"<p:notesMasterIdLst><p:notesMasterId r:id="{relationship_id}"/></p:notesMasterIdLst>"#
        ),
        None => String::new(),
    };
    let mut slide_list = String::new();
    for (id, relationship_id) in slides {
        slide_list.push_str(&format!(r#"<p:sldId id="{id}" r:id="{relationship_id}"/>"#));
    }
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:presentation xmlns:a="{DRAWING_NAMESPACE}" xmlns:r="{RELATIONSHIP_NAMESPACE}" xmlns:p="{PRESENTATION_NAMESPACE}">{master_list}{notes_master_list}<p:sldIdLst>{slide_list}</p:sldIdLst><p:sldSz cx="{SLIDE_WIDTH}" cy="{SLIDE_HEIGHT}" type="screen16x9"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>"#
    )
}

/// Wraps shape XML in a complete slide part.
pub fn slide(show: Option<&str>, name: Option<&str>, shapes: &str) -> String {
    slide_with_extras(show, name, shapes, "")
}

/// Wraps shape XML in a slide part that also carries extra children such as
/// `p:transition` and `p:timing`.
pub fn slide_with_extras(
    show: Option<&str>,
    name: Option<&str>,
    shapes: &str,
    extras: &str,
) -> String {
    let show = show
        .map(|show| format!(r#" show="{show}""#))
        .unwrap_or_default();
    let name = name
        .map(|name| format!(r#" name="{name}""#))
        .unwrap_or_default();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sld xmlns:a="{DRAWING_NAMESPACE}" xmlns:r="{RELATIONSHIP_NAMESPACE}" xmlns:p="{PRESENTATION_NAMESPACE}"{show}><p:cSld{name}><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>{shapes}</p:spTree></p:cSld>{extras}</p:sld>"#
    )
}

/// Builds a text box (`p:sp`) with a rectangle preset.
pub fn text_box(
    id: u32,
    name: &str,
    offset: (i64, i64),
    extent: (i64, i64),
    paragraphs: &str,
) -> String {
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/>{paragraphs}</p:txBody></p:sp>"#,
        offset.0, offset.1, extent.0, extent.1
    )
}

/// Builds a two-paragraph text box with a bold run and a line break.
pub fn sample_paragraphs() -> &'static str {
    r#"<a:p><a:r><a:rPr lang="en-US" b="1" sz="1800"><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill><a:latin typeface="Arial"/></a:rPr><a:t>Hello </a:t></a:r><a:r><a:rPr lang="en-US" i="1"/><a:t>world</a:t></a:r></a:p><a:p><a:pPr lvl="1" algn="ctr"/><a:r><a:rPr lang="en-US"/><a:t>Line1</a:t></a:r><a:br><a:rPr lang="en-US"/></a:br><a:r><a:rPr lang="en-US"/><a:t>Line2</a:t></a:r></a:p>"#
}

/// Builds a picture (`p:pic`) that references a media relationship.
pub fn picture(id: u32, name: &str, embed: &str, offset: (i64, i64), extent: (i64, i64)) -> String {
    format!(
        r#"<p:pic><p:nvPicPr><p:cNvPr id="{id}" name="{name}"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="{embed}"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#,
        offset.0, offset.1, extent.0, extent.1
    )
}

/// Builds a group shape (`p:grpSp`) around the given children.
pub fn group(
    id: u32,
    name: &str,
    offset: (i64, i64),
    extent: (i64, i64),
    children: &str,
) -> String {
    format!(
        r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/><a:chOff x="{}" y="{}"/><a:chExt cx="{}" cy="{}"/></a:xfrm></p:grpSpPr>{children}</p:grpSp>"#,
        offset.0, offset.1, extent.0, extent.1, offset.0, offset.1, extent.0, extent.1
    )
}

/// Builds a chart graphic frame that references a chart relationship.
pub fn chart_frame(
    id: u32,
    name: &str,
    relationship_id: &str,
    offset: (i64, i64),
    extent: (i64, i64),
) -> String {
    format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{id}" name="{name}"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart xmlns:c="{CHART_NAMESPACE}" r:id="{relationship_id}"/></a:graphicData></a:graphic></p:graphicFrame>"#,
        offset.0, offset.1, extent.0, extent.1
    )
}

/// Builds a table graphic frame, which has no relationship.
pub fn table_frame(id: u32, name: &str, offset: (i64, i64), extent: (i64, i64)) -> String {
    format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{id}" name="{name}"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblPr firstRow="1"/><a:tblGrid/></a:tbl></a:graphicData></a:graphic></p:graphicFrame>"#,
        offset.0, offset.1, extent.0, extent.1
    )
}

/// Builds a connector shape (`p:cxnSp`), which this tranche does not model.
pub fn connector(id: u32, name: &str) -> String {
    format!(
        r#"<p:cxnSp><p:nvCxnSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvCxnSpPr/><p:nvPr/></p:nvCxnSpPr><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="100" cy="100"/></a:xfrm></p:spPr></p:cxnSp>"#
    )
}

/// Builds a notes slide with a body paragraph and a slide-number placeholder.
pub fn notes(body_paragraphs: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:notes xmlns:a="{DRAWING_NAMESPACE}" xmlns:r="{RELATIONSHIP_NAMESPACE}" xmlns:p="{PRESENTATION_NAMESPACE}"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id="2" name="Notes Placeholder 1"/><p:cNvSpPr/><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/>{body_paragraphs}</p:txBody></p:sp><p:sp><p:nvSpPr><p:cNvPr id="3" name="Slide Number Placeholder 2"/><p:cNvSpPr/><p:nvPr><p:ph type="sldNum" sz="quarter" idx="4"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:fld id="{{B6F15528-21DE-4FAA-801E-634DDDAF4B2B}}" type="slidenum"><a:t>1</a:t></a:fld></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:notes>"#
    )
}

/// Builds a theme part with a complete color scheme and font scheme.
pub fn theme(name: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><a:theme xmlns:a="{DRAWING_NAMESPACE}" name="{name}"><a:themeElements><a:clrScheme name="Office"><a:dk1><a:sysClr val="windowText" lastClr="000000"/></a:dk1><a:lt1><a:sysClr val="window" lastClr="FFFFFF"/></a:lt1><a:dk2><a:srgbClr val="44546A"/></a:dk2><a:lt2><a:srgbClr val="E7E6E6"/></a:lt2><a:accent1><a:srgbClr val="4472C4"/></a:accent1><a:accent2><a:srgbClr val="ED7D31"/></a:accent2><a:accent3><a:srgbClr val="A5A5A5"/></a:accent3><a:accent4><a:srgbClr val="FFC000"/></a:accent4><a:accent5><a:srgbClr val="5B9BD5"/></a:accent5><a:accent6><a:srgbClr val="70AD47"/></a:accent6><a:hlink><a:srgbClr val="0563C1"/></a:hlink><a:folHlink><a:srgbClr val="954F72"/></a:folHlink></a:clrScheme><a:fontScheme name="Office"><a:majorFont><a:latin typeface="Calibri Light" panose="020F0302020204030204"/><a:ea typeface=""/><a:cs typeface=""/></a:majorFont><a:minorFont><a:latin typeface="Calibri" panose="020F0502020204030204"/><a:ea typeface=""/><a:cs typeface=""/></a:minorFont></a:fontScheme><a:fmtScheme name="Office"><a:fillStyleLst/></a:fmtScheme></a:themeElements></a:theme>"#
    )
}

/// Builds a slide layout part with a name.
pub fn slide_layout(name: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sldLayout xmlns:a="{DRAWING_NAMESPACE}" xmlns:r="{RELATIONSHIP_NAMESPACE}" xmlns:p="{PRESENTATION_NAMESPACE}" type="title"><p:cSld name="{name}"><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld></p:sldLayout>"#
    )
}

/// Builds a slide master part with a name and a solid background.
pub fn slide_master(name: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sldMaster xmlns:a="{DRAWING_NAMESPACE}" xmlns:r="{RELATIONSHIP_NAMESPACE}" xmlns:p="{PRESENTATION_NAMESPACE}"><p:cSld name="{name}"><p:bg><p:bgPr><a:solidFill><a:srgbClr val="1F3864"/></a:solidFill><a:effectLst/></p:bgPr></p:bg><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld></p:sldMaster>"#
    )
}

/// Builds a notes master part with a name.
pub fn notes_master(name: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:notesMaster xmlns:a="{DRAWING_NAMESPACE}" xmlns:r="{RELATIONSHIP_NAMESPACE}" xmlns:p="{PRESENTATION_NAMESPACE}"><p:cSld name="{name}"><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld></p:notesMaster>"#
    )
}

/// An ordered package description.
pub struct Deck {
    main_part: String,
    main_content_type: String,
    presentation_xml: String,
    presentation_rels: Option<String>,
    typed_parts: Vec<(String, String, Vec<u8>)>,
    raw_parts: Vec<(String, Vec<u8>)>,
}

impl Deck {
    /// Starts a package with a presentation part and its relationships part.
    pub fn new(presentation_xml: &str, presentation_rels: &str) -> Self {
        Self {
            main_part: "ppt/presentation.xml".to_owned(),
            main_content_type: PRESENTATION_CONTENT_TYPE.to_owned(),
            presentation_xml: presentation_xml.to_owned(),
            presentation_rels: Some(presentation_rels.to_owned()),
            typed_parts: Vec::new(),
            raw_parts: Vec::new(),
        }
    }

    /// Overrides the presentation part name.
    pub fn main_part(mut self, part: &str) -> Self {
        self.main_part = part.to_owned();
        self
    }

    /// Overrides the presentation main content type.
    pub fn main_content_type(mut self, content_type: &str) -> Self {
        self.main_content_type = content_type.to_owned();
        self
    }

    /// Omits the presentation relationships part entirely.
    pub fn without_relationships(mut self) -> Self {
        self.presentation_rels = None;
        self
    }

    /// Adds a part that also gets a content-type override.
    pub fn part(mut self, name: &str, content_type: &str, contents: &str) -> Self {
        self.typed_parts.push((
            name.to_owned(),
            content_type.to_owned(),
            contents.as_bytes().to_vec(),
        ));
        self
    }

    /// Adds a part without a content-type override.
    pub fn raw_part(mut self, name: &str, contents: &[u8]) -> Self {
        self.raw_parts.push((name.to_owned(), contents.to_vec()));
        self
    }

    /// Adds a relationships part for a part already added.
    pub fn relationships_for(mut self, part: &str, relationships: &str) -> Self {
        self.raw_parts.push((
            relationships_part_name(part),
            relationships.as_bytes().to_vec(),
        ));
        self
    }

    /// Zips the package.
    pub fn build(&self) -> Vec<u8> {
        let mut overrides = vec![(self.main_part.as_str(), self.main_content_type.as_str())];
        for (name, content_type, _) in &self.typed_parts {
            overrides.push((name.as_str(), content_type.as_str()));
        }
        let content_types = content_types(&overrides);
        let mut entries: Vec<(String, Vec<u8>)> = vec![
            ("[Content_Types].xml".to_owned(), content_types.into_bytes()),
            (
                "_rels/.rels".to_owned(),
                root_relationships(&self.main_part).into_bytes(),
            ),
            (
                self.main_part.clone(),
                self.presentation_xml.clone().into_bytes(),
            ),
        ];
        if let Some(rels) = &self.presentation_rels {
            entries.push((
                relationships_part_name(&self.main_part),
                rels.clone().into_bytes(),
            ));
        }
        for (name, _, contents) in &self.typed_parts {
            entries.push((name.clone(), contents.clone()));
        }
        for (name, contents) in &self.raw_parts {
            entries.push((name.clone(), contents.clone()));
        }
        let borrowed: Vec<(&str, &[u8])> = entries
            .iter()
            .map(|(name, contents)| (name.as_str(), contents.as_slice()))
            .collect();
        zip_parts(&borrowed)
    }
}
