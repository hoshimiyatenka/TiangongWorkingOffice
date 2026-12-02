//! Coordinate mapping and hit testing against hand-built decks.
//!
//! The numbers here are fixed on purpose. A mapping test that derives its
//! expectation from the code under test proves nothing, so every geometry is
//! written out by hand from the EMU definitions: 1 point is 12700 EMU, and the
//! 16:9 slide is 12192000 x 6858000 EMU, which is 960 x 540 points.

use std::io::{Cursor, Write};

use tiangong_canvas::{
    EMU_PER_POINT, LogicalPoint, Placement, SlideGeometry, SlidePoint, Viewport,
};
use tiangong_pptx::{Emu, import_pptx};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

const PRESENTATION_NAMESPACE: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const DRAWING_NAMESPACE: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const RELATIONSHIP_NAMESPACE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PACKAGE_RELATIONSHIPS_NS: &str =
    "http://schemas.openxmlformats.org/package/2006/relationships";
const CONTENT_TYPES_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const PRESENTATION_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml";
const SLIDE_CONTENT_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.slide+xml";

const WIDE_WIDTH: i64 = 12_192_000;
const WIDE_HEIGHT: i64 = 6_858_000;

/// Builds one deck whose single slide has the given shape tree body.
fn deck(slide_size: Option<(i64, i64)>, body: &str) -> Vec<u8> {
    let slide = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sld xmlns:a="{DRAWING_NAMESPACE}" xmlns:r="{RELATIONSHIP_NAMESPACE}" xmlns:p="{PRESENTATION_NAMESPACE}"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{body}</p:spTree></p:cSld></p:sld>"#
    );
    let size = match slide_size {
        Some((width, height)) => {
            format!(r#"<p:sldSz cx="{width}" cy="{height}" type="screen16x9"/>"#)
        }
        None => String::new(),
    };
    let presentation = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:presentation xmlns:a="{DRAWING_NAMESPACE}" xmlns:r="{RELATIONSHIP_NAMESPACE}" xmlns:p="{PRESENTATION_NAMESPACE}"><p:sldIdLst><p:sldId id="256" r:id="rId2"/></p:sldIdLst>{size}<p:notesSz cx="6858000" cy="9144000"/></p:presentation>"#
    );
    let parts: Vec<(String, Vec<u8>)> = vec![
        (
            "[Content_Types].xml".to_owned(),
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="{CONTENT_TYPES_NS}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/ppt/presentation.xml" ContentType="{PRESENTATION_CONTENT_TYPE}"/><Override PartName="/ppt/slides/slide1.xml" ContentType="{SLIDE_CONTENT_TYPE}"/></Types>"#
            )
            .into_bytes(),
        ),
        (
            "_rels/.rels".to_owned(),
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PACKAGE_RELATIONSHIPS_NS}"><Relationship Id="rId1" Type="{RELATIONSHIP_NAMESPACE}/officeDocument" Target="ppt/presentation.xml"/></Relationships>"#
            )
            .into_bytes(),
        ),
        ("ppt/presentation.xml".to_owned(), presentation.into_bytes()),
        (
            "ppt/_rels/presentation.xml.rels".to_owned(),
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{PACKAGE_RELATIONSHIPS_NS}"><Relationship Id="rId2" Type="{RELATIONSHIP_NAMESPACE}/slide" Target="slides/slide1.xml"/></Relationships>"#
            )
            .into_bytes(),
        ),
        ("ppt/slides/slide1.xml".to_owned(), slide.into_bytes()),
    ];
    let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, contents) in &parts {
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        archive.start_file(name.as_str(), options).unwrap();
        archive.write_all(contents).unwrap();
    }
    archive.finish().unwrap().into_inner()
}

/// Returns a shape with an explicit transform.
fn shape(id: u32, x: i64, y: i64, width: i64, height: i64, rotation: Option<i32>) -> String {
    let rotation = rotation.map_or_else(String::new, |value| format!(r#" rot="{value}""#));
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="Shape {id}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm{rotation}><a:off x="{x}" y="{y}"/><a:ext cx="{width}" cy="{height}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:p><a:r><a:t>shape {id}</a:t></a:r></a:p></p:txBody></p:sp>"#
    )
}

/// Returns a placeholder with no transform, which inherits its geometry.
fn inherited_placeholder(id: u32) -> String {
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="Title {id}"/><p:cNvSpPr/><p:nvPr><p:ph type="title"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:p><a:r><a:t>title</a:t></a:r></a:p></p:txBody></p:sp>"#
    )
}

/// Returns a group with its own transform and a child coordinate space.
///
/// The two rectangles are passed as tuples so the helper stays readable: the
/// first is the group's box on the slide, the second is the space its children
/// are expressed in.
fn group(
    id: u32,
    frame: (i64, i64, i64, i64),
    child_space: ((i64, i64), (i64, i64)),
    children: &str,
) -> String {
    let (x, y, width, height) = frame;
    let (child_offset, child_extent) = child_space;
    let (child_x, child_y) = child_offset;
    let (child_width, child_height) = child_extent;
    format!(
        r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="{id}" name="Group {id}"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{width}" cy="{height}"/><a:chOff x="{child_x}" y="{child_y}"/><a:chExt cx="{child_width}" cy="{child_height}"/></a:xfrm></p:grpSpPr>{children}</p:grpSp>"#
    )
}

fn geometry(body: &str) -> SlideGeometry {
    let bytes = deck(Some((WIDE_WIDTH, WIDE_HEIGHT)), body);
    let imported = import_pptx(Cursor::new(bytes)).expect("the deck imports");
    let presentation = imported.presentation();
    let slide = presentation.slide(0).expect("the deck has one slide");
    SlideGeometry::new(presentation, slide).expect("the slide size is declared")
}

/// Returns the id path of the first placed shape as an owned vector.
fn path_of(geometry: &SlideGeometry, index: usize) -> Vec<String> {
    geometry.shapes()[index].path().to_vec()
}

// ---------------------------------------------------------------------------
// Step one and two: EMU -> slide space -> logical space
// ---------------------------------------------------------------------------

#[test]
fn a_declared_transform_maps_from_emu_to_points_at_unit_scale() {
    // 1219200 EMU is 96 points, and 2438400 EMU is 192 points.
    let geometry = geometry(&shape(2, 1_219_200, 685_800, 2_438_400, 1_371_600, None));
    assert_eq!(geometry.shapes().len(), 1);
    let placement = geometry.shapes()[0].placement();
    let rect = placement.rect().expect("the transform is declared");
    assert_eq!(
        rect.origin(),
        SlidePoint::new(Emu::new(1_219_200), Emu::new(685_800))
    );
    assert_eq!(rect.size().width(), Emu::new(2_438_400));
    assert_eq!(rect.size().height(), Emu::new(1_371_600));

    let viewport = Viewport::new(1.0).expect("a unit scale is valid");
    let logical = rect.to_logical(viewport.scale());
    assert_eq!(logical.x(), 96.0);
    assert_eq!(logical.y(), 54.0);
    assert_eq!(logical.width(), 192.0);
    assert_eq!(logical.height(), 108.0);
}

#[test]
fn the_slide_size_converts_to_the_expected_point_extent() {
    let geometry = geometry(&shape(2, 0, 0, 1_000_000, 1_000_000, None));
    assert_eq!(geometry.size().width(), Emu::new(WIDE_WIDTH));
    assert_eq!(geometry.size().height(), Emu::new(WIDE_HEIGHT));

    let viewport = Viewport::new(1.0).expect("a unit scale is valid");
    let (width, height) = viewport.logical_size(geometry.size());
    assert_eq!(width, 960.0);
    assert_eq!(height, 540.0);
}

#[test]
fn zooming_out_halves_the_logical_extent() {
    let geometry = geometry(&shape(2, 1_219_200, 685_800, 2_438_400, 1_371_600, None));
    let rect = geometry.shapes()[0]
        .placement()
        .rect()
        .expect("the transform is declared");
    // A scale of 2 draws the slide at half its point size, so the same EMU
    // rectangle occupies half the logical extent.
    let viewport = Viewport::new(2.0).expect("a positive scale is valid");
    let logical = rect.to_logical(viewport.scale());
    assert_eq!(logical.x(), 48.0);
    assert_eq!(logical.y(), 27.0);
    assert_eq!(logical.width(), 96.0);
    assert_eq!(logical.height(), 54.0);
}

#[test]
fn a_point_survives_the_round_trip_through_logical_space() {
    let viewport = Viewport::new(1.5).expect("a positive scale is valid");
    let original = SlidePoint::new(Emu::new(1_219_200), Emu::new(685_800));
    let logical = viewport.to_logical(original);
    assert_eq!(logical, LogicalPoint::new(64.0, 36.0));
    let back = viewport.to_slide(logical);
    assert_eq!(back, original);
}

#[test]
fn a_nonsense_scale_is_refused_rather_than_producing_a_mirrored_canvas() {
    for scale in [0.0_f64, -1.0, f64::NAN, f64::INFINITY] {
        let error = Viewport::new(scale).expect_err("the scale is invalid");
        assert!(error.to_string().contains("not a positive finite number"));
    }
}

// ---------------------------------------------------------------------------
// Step two, the group case: child space to parent space by scaling
// ---------------------------------------------------------------------------

#[test]
fn a_grouped_child_is_scaled_into_the_group_and_then_translated() {
    // The group's own box is 100 EMU at 100 EMU, 2000 by 1000 EMU; its child
    // space is 1000 by 500 EMU. That is a scale of 2 in both axes. A child at
    // (250, 125) in child space therefore lands at (100 + 250 * 2,
    // 100 + 125 * 2) = (600, 350) in slide space.
    let body = group(
        3,
        (100, 100, 2000, 1000),
        ((0, 0), (1000, 500)),
        &shape(2, 250, 125, 100, 50, None),
    );
    let geometry = geometry(&body);
    assert_eq!(
        geometry.shapes().len(),
        1,
        "the group itself is not a hit target"
    );
    assert_eq!(path_of(&geometry, 0), vec!["3".to_owned(), "2".to_owned()]);
    let rect = geometry.shapes()[0]
        .placement()
        .rect()
        .expect("the child transform is declared");
    assert_eq!(rect.origin().x(), Emu::new(600));
    assert_eq!(rect.origin().y(), Emu::new(350));
    assert_eq!(rect.size().width(), Emu::new(200));
    assert_eq!(rect.size().height(), Emu::new(100));
}

#[test]
fn a_group_without_a_child_space_cannot_place_its_children() {
    // A group that omits `a:chOff`/`a:chExt` gives no basis for interpreting a
    // child's offset, so guessing the group's offset would be wrong. The shape
    // reports itself as inherited instead of being placed at a made-up point.
    let body = r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="3" name="Group 3"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="100" y="100"/><a:ext cx="2000" cy="1000"/></a:xfrm></p:grpSpPr><p:sp><p:nvSpPr><p:cNvPr id="2" name="Shape 2"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="250" y="125"/><a:ext cx="100" cy="50"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:p><a:r><a:t>shape</a:t></a:r></a:p></p:txBody></p:sp></p:grpSp>"#.to_owned();
    let geometry = geometry(&body);
    assert_eq!(geometry.shapes().len(), 1);
    assert_eq!(geometry.shapes()[0].placement(), Placement::Inherited);
}

// ---------------------------------------------------------------------------
// Hit testing
// ---------------------------------------------------------------------------

#[test]
fn the_topmost_shape_wins_where_two_shapes_overlap() {
    // Shape 2 covers 0..192 by 0..108 points; shape 4 covers 48..240 by
    // 27..135 points, so the second straddles the first.
    let body = format!(
        "{}{}",
        shape(2, 0, 0, 2_438_400, 1_371_600, None),
        shape(4, 609_600, 342_900, 2_438_400, 1_371_600, None)
    );
    let geometry = geometry(&body);

    // The overlap region answers with the later shape, which paints over the
    // earlier one.
    let overlap = SlidePoint::new(Emu::new(1_219_200), Emu::new(685_800));
    let hit = geometry.hit_test(overlap).expect("the overlap hits");
    assert_eq!(hit.path(), ["4"]);

    // Outside the overlap, each shape answers for itself.
    let only_first = SlidePoint::new(Emu::new(100), Emu::new(100));
    assert_eq!(
        geometry
            .hit_test(only_first)
            .expect("the first hits")
            .path(),
        ["2"]
    );
    let only_second = SlidePoint::new(Emu::new(2_900_000), Emu::new(1_600_000));
    assert_eq!(
        geometry
            .hit_test(only_second)
            .expect("the second hits")
            .path(),
        ["4"]
    );
}

#[test]
fn an_empty_point_misses_everything() {
    let geometry = geometry(&shape(2, 0, 0, 2_438_400, 1_371_600, None));
    let outside = SlidePoint::new(Emu::new(2_500_000), Emu::new(1_400_000));
    assert!(geometry.hit_test(outside).is_none());
}

#[test]
fn the_right_and_bottom_edges_are_exclusive() {
    // Two shapes sharing the vertical edge at 2_438_400 EMU must not both
    // claim a point on that edge.
    let body = format!(
        "{}{}",
        shape(2, 0, 0, 2_438_400, 1_371_600, None),
        shape(4, 2_438_400, 0, 2_438_400, 1_371_600, None)
    );
    let geometry = geometry(&body);
    let edge = SlidePoint::new(Emu::new(2_438_400), Emu::new(685_800));
    // The edge belongs to the shape that starts there.
    assert_eq!(
        geometry.hit_test(edge).expect("the edge hits").path(),
        ["4"]
    );
    let left_of_edge = SlidePoint::new(Emu::new(2_438_399), Emu::new(685_800));
    assert_eq!(
        geometry
            .hit_test(left_of_edge)
            .expect("the inside hits")
            .path(),
        ["2"]
    );
}

#[test]
fn an_inherited_placeholder_never_hits() {
    // A layout placeholder has no transform on the slide, so its position is
    // not knowable from the slide part. It must not swallow clicks anywhere.
    let body = format!(
        "{}{}",
        inherited_placeholder(2),
        shape(4, 0, 0, 2_438_400, 1_371_600, None)
    );
    let geometry = geometry(&body);
    assert_eq!(geometry.shapes().len(), 2);
    assert_eq!(geometry.shapes()[0].placement(), Placement::Inherited);
    assert!(geometry.shapes()[1].placement().rect().is_some());

    let anywhere = SlidePoint::new(Emu::new(1_219_200), Emu::new(685_800));
    assert_eq!(
        geometry.hit_test(anywhere).expect("the shape hits").path(),
        ["4"]
    );
}

#[test]
fn a_grouped_shape_is_hit_through_its_resolved_geometry() {
    let body = group(
        3,
        (100, 100, 2000, 1000),
        ((0, 0), (1000, 500)),
        &shape(2, 250, 125, 100, 50, None),
    );
    let geometry = geometry(&body);
    // The child occupies 600..800 by 350..400 in slide space after scaling.
    let inside = SlidePoint::new(Emu::new(700), Emu::new(375));
    let hit = geometry.hit_test(inside).expect("the child hits");
    assert_eq!(hit.path(), ["3", "2"]);
    let outside_child = SlidePoint::new(Emu::new(150), Emu::new(150));
    assert!(geometry.hit_test(outside_child).is_none());
}

#[test]
fn a_rotation_is_reported_verbatim_and_not_applied() {
    // Rotation is stored in 1/60000 of a degree. The canvas reports it so a
    // renderer can rotate the box, but hit testing stays axis-aligned: an
    // unrotated rectangle is the documented contract, not an approximation.
    let body = shape(2, 0, 0, 2_438_400, 1_371_600, Some(2_700_000));
    let geometry = geometry(&body);
    assert_eq!(geometry.shapes()[0].rotation(), Some(2_700_000));
    let corner = SlidePoint::new(Emu::new(100), Emu::new(100));
    assert_eq!(
        geometry.hit_test(corner).expect("the box hits").path(),
        ["2"]
    );
}

// ---------------------------------------------------------------------------
// Slide size fallback
// ---------------------------------------------------------------------------

#[test]
fn a_presentation_without_a_slide_size_falls_back_to_the_office_default() {
    let bytes = deck(None, &shape(2, 0, 0, 2_438_400, 1_371_600, None));
    let imported = import_pptx(Cursor::new(bytes)).expect("the deck imports");
    let presentation = imported.presentation();
    let slide = presentation.slide(0).expect("the deck has one slide");
    let geometry = SlideGeometry::new(presentation, slide).expect("a fallback size is used");
    // The fallback is 10 by 7.5 inches: 9144000 by 6858000 EMU.
    assert_eq!(geometry.size().width(), Emu::new(9_144_000));
    assert_eq!(geometry.size().height(), Emu::new(6_858_000));
}

#[test]
fn the_emu_per_point_constant_matches_drawingml() {
    assert_eq!(EMU_PER_POINT, 12_700);
    // A 16:9 slide is 960 by 540 points, so the declared 12192000 by 6858000
    // EMU divides exactly by the constant.
    assert_eq!(WIDE_WIDTH / EMU_PER_POINT, 960);
    assert_eq!(WIDE_HEIGHT / EMU_PER_POINT, 540);
}

#[test]
fn a_slide_keeps_its_index_and_shape_paths_are_addressable() {
    let body = format!(
        "{}{}",
        shape(2, 0, 0, 100, 100, None),
        shape(4, 500, 500, 100, 100, None)
    );
    let geometry = geometry(&body);
    assert_eq!(geometry.index(), 0);
    let second = geometry
        .shape(&["4".to_owned()])
        .expect("the second is addressable");
    assert_eq!(second.path(), ["4"]);
    assert!(geometry.shape(&["9".to_owned()]).is_none());
    // The archive helper is unused here; it documents what the fixture builds.
    assert_eq!(
        part_names(&deck(Some((WIDE_WIDTH, WIDE_HEIGHT)), &body)).len(),
        5
    );
}

/// Lists the part names of a package, so a fixture change is visible.
fn part_names(package: &[u8]) -> Vec<String> {
    let archive = ZipArchive::new(Cursor::new(package.to_vec())).expect("a readable archive");
    archive
        .file_names()
        .map(|name| name.expect("a readable central directory").to_string())
        .collect()
}
