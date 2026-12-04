// core/msx-svg-import/src/tests.rs
use super::*;
use msx_ast::{Def, FontStyle, FontWeight, TextAnchor, TextDecoration};

fn imp(svg: &str) -> Imported {
    import_svg(svg).unwrap_or_else(|e| panic!("import failed: {e}"))
}

/// An SVG document whose canvas is 100 by 100 with no viewBox.
fn doc(body: &str) -> String {
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="100" height="100">{body}</svg>"#)
}

fn rect(e: &Element) -> &Rect {
    match e {
        Element::Rect(r) => r,
        other => panic!("expected a rect, got {other:?}"),
    }
}

fn fill(style: &Style) -> Color {
    match &style.fill {
        Some(Paint::Color(c)) => *c,
        other => panic!("expected a solid fill, got {other:?}"),
    }
}

fn stroke(style: &Style) -> Color {
    match &style.stroke {
        Some(Paint::Color(c)) => *c,
        other => panic!("expected a solid stroke, got {other:?}"),
    }
}

fn has_warning(i: &Imported, needle: &str) -> bool {
    i.warnings.iter().any(|w| w.contains(needle))
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

// ── Shapes and style ─────────────────────────────────────────────────────────

#[test]
fn basic_shapes_get_explicit_styles() {
    let i = imp(&doc(
        r##"<rect x="1" y="2" width="30" height="40" fill="#ff0000" stroke="#0000ff" stroke-width="2"/>
            <circle cx="50" cy="50" r="10"/>
            <ellipse cx="20" cy="20" rx="8" ry="4" fill="none"/>
            <line x1="0" y1="0" x2="10" y2="10" stroke="#000000" fill="#ff0000"/>"##,
    ));
    let els = &i.scene.elements;
    assert_eq!(els.len(), 4);
    let r = rect(&els[0]);
    assert_eq!((r.x, r.y, r.width, r.height), (1.0, 2.0, 30.0, 40.0));
    assert_eq!(fill(&r.style), Color::rgb(255, 0, 0));
    assert_eq!(stroke(&r.style), Color::rgb(0, 0, 255));
    assert_eq!(r.style.stroke_width, Some(2.0));
    let Element::Circle(c) = &els[1] else { panic!("circle") };
    assert_eq!(fill(&c.style), Color::BLACK, "SVG default fill is black");
    assert_eq!(c.style.stroke, Some(Paint::None));
    let Element::Ellipse(e) = &els[2] else { panic!("ellipse") };
    assert_eq!(e.style.fill, Some(Paint::None));
    let Element::Line(l) = &els[3] else { panic!("line") };
    assert_eq!(l.style.fill, Some(Paint::None), "a line never has a fill");
}

#[test]
fn style_is_inherited_through_groups_and_plain_groups_vanish() {
    let i = imp(&doc(
        r##"<g fill="#ff0000" stroke="#00ff00" stroke-width="3">
              <rect width="10" height="10"/>
              <g stroke="#0000ff"><circle r="5"/></g>
            </g>"##,
    ));
    let els = &i.scene.elements;
    assert_eq!(els.len(), 2, "groups with no transform, id or opacity are flattened");
    let r = rect(&els[0]);
    assert_eq!((fill(&r.style), stroke(&r.style), r.style.stroke_width), (Color::rgb(255, 0, 0), Color::rgb(0, 255, 0), Some(3.0)));
    let Element::Circle(c) = &els[1] else { panic!("circle") };
    assert_eq!((fill(&c.style), stroke(&c.style), c.style.stroke_width), (Color::rgb(255, 0, 0), Color::rgb(0, 0, 255), Some(3.0)));
}

#[test]
fn group_transform_and_id_survive_and_group_opacity_becomes_a_layer() {
    let i = imp(&doc(
        r#"<g id="a" transform="translate(5 6)"><rect width="1" height="1"/></g>
           <g opacity="0.5"><rect width="1" height="1"/><rect width="2" height="2"/></g>
           <rect width="3" height="3" opacity="0.25"/>"#,
    ));
    let els = &i.scene.elements;
    let Element::Group(g) = &els[0] else { panic!("group") };
    assert_eq!(g.id.as_deref(), Some("a"));
    assert!(matches!(g.transform, Some(Transform::Translate { x, y }) if x == 5.0 && y == 6.0));
    let Element::Layer(l) = &els[1] else { panic!("a group with opacity is an isolated layer") };
    assert_eq!((l.opacity, l.children.len()), (0.5, 2));
    assert_eq!(rect(&els[2]).style.opacity, Some(0.25), "a shape's own opacity stays on the shape");
}

#[test]
fn css_cascade_order() {
    let i = imp(&doc(
        r##"<style>.a{fill:#00ff00} #x{fill:#0000ff} rect{fill:#ffff00} .imp{fill:#123456 !important}</style>
            <rect id="x" class="a" fill="#ff0000" width="1" height="1"/>
            <rect class="a" fill="#ff0000" width="1" height="1"/>
            <rect class="a" style="fill:#ff00ff" width="1" height="1"/>
            <rect class="imp" style="fill:#ff00ff" width="1" height="1"/>
            <rect fill="#ff0000" width="1" height="1"/>"##,
    ));
    let f: Vec<Color> = i.scene.elements.iter().map(|e| fill(&rect(e).style)).collect();
    assert_eq!(f[0], Color::rgb(0, 0, 255), "id rule beats class rule and attribute");
    assert_eq!(f[1], Color::rgb(0, 255, 0), "class rule beats the presentation attribute");
    assert_eq!(f[2], Color::rgb(255, 0, 255), "inline style beats rules");
    assert_eq!(f[3], Color::rgb(0x12, 0x34, 0x56), "!important beats inline style");
    assert_eq!(f[4], Color::rgb(255, 255, 0), "a type rule beats the presentation attribute");
}

#[test]
fn style_element_may_be_cdata() {
    let i = imp(&doc("<style type=\"text/css\"><![CDATA[ .k { fill: #010203; } ]]></style><rect class=\"k\" width=\"1\" height=\"1\"/>"));
    assert_eq!(fill(&rect(&i.scene.elements[0]).style), Color::rgb(1, 2, 3));
}

#[test]
fn unsupported_selectors_are_reported_not_misapplied() {
    let i = imp(&doc("<style>rect:hover { fill: #ff0000 } g + g { fill: #ff0000 }</style><g><rect width=\"1\" height=\"1\"/></g>"));
    assert!(has_warning(&i, "rect:hover") && has_warning(&i, "g + g"), "{:?}", i.warnings);
    assert_eq!(fill(&rect(&i.scene.elements[0]).style), Color::BLACK);
}

#[test]
fn descendant_child_and_attribute_selectors_apply() {
    let i = imp(&doc(r##"<style>g rect { fill: #ff0000 } svg > rect { fill: #00ff00 } [data-k] { stroke: #0000ff } g > rect:first-child { opacity: .5 }</style>
        <g><rect width="1" height="1"/></g><rect width="1" height="1" data-k="x"/>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let first = rect(&i.scene.elements[0]);
    assert_eq!(first.style.opacity, Some(0.5), ":first-child applied");
    assert_eq!(fill(&first.style), Color::rgb(255, 0, 0), "descendant selector");
    let second = rect(&i.scene.elements[1]);
    assert_eq!(fill(&second.style), Color::rgb(0, 255, 0), "child selector");
    assert_eq!(second.style.stroke, Some(Paint::Color(Color::rgb(0, 0, 255))), "attribute selector");
}

#[test]
fn fill_and_stroke_opacity_are_folded_into_alpha() {
    let i = imp(&doc(r##"<rect width="1" height="1" fill="#ff0000" fill-opacity="0.5" stroke="#0000ff" stroke-opacity="0.25"/>"##));
    let s = &rect(&i.scene.elements[0]).style;
    assert_eq!(fill(s), Color::rgba(255, 0, 0, 128));
    assert_eq!(stroke(s), Color::rgba(0, 0, 255, 64));
    assert!(s.fill_opacity.is_none() && s.stroke_opacity.is_none(), "the raster renderers ignore these keys, so none are written");
}

#[test]
fn current_color_uses_the_color_property() {
    let i = imp(&doc(r##"<g color="#00ff00"><rect width="1" height="1" fill="currentColor" stroke="currentColor"/></g>"##));
    let s = &rect(&i.scene.elements[0]).style;
    assert_eq!((fill(s), stroke(s)), (Color::rgb(0, 255, 0), Color::rgb(0, 255, 0)));
}

#[test]
fn stroke_details_are_written_only_when_not_default() {
    let i = imp(&doc(
        r##"<rect width="1" height="1" stroke="#000" stroke-linecap="round" stroke-linejoin="bevel" stroke-miterlimit="2" stroke-dasharray="4 2" stroke-dashoffset="1" fill-rule="evenodd"/>
            <rect width="1" height="1" stroke="#000"/>"##,
    ));
    let s = &rect(&i.scene.elements[0]).style;
    assert_eq!(s.stroke_linecap, Some(msx_ast::LineCap::Round));
    assert_eq!(s.stroke_linejoin, Some(msx_ast::LineJoin::Bevel));
    assert_eq!(s.stroke_miterlimit, Some(2.0));
    assert_eq!(s.stroke_dasharray, Some(vec![4.0, 2.0]));
    assert_eq!(s.stroke_dashoffset, Some(1.0));
    assert_eq!(s.fill_rule, Some(msx_ast::FillRule::EvenOdd));
    let plain = &rect(&i.scene.elements[1]).style;
    assert!(plain.stroke_linecap.is_none() && plain.stroke_linejoin.is_none() && plain.stroke_dasharray.is_none() && plain.fill_rule.is_none());
}

#[test]
fn rect_corner_radius_rules() {
    let i = imp(&doc(
        r#"<rect width="20" height="10" rx="3"/>
           <rect width="20" height="10" ry="4"/>
           <rect width="20" height="10" rx="50"/>
           <rect width="20" height="10"/>
           <rect width="0" height="10"/>"#,
    ));
    assert_eq!(i.scene.elements.len(), 4, "a zero-width rect is not drawn");
    let r = |n: usize| (rect(&i.scene.elements[n]).rx, rect(&i.scene.elements[n]).ry);
    assert_eq!(r(0), (Some(3.0), Some(3.0)));
    assert_eq!(r(1), (Some(4.0), Some(4.0)));
    assert_eq!(r(2), (Some(10.0), Some(5.0)), "radii clamp to half the size");
    assert_eq!(r(3), (None, None));
}

#[test]
fn polylines_polygons_and_odd_coordinates() {
    let i = imp(&doc(r#"<polygon points="0,0 10,0 5,10"/><polyline points="0 0 10 10 5"/><polyline points="1 1"/>"#));
    assert_eq!(i.scene.elements.len(), 2, "a one-point polyline is not drawn");
    let Element::Polygon(p) = &i.scene.elements[0] else { panic!("polygon") };
    assert!(p.closed && p.points.len() == 3);
    let Element::Polyline(l) = &i.scene.elements[1] else { panic!("polyline") };
    assert!(!l.closed && l.points.len() == 2);
    assert!(has_warning(&i, "odd number of coordinates"));
}

#[test]
fn paths_are_normalized_and_broken_paths_draw_up_to_the_error() {
    let i = imp(&doc(r#"<path d="M0.5.5L10 10"/><path d="M 0 0 L 10 10 L 5"/><path d="nonsense"/>"#));
    assert_eq!(i.scene.elements.len(), 2);
    let Element::Path(p) = &i.scene.elements[0] else { panic!("path") };
    assert_eq!(p.d_raw, "M 0.5 0.5 L 10 10");
    assert_eq!(p.commands.len(), 2);
    let Element::Path(q) = &i.scene.elements[1] else { panic!("path") };
    assert_eq!(q.commands.len(), 2);
    assert!(has_warning(&i, "path data error"));
}

// ── Visibility ───────────────────────────────────────────────────────────────

#[test]
fn display_none_and_visibility_hidden() {
    let i = imp(&doc(
        r#"<rect display="none" width="1" height="1"/>
           <g style="display:none"><rect width="1" height="1"/></g>
           <rect visibility="hidden" width="1" height="1"/>
           <g visibility="hidden"><rect id="shown" visibility="visible" width="1" height="1"/></g>"#,
    ));
    assert_eq!(i.scene.elements.len(), 1);
    assert_eq!(rect(&i.scene.elements[0]).id.as_deref(), Some("shown"));
}

#[test]
fn foreign_namespaces_and_metadata_are_ignored() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:sodipodi="http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd" xmlns:inkscape="http://www.inkscape.org/namespaces/inkscape" width="10" height="10">
        <sodipodi:namedview inkscape:zoom="2"/><metadata><x/></metadata><title>t</title><desc>d</desc>
        <rect width="1" height="1"/></svg>"##;
    let i = imp(svg);
    assert_eq!(i.scene.elements.len(), 1);
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
}

#[test]
fn unsupported_features_are_reported() {
    let i = imp(&doc(
        r##"<rect width="1" height="1" clip-path="url(#c)"/>
            <filter id="f"><feImage/></filter><rect width="1" height="1" filter="url(#f)"/>
            <rect width="1" height="1" mask="url(#m)"/>
            <foreignObject width="5" height="5"/>
            <pattern id="p"/><rect width="1" height="1" fill="url(#p)"/>"##,
    ));
    for needle in ["clip path", "filter", "mask", "<foreignObject"] {
        assert!(has_warning(&i, needle), "missing a warning about {needle}: {:?}", i.warnings);
    }
    assert_eq!(i.scene.elements.len(), 4, "shapes are still imported, the foreignObject is not");
}

// ── use, symbol, nested svg ──────────────────────────────────────────────────

#[test]
fn use_is_expanded_with_the_style_of_the_use() {
    let i = imp(&doc(
        r##"<defs><rect id="r" width="10" height="10"/></defs>
            <use href="#r" x="20" fill="#ff0000"/>
            <rect id="r2" width="1" height="1"/><use xlink:href="#r2" y="5"/>"##,
    ));
    let els = &i.scene.elements;
    let Element::Group(g) = &els[0] else { panic!("an expanded use is a group") };
    assert!(matches!(g.transform, Some(Transform::Translate { x, y }) if x == 20.0 && y == 0.0));
    let inner = rect(&g.children[0]);
    assert_eq!(fill(&inner.style), Color::rgb(255, 0, 0), "the instance inherits from the use, not from where it was defined");
    assert!(inner.id.is_none(), "ids are not copied onto instances");
    assert_eq!(rect(&els[1]).id.as_deref(), Some("r2"), "the original keeps its id");
    let Element::Group(g2) = &els[2] else { panic!("group") };
    assert!(rect(&g2.children[0]).id.is_none());
}

#[test]
fn use_of_a_symbol_applies_its_viewbox() {
    let i = imp(&doc(r##"<symbol id="s" viewBox="0 0 10 10"><rect width="10" height="10"/></symbol><use href="#s" x="5" width="50" height="50"/>"##));
    let Element::Group(outer) = &i.scene.elements[0] else { panic!("group") };
    assert!(matches!(outer.transform, Some(Transform::Translate { x, .. }) if x == 5.0));
    let Element::Group(inner) = &outer.children[0] else { panic!("the symbol viewBox group") };
    assert!(matches!(inner.transform, Some(Transform::Scale { x, y }) if x == 5.0 && y == 5.0));
}

#[test]
fn a_use_that_refers_to_itself_is_skipped_and_the_rest_still_draws() {
    let i = imp(&doc(r##"<g id="g"><use href="#g"/><rect width="1" height="1"/></g>"##));
    assert!(has_warning(&i, "refers back to itself"));
    assert_eq!(i.scene.elements.len(), 1, "the rect is drawn once, not once per level of recursion");
}

#[test]
fn indirectly_recursive_uses_terminate() {
    let i = imp(&doc(
        r##"<g id="a"><use href="#b"/><rect width="1" height="1"/></g>
            <g id="b"><use href="#a"/><use href="#a"/><rect width="2" height="2"/></g>
            <use href="#a"/>"##,
    ));
    assert!(has_warning(&i, "refers back to itself"));
    assert!(i.scene.elements.len() < 50, "got {}", i.scene.elements.len());
}

#[test]
fn an_exponential_chain_of_uses_is_cut_off() {
    // 12 uses per level over 6 levels would be about 3 million shapes.
    let mut body = String::from(r#"<g id="l0"><rect width="1" height="1"/></g>"#);
    for level in 1..=6 {
        let uses: String = (0..12).map(|_| format!(r##"<use href="#l{}"/>"##, level - 1)).collect();
        body.push_str(&format!(r#"<g id="l{level}">{uses}</g>"#));
    }
    body.push_str(r##"<use href="#l6"/>"##);
    let started = std::time::Instant::now();
    let i = imp(&doc(&body));
    assert!(has_warning(&i, "more than"), "{:?}", i.warnings);
    assert!(started.elapsed().as_secs() < 20, "the cutoff must keep this fast, took {:?}", started.elapsed());
    fn count(els: &[Element]) -> usize {
        els.iter()
            .map(|e| match e {
                Element::Group(g) => count(&g.children),
                Element::Layer(l) => count(&l.children),
                _ => 1,
            })
            .sum()
    }
    assert!(count(&i.scene.elements) <= 200_001);
}

#[test]
fn a_use_of_a_missing_target_is_reported() {
    let i = imp(&doc(r##"<use href="#nothing"/>"##));
    assert!(i.scene.elements.is_empty());
    assert!(has_warning(&i, "#nothing"));
}

#[test]
fn nested_svg_and_switch() {
    let i = imp(&doc(
        r#"<svg x="10" y="20" width="50" height="50" viewBox="0 0 5 5"><rect width="5" height="5"/></svg>
           <switch><rect id="a" width="1" height="1"/><rect id="b" width="1" height="1"/></switch>"#,
    ));
    let Element::Group(g) = &i.scene.elements[0] else { panic!("nested svg group") };
    let Some(Transform::Multiple(t)) = &g.transform else { panic!("translate then scale") };
    assert!(matches!(t[0], Transform::Translate { x, y } if x == 10.0 && y == 20.0));
    assert!(matches!(t[1], Transform::Scale { x, y } if x == 10.0 && y == 10.0));
    assert!(!has_warning(&i, "clipping"), "content that fits needs no clip: {:?}", i.warnings);
    assert_eq!(i.scene.elements.len(), 2, "switch draws only its first child");
    assert_eq!(rect(&i.scene.elements[1]).id.as_deref(), Some("a"));
}

// ── Canvas and viewBox ───────────────────────────────────────────────────────

fn root(attrs: &str) -> Imported {
    imp(&format!(r#"<svg xmlns="http://www.w3.org/2000/svg" {attrs}><rect width="1" height="1"/></svg>"#))
}

#[test]
fn canvas_size_rules() {
    let c = |i: &Imported| (i.scene.canvas.width, i.scene.canvas.height);
    assert_eq!(c(&root(r#"width="48" height="48" viewBox="0 0 24 24""#)), (48.0, 48.0));
    assert_eq!(c(&root(r#"viewBox="0 0 24 12""#)), (24.0, 12.0));
    assert_eq!(c(&root(r#"width="48" viewBox="0 0 24 12""#)), (48.0, 24.0), "a missing height follows the viewBox aspect");
    assert_eq!(c(&root(r#"height="10" viewBox="0 0 20 10""#)), (20.0, 10.0));
    assert_eq!(c(&root(r#"width="1in" height="72pt""#)), (96.0, 96.0));
    let none = root("");
    assert_eq!(c(&none), (1.0, 1.0), "without any size the canvas is the extent of the content");
    assert!(has_warning(&none, "extent of its content"));
    let empty = imp(r#"<svg xmlns="http://www.w3.org/2000/svg"></svg>"#);
    assert_eq!((empty.scene.canvas.width, empty.scene.canvas.height), (300.0, 150.0));
    assert!(has_warning(&empty, "300 by 150"));
    let one = root(r#"width="40""#);
    assert_eq!((one.scene.canvas.width, one.scene.canvas.height), (40.0, 150.0), "one given side keeps the 300 by 150 fallback");
    for bad in [r#"width="-50" height="-100""#, r#"width="0" height="0""#] {
        assert_eq!(c(&root(bad)), (1.0, 1.0), "{bad}");
    }
    let wide = imp(r#"<svg xmlns="http://www.w3.org/2000/svg"><rect x="20" y="20" width="160.4" height="60"/></svg>"#);
    assert_eq!((wide.scene.canvas.width, wide.scene.canvas.height), (181.0, 80.0));
    assert_eq!(root(r#"width="100%" height="100%" viewBox="0 0 8 8""#).scene.canvas.width, 8.0);
}

#[test]
fn background_is_transparent_and_no_viewbox_block_is_written() {
    let i = root(r#"width="10" height="10" viewBox="0 0 5 5""#);
    assert_eq!(i.scene.canvas.background, Color::rgba(0, 0, 0, 0));
    assert!(i.scene.canvas.viewbox.is_none(), "the mapping is baked into a transform instead");
}

#[test]
fn viewbox_is_baked_into_one_wrapper_transform() {
    let i = root(r#"width="48" height="48" viewBox="0 0 24 24""#);
    let Element::Group(g) = &i.scene.elements[0] else { panic!("wrapper group") };
    assert!(matches!(g.transform, Some(Transform::Scale { x, y }) if x == 2.0 && y == 2.0));
    assert_eq!(root(r#"width="24" height="24" viewBox="0 0 24 24""#).scene.elements.len(), 1);
    assert!(matches!(root(r#"width="24" height="24" viewBox="0 0 24 24""#).scene.elements[0], Element::Rect(_)), "an identity mapping adds no wrapper");
}

#[test]
fn preserve_aspect_ratio_alignment_and_slice() {
    // 10x10 box into 100x50: meet scales by 5 and centers horizontally.
    let meet = root(r#"width="100" height="50" viewBox="0 0 10 10""#);
    let Element::Group(g) = &meet.scene.elements[0] else { panic!("group") };
    let Some(Transform::Multiple(t)) = &g.transform else { panic!("translate and scale") };
    assert!(matches!(t[0], Transform::Translate { x, y } if close(x, 25.0) && close(y, 0.0)));
    assert!(matches!(t[1], Transform::Scale { x, .. } if close(x, 5.0)));

    let slice = root(r#"width="100" height="50" viewBox="0 0 10 10" preserveAspectRatio="xMinYMin slice""#);
    let Element::Group(g) = &slice.scene.elements[0] else { panic!("group") };
    assert!(matches!(g.transform, Some(Transform::Scale { x, .. }) if close(x, 10.0)));

    let none = root(r#"width="100" height="50" viewBox="0 0 10 10" preserveAspectRatio="none""#);
    let Element::Group(g) = &none.scene.elements[0] else { panic!("group") };
    assert!(matches!(g.transform, Some(Transform::Scale { x, y }) if close(x, 10.0) && close(y, 5.0)));

    let offset = root(r#"width="10" height="10" viewBox="10 20 10 10""#);
    let Element::Group(g) = &offset.scene.elements[0] else { panic!("group") };
    assert!(matches!(g.transform, Some(Transform::Translate { x, y }) if close(x, -10.0) && close(y, -20.0)));
}

#[test]
fn percent_lengths_use_the_viewbox() {
    let i = imp(r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200" viewBox="0 0 50 50"><rect width="50%" height="20%"/></svg>"#);
    let Element::Group(g) = &i.scene.elements[0] else { panic!("wrapper") };
    let r = rect(&g.children[0]);
    assert_eq!((r.width, r.height), (25.0, 10.0));
}

// ── Gradients ────────────────────────────────────────────────────────────────

fn linear(i: &Imported, n: usize) -> msx_ast::LinearGradient {
    match &i.scene.defs[n] {
        Def::LinearGradient(g) => g.clone(),
        other => panic!("expected a linear gradient, got {other:?}"),
    }
}

#[test]
fn bounding_box_gradient_is_kept_as_is() {
    let i = imp(&doc(
        r##"<defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="0"><stop offset="0" stop-color="#f00"/><stop offset="100%" stop-color="#00f"/></linearGradient></defs>
            <rect width="10" height="10" fill="url(#g)"/>"##,
    ));
    assert_eq!(i.scene.defs.len(), 1);
    let g = linear(&i, 0);
    assert_eq!(g.id, "g");
    assert_eq!((g.x1, g.y1, g.x2, g.y2), (0.0, 0.0, 1.0, 0.0));
    assert_eq!(g.stops.len(), 2);
    assert_eq!(g.stops[1].offset, 1.0);
    assert_eq!(rect(&i.scene.elements[0]).style.fill, Some(Paint::Ref("url(#g)".into())));
}

#[test]
fn user_space_gradient_keeps_its_units_and_coordinates() {
    // The rect spans x = 50..150 and the gradient t = x / 100 in user space, with no conversion.
    let i = imp(&doc(
        r##"<defs><linearGradient id="g" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="100" y2="0"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient></defs>
            <rect x="50" y="0" width="100" height="50" fill="url(#g)"/>"##,
    ));
    let g = linear(&i, 0);
    assert_eq!(g.units, msx_ast::GradientUnits::UserSpace);
    assert!(close(g.x1, 0.0) && close(g.y1, 0.0) && close(g.x2, 100.0) && close(g.y2, 0.0), "got {g:?}");
    assert!(g.transform.is_none() && g.spread == msx_ast::SpreadMethod::Pad);
}

#[test]
fn gradient_transform_is_carried_as_a_transform() {
    // rotate(90) stays a transform on the gradient, applied inside the box.
    let i = imp(&doc(
        r##"<defs><linearGradient id="g" gradientTransform="rotate(90)" x1="0" y1="0" x2="1" y2="0"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient></defs>
            <rect width="10" height="10" fill="url(#g)"/>"##,
    ));
    let g = linear(&i, 0);
    assert!(close(g.x1, 0.0) && close(g.y1, 0.0) && close(g.x2, 1.0) && close(g.y2, 0.0), "the end points are as written: {g:?}");
    assert_eq!(g.units, msx_ast::GradientUnits::ObjectBoundingBox);
    let m = g.transform.as_ref().expect("a transform").to_matrix();
    assert!(close(m.a, 0.0) && close(m.b, 1.0) && close(m.c, -1.0) && close(m.d, 0.0), "{m:?}");
}

#[test]
fn gradient_inherits_stops_and_attributes_through_href() {
    let i = imp(&doc(
        r##"<defs>
              <linearGradient id="base"><stop offset="0" style="stop-color:#f00;stop-opacity:.5"/><stop offset="1" stop-color="#00f"/></linearGradient>
              <linearGradient id="g" href="#base" x2="0" y2="1"/>
            </defs>
            <rect width="10" height="10" fill="url(#g)"/>"##,
    ));
    let g = linear(&i, 0);
    assert_eq!((g.x1, g.y1, g.x2, g.y2), (0.0, 0.0, 0.0, 1.0));
    assert_eq!(g.stops[0].color, Color::rgba(255, 0, 0, 128));
}

#[test]
fn fill_opacity_is_folded_into_gradient_stops_and_variants_get_their_own_def() {
    let i = imp(&doc(
        r##"<defs><linearGradient id="g"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient></defs>
            <rect width="10" height="10" fill="url(#g)"/>
            <rect width="10" height="10" fill="url(#g)" fill-opacity="0.5"/>"##,
    ));
    assert_eq!(i.scene.defs.len(), 2);
    let (a, b) = (linear(&i, 0), linear(&i, 1));
    assert_ne!(a.id, b.id);
    assert_eq!(a.stops[0].color.a, 255);
    assert_eq!(b.stops[0].color.a, 128);
}

#[test]
fn shapes_that_share_a_gradient_share_one_def_whatever_their_box() {
    let i = imp(&doc(
        r##"<defs><linearGradient id="g"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient></defs>
            <rect width="10" height="10" fill="url(#g)"/><rect x="50" width="30" height="10" fill="url(#g)"/>"##,
    ));
    assert_eq!(i.scene.defs.len(), 1, "the gradient does not depend on the box any more");
    let i = imp(&doc(
        r##"<defs><linearGradient id="g"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient></defs>
            <rect width="10" height="10" fill="url(#g)" fill-opacity="0.5"/><rect width="10" height="10" fill="url(#g)"/>"##,
    ));
    assert_eq!(i.scene.defs.len(), 2, "the opacity is folded into the stops, so each opacity is its own def");
}

#[test]
fn gradient_with_one_stop_is_a_solid_color_and_with_none_paints_nothing() {
    let i = imp(&doc(
        r##"<defs><linearGradient id="one"><stop offset="0" stop-color="#0f0"/></linearGradient><linearGradient id="zero"/></defs>
            <rect width="1" height="1" fill="url(#one)"/><rect width="1" height="1" fill="url(#zero)"/>"##,
    ));
    assert!(i.scene.defs.is_empty());
    assert_eq!(fill(&rect(&i.scene.elements[0]).style), Color::rgb(0, 255, 0));
    assert_eq!(rect(&i.scene.elements[1]).style.fill, Some(Paint::None));
}

#[test]
fn missing_gradient_uses_the_fallback_color_or_nothing() {
    let i = imp(&doc(r##"<rect width="1" height="1" fill="url(#nope) #123456"/><rect width="1" height="1" fill="url(#nope)"/>"##));
    assert_eq!(fill(&rect(&i.scene.elements[0]).style), Color::rgb(0x12, 0x34, 0x56));
    assert_eq!(rect(&i.scene.elements[1]).style.fill, Some(Paint::None));
    assert!(has_warning(&i, "#nope"));
}

#[test]
fn a_current_color_fallback_uses_the_color_property() {
    let i = imp(&doc(r##"<rect width="1" height="1" color="#008000" fill="url(#nothing) currentColor"/>"##));
    assert_eq!(fill(&rect(&i.scene.elements[0]).style), Color::rgb(0, 128, 0));
}

#[test]
fn radial_gradient_and_spread_method_are_carried() {
    let i = imp(&doc(
        r##"<defs><radialGradient id="r" cx="0.5" cy="0.5" r="0.5" fx="0.3" fy="0.3" spreadMethod="reflect"><stop offset="0" stop-color="#fff"/><stop offset="1" stop-color="#000"/></radialGradient></defs>
            <circle cx="10" cy="10" r="5" fill="url(#r)"/>"##,
    ));
    let Def::RadialGradient(g) = &i.scene.defs[0] else { panic!("radial") };
    assert_eq!((g.cx, g.cy, g.r, g.fx, g.fy), (0.5, 0.5, 0.5, 0.3, 0.3));
    assert_eq!(g.spread, msx_ast::SpreadMethod::Reflect);
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let repeat = imp(&doc(
        r##"<defs><linearGradient id="g" spreadMethod="repeat"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient></defs>
            <rect width="10" height="10" fill="url(#g)"/>"##,
    ));
    assert_eq!(linear(&repeat, 0).spread, msx_ast::SpreadMethod::Repeat);
    let bad = imp(&doc(
        r##"<defs><linearGradient id="g" spreadMethod="mirror"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient></defs>
            <rect width="10" height="10" fill="url(#g)"/>"##,
    ));
    assert!(has_warning(&bad, "spreadMethod"), "{:?}", bad.warnings);
    assert_eq!(linear(&bad, 0).spread, msx_ast::SpreadMethod::Pad);
}

#[test]
fn user_space_radial_keeps_its_circle_under_any_box_and_any_transform() {
    for (cy, h) in [("50", "100"), ("25", "50")] {
        let i = imp(&doc(&format!(
            r##"<defs><radialGradient id="r" gradientUnits="userSpaceOnUse" cx="50" cy="{cy}" r="25"><stop offset="0" stop-color="#fff"/><stop offset="1" stop-color="#000"/></radialGradient></defs>
                <rect width="100" height="{h}" fill="url(#r)"/>"##,
        )));
        let Def::RadialGradient(g) = &i.scene.defs[0] else { panic!("radial") };
        assert!(close(g.cx, 50.0) && close(g.r, 25.0) && g.units == msx_ast::GradientUnits::UserSpace, "got {g:?}");
        assert!(i.warnings.is_empty(), "no approximation to report: {:?}", i.warnings);
    }
    // A stretch stays a transform, so the circle really is an ellipse and nothing is approximated.
    let stretched = imp(&doc(
        r##"<defs><radialGradient id="r" gradientTransform="scale(2 0.5)" cx="0.25" cy="1" r="0.25"><stop offset="0" stop-color="#fff"/><stop offset="1" stop-color="#000"/></radialGradient></defs>
            <rect width="100" height="50" fill="url(#r)"/>"##,
    ));
    let Def::RadialGradient(g) = &stretched.scene.defs[0] else { panic!("radial") };
    let m = g.transform.as_ref().expect("a transform").to_matrix();
    assert!(close(m.a, 2.0) && close(m.d, 0.5), "{m:?}");
    assert!(stretched.warnings.is_empty(), "{:?}", stretched.warnings);
}

#[test]
fn user_space_gradient_on_a_straight_line_is_a_gradient() {
    // A horizontal line has no box area, but a user-space gradient does not need one.
    let i = imp(&doc(
        r##"<defs><linearGradient id="g" gradientUnits="userSpaceOnUse" x1="0" x2="100"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient></defs>
            <line x1="0" y1="10" x2="100" y2="10" stroke="url(#g)" stroke-width="4"/>"##,
    ));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert_eq!(i.scene.defs.len(), 1);
    assert_eq!(linear(&i, 0).units, msx_ast::GradientUnits::UserSpace);
    let Element::Line(l) = &i.scene.elements[0] else { panic!("line") };
    assert_eq!(l.style.stroke, Some(Paint::Ref("url(#g)".into())));
}

#[test]
fn a_fallback_color_is_not_shared_with_a_shape_that_has_none() {
    // The same gradient and the same box shape, once with a fallback and once without.
    let i = imp(&doc(
        r##"<defs><linearGradient id="g"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient></defs>
            <line x1="0" y1="5" x2="10" y2="5" stroke="url(#g) #00ff00" stroke-width="2"/>
            <line x1="0" y1="9" x2="10" y2="9" stroke="url(#g)" stroke-width="2"/>"##,
    ));
    let Element::Line(a) = &i.scene.elements[0] else { panic!("line") };
    let Element::Line(b) = &i.scene.elements[1] else { panic!("line") };
    assert_eq!(stroke(&a.style), Color::rgb(0, 255, 0));
    assert_eq!(b.style.stroke, Some(Paint::None));
}

// ── Text ─────────────────────────────────────────────────────────────────────

fn text(e: &Element) -> &Text {
    match e {
        Element::Text(t) => t,
        other => panic!("expected text, got {other:?}"),
    }
}

#[test]
fn text_collapses_whitespace_and_carries_font_properties() {
    let i = imp(&doc(
        "<text x=\"10\" y=\"20\" font-size=\"12\" font-weight=\"bold\" font-family=\"Arial, sans-serif\" text-anchor=\"middle\" fill=\"#112233\">  Hello   <tspan>wide</tspan>\n world </text>",
    ));
    let t = text(&i.scene.elements[0]);
    assert_eq!(t.content, "Hello wide world");
    assert_eq!((t.x, t.y), (10.0, 20.0));
    assert_eq!(t.style.font_size, Some(12.0));
    assert_eq!(t.style.font_weight, Some(FontWeight::Bold));
    assert_eq!(t.style.text_anchor, Some(TextAnchor::Middle));
    assert_eq!(t.style.font_family.as_deref(), Some("Arial, sans-serif"));
    assert_eq!(fill(&t.style), Color::rgb(0x11, 0x22, 0x33));
}

#[test]
fn positioned_tspans_become_separate_text_elements() {
    let i = imp(&doc(r#"<text font-size="10"><tspan x="5" y="10">Line one</tspan><tspan x="5" y="22">Line two</tspan></text>"#));
    assert_eq!(i.scene.elements.len(), 2);
    let (a, b) = (text(&i.scene.elements[0]), text(&i.scene.elements[1]));
    assert_eq!((a.content.as_str(), a.x, a.y), ("Line one", 5.0, 10.0));
    assert_eq!((b.content.as_str(), b.x, b.y), ("Line two", 5.0, 22.0));
}

#[test]
fn text_dx_dy_and_empty_text() {
    let i = imp(&doc(r#"<text x="10" y="20" dx="2" dy="-3">Hi</text><text x="1" y="1">   </text>"#));
    assert_eq!(i.scene.elements.len(), 1);
    let t = text(&i.scene.elements[0]);
    assert_eq!((t.x, t.y), (12.0, 17.0));
}

#[test]
fn text_with_a_user_space_gradient_keeps_its_own_coordinates() {
    let i = imp(&doc(
        r##"<defs><linearGradient id="g" gradientUnits="userSpaceOnUse" x1="10" y1="0" x2="110" y2="0"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient></defs>
            <text x="10" y="50" font-size="20" fill="url(#g)">Gradient</text>"##,
    ));
    let g = linear(&i, 0);
    assert_eq!(g.units, msx_ast::GradientUnits::UserSpace);
    assert!(close(g.x1, 10.0) && close(g.x2, 110.0) && g.y1 == g.y2, "{g:?}");
}

#[test]
fn text_with_a_box_gradient_is_painted_against_the_text_box() {
    let i = imp(&doc(
        r##"<defs><linearGradient id="g"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient></defs>
            <text x="10" y="50" font-size="20" fill="url(#g)">Gradient</text>"##,
    ));
    let g = linear(&i, 0);
    assert_eq!(g.units, msx_ast::GradientUnits::ObjectBoundingBox);
    assert!(close(g.x1, 0.0) && close(g.x2, 1.0), "{g:?}");
}

#[test]
fn a_text_path_to_a_missing_element_is_reported_and_its_text_skipped() {
    for body in [r##"<text><textPath href="#p">Curvy</textPath></text>"##, r##"<text><textPath>Curvy</textPath></text>"##] {
        let i = imp(&doc(body));
        assert!(has_warning(&i, "does not point at an element"), "{:?}", i.warnings);
        assert!(has_warning(&i, "its text was skipped"), "{:?}", i.warnings);
        assert!(i.scene.elements.is_empty());
    }
}

const WAVE: &str = "M 20 100 C 35 135 85 135 100 100 C 115 65 165 65 180 100";

fn on_paths(i: &Imported) -> Vec<&Text> {
    i.scene.elements.iter().filter_map(|e| if let Element::Text(t) = e { Some(t) } else { None }).collect()
}

#[test]
fn a_text_on_a_path_is_a_text_that_carries_the_path() {
    let i = imp(&doc(&format!(r##"<path id="p" d="{WAVE}"/><text font-size="24"><textPath href="#p" startOffset="12">Some long text</textPath></text>"##)));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let t = on_paths(&i);
    assert_eq!(t.len(), 1);
    assert_eq!(t[0].content, "Some long text");
    let path = t[0].path.as_ref().expect("the text follows a path");
    assert_eq!(path.commands, msx_ast::path::parse_d(WAVE).unwrap());
    assert_eq!(path.start_offset, 12.0);
    assert_eq!((t[0].x, t[0].y), (0.0, 0.0));
}

#[test]
fn start_offset_takes_units_and_percent_of_the_path_length() {
    let length = msx_text::path_length(&msx_ast::path::parse_d(WAVE).unwrap());
    for (value, expected) in [("30", 30.0), ("5mm", 5.0 * 96.0 / 25.4), ("10%", length * 0.1), ("-100", -100.0), ("9999", 9999.0)] {
        let i = imp(&doc(&format!(r##"<path id="p" d="{WAVE}"/><text><textPath href="#p" startOffset="{value}">T</textPath></text>"##)));
        let got = on_paths(&i)[0].path.as_ref().unwrap().start_offset;
        assert!((got - expected).abs() < 1e-9, "{value}: {got} vs {expected}");
    }
}

#[test]
fn the_x_of_the_text_is_a_distance_along_the_path_and_y_is_not_used() {
    let i = imp(&doc(&format!(r##"<path id="p" d="{WAVE}"/><text x="20" y="40"><textPath href="#p">Some long text</textPath></text>"##)));
    let t = on_paths(&i);
    assert_eq!((t[0].x, t[0].y), (20.0, 0.0));
    let on_path_element = imp(&doc(&format!(r##"<path id="p" d="{WAVE}"/><text><textPath href="#p" x="20" y="40">Some long text</textPath></text>"##)));
    assert_eq!((on_paths(&on_path_element)[0].x, on_paths(&on_path_element)[0].y), (0.0, 0.0));
}

#[test]
fn a_path_attribute_is_used_instead_of_href() {
    let i = imp(&doc(r##"<path id="p" d="M 0 0 L 500 0"/><text><textPath href="#p" path="M 0 50 L 100 50">Hi</textPath></text>"##));
    let path = on_paths(&i)[0].path.as_ref().unwrap();
    assert_eq!(path.commands, msx_ast::path::parse_d("M 0 50 L 100 50").unwrap());
}

#[test]
fn shapes_can_be_followed_from_their_first_corner() {
    for (shape, perimeter) in [
        (r#"<rect id="p" x="10" y="20" width="100" height="50"/>"#, 300.0),
        (r#"<polygon id="p" points="0,0 30,0 30,40"/>"#, 30.0 + 40.0 + 50.0),
        (r#"<polyline id="p" points="0,0 30,0 30,40"/>"#, 70.0),
        (r#"<line id="p" x1="0" y1="0" x2="30" y2="40"/>"#, 50.0),
    ] {
        let i = imp(&doc(&format!(r##"{shape}<text><textPath href="#p">Hi</textPath></text>"##)));
        assert!(i.warnings.is_empty(), "{shape}: {:?}", i.warnings);
        let t = on_paths(&i);
        let commands = &t[0].path.as_ref().unwrap().commands;
        assert!((msx_text::path_length(commands) - perimeter).abs() < 1e-6, "{shape}: {}", msx_text::path_length(commands));
    }
    let circle = imp(&doc(r##"<circle id="p" cx="100" cy="100" r="50"/><text><textPath href="#p">Hi</textPath></text>"##));
    let len = msx_text::path_length(&on_paths(&circle)[0].path.as_ref().unwrap().commands);
    assert!((len - std::f64::consts::TAU * 50.0).abs() < 0.5, "{len}");
    let rect = imp(&doc(r##"<rect id="p" x="10" y="20" width="100" height="50"/><text><textPath href="#p">Hi</textPath></text>"##));
    let first = &on_paths(&rect)[0].path.as_ref().unwrap().commands[0];
    assert_eq!(first, &PathCommand::MoveTo(Point::new(10.0, 20.0)));
}

#[test]
fn an_element_with_no_outline_cannot_be_followed() {
    let i = imp(&doc(r##"<g id="p"/><text><textPath href="#p">Hi</textPath></text>"##));
    assert!(has_warning(&i, "which has no outline to follow"), "{:?}", i.warnings);
    assert!(on_paths(&i).is_empty());
}

#[test]
fn the_transform_of_the_referenced_path_moves_the_path() {
    let i = imp(&doc(r##"<path id="p" d="M 0 0 L 100 0" transform="translate(10 20)"/><text><textPath href="#p">Hi</textPath></text>"##));
    let commands = &on_paths(&i)[0].path.as_ref().unwrap().commands;
    assert_eq!(commands.first(), Some(&PathCommand::MoveTo(Point::new(10.0, 20.0))));
    assert_eq!(commands.last(), Some(&PathCommand::LineTo(Point::new(110.0, 20.0))));
}

#[test]
fn spans_inside_a_text_path_shift_along_and_across_and_the_shift_stays() {
    let i = imp(&doc(&format!(r##"<path id="p" d="{WAVE}"/><text font-size="24"><textPath href="#p">Some<tspan fill="green" dx="10" dy="20">long</tspan><tspan fill="blue" dx="-5" dy="-20">text</tspan></textPath></text>"##)));
    let t = on_paths(&i);
    assert_eq!(t.iter().map(|t| t.content.as_str()).collect::<Vec<_>>(), ["Some", "long", "text"]);
    let (w1, w2) = (width("Some", 24.0, false), width("long", 24.0, false));
    assert!((t[1].x - (w1 + 10.0)).abs() < 1e-9, "{}", t[1].x);
    assert!((t[2].x - (w1 + 10.0 + w2 - 5.0)).abs() < 1e-9, "{}", t[2].x);
    assert_eq!((t[0].y, t[1].y, t[2].y), (0.0, 20.0, 0.0));
    assert!(t.iter().all(|t| t.path.is_some()));
}

#[test]
fn an_absolute_x_on_a_span_inside_a_text_path_is_a_distance_along_the_path() {
    let i = imp(&doc(&format!(r##"<path id="p" d="{WAVE}"/><text font-size="24"><textPath href="#p" startOffset="30">Some <tspan fill="green" x="10" y="20">long</tspan> text</textPath></text>"##)));
    let t = on_paths(&i);
    assert_eq!(t.iter().map(|t| t.content.as_str()).collect::<Vec<_>>(), ["Some", "long", "text"]);
    assert!((t[1].x - (10.0 - 30.0)).abs() < 1e-9, "{}", t[1].x);
    assert_eq!(t[1].y, 0.0, "y is not used on a path");
    // The black " text" goes on from the end of the green word, after a space.
    let expected = t[1].x + width("long", 24.0, false) + width(" ", 24.0, false);
    assert!((t[2].x - expected).abs() < 1e-9, "{} vs {expected}", t[2].x);
}

#[test]
fn text_before_and_after_a_text_path_stays_flat_and_the_text_after_starts_where_it_ended() {
    let i = imp(&doc(&format!(r##"<path id="p" d="{WAVE}"/><text x="20" y="60" font-size="24">Text<textPath href="#p">Some long text</textPath><tspan fill="green">Text</tspan></text>"##)));
    let t = on_paths(&i);
    assert_eq!(t.iter().map(|t| t.content.as_str()).collect::<Vec<_>>(), ["Text", "Some long text", "Text"]);
    assert_eq!((t[0].x, t[0].y), (20.0, 60.0));
    assert!(t[0].path.is_none() && t[1].path.is_some() && t[2].path.is_none());
    // The first textPath starts at the path start because text came before it.
    assert_eq!(t[1].x, 0.0);
    let commands = &t[1].path.as_ref().unwrap().commands;
    let (ex, ey) = msx_text::path_point_at(commands, width("Some long text", 24.0, false)).unwrap();
    assert!((t[2].x - ex).abs() < 1e-9 && (t[2].y - ey).abs() < 1e-9, "({}, {}) vs ({ex}, {ey})", t[2].x, t[2].y);
}

#[test]
fn two_text_paths_each_start_at_their_own_path() {
    let i = imp(&doc(&format!(r##"<path id="a" d="{WAVE}"/><path id="b" d="M 20 127 L 180 127"/><text><textPath href="#a">One</textPath><textPath href="#b">Two</textPath></text>"##)));
    let t = on_paths(&i);
    assert_eq!(t.len(), 2);
    assert_eq!((t[0].x, t[1].x), (0.0, 0.0));
    assert_ne!(t[0].path, t[1].path);
}

#[test]
fn a_nested_text_path_is_ignored() {
    let i = imp(&doc(&format!(r##"<path id="a" d="{WAVE}"/><path id="b" d="M 20 127 L 180 127"/><text><textPath href="#a">Outer<textPath href="#b">Inner</textPath></textPath></text>"##)));
    let t = on_paths(&i);
    assert_eq!(t.iter().map(|t| t.content.as_str()).collect::<Vec<_>>(), ["Outer"]);
}

#[test]
fn a_text_path_leaves_the_anchor_to_the_layout_and_the_text_style_intact() {
    let i = imp(&doc(&format!(r##"<path id="p" d="{WAVE}"/><text font-size="24" fill="red" text-anchor="middle"><textPath href="#p" startOffset="50%">Some long text</textPath></text>"##)));
    let t = on_paths(&i);
    assert_eq!(t[0].style.text_anchor, Some(TextAnchor::Middle));
    assert_eq!(t[0].style.font_size, Some(24.0));
}

// ── Errors and round trip ────────────────────────────────────────────────────

#[test]
fn errors_for_bad_input() {
    assert!(matches!(import_svg("not xml at all"), Err(ImportError::Xml(_))));
    assert!(matches!(import_svg("<html/>"), Err(ImportError::NotSvg(_))));
    assert!(import_svg("<svg xmlns=\"http://www.w3.org/2000/svg\"/>").is_ok());
}

#[test]
fn a_byte_order_mark_and_leading_blank_lines_are_accepted() {
    let svg = "\u{feff}\n\n  <?xml version=\"1.0\"?><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"5\" height=\"5\"><rect width=\"1\" height=\"1\"/></svg>";
    assert_eq!(imp(svg).scene.elements.len(), 1);
}

#[test]
fn a_doctype_is_accepted() {
    let svg = "<?xml version=\"1.0\"?><!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\"><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"5\" height=\"5\"><rect width=\"1\" height=\"1\"/></svg>";
    assert_eq!(imp(svg).scene.elements.len(), 1);
}

#[test]
fn imported_scenes_survive_write_and_parse() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="120" viewBox="0 0 100 60">
        <style>.t { font-family: "Fira Code", monospace; fill: #223344 }</style>
        <defs>
          <linearGradient id="lg" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="100" y2="60" gradientTransform="rotate(10)"><stop offset="0" stop-color="#f00"/><stop offset=".5" stop-color="#0f0" stop-opacity=".5"/><stop offset="1" stop-color="#00f"/></linearGradient>
          <radialGradient id="rg"><stop offset="0" stop-color="#fff"/><stop offset="1" stop-color="#000"/></radialGradient>
          <path id="shape" d="M0.5.5l10 0 0 10z"/>
        </defs>
        <g opacity=".8" transform="translate(5 5)">
          <rect x="1" y="1" width="30" height="20" rx="3" fill="url(#lg)" stroke="#123" stroke-width="2" stroke-dasharray="4 2" stroke-linecap="round"/>
          <circle cx="50" cy="30" r="10" fill="url(#rg)" fill-opacity=".6"/>
          <use href="#shape" x="60" y="5" fill="#f80"/>
        </g>
        <text class="t" x="50" y="55" font-size="8" text-anchor="middle">Quote " backslash \ brace {x} // ok</text>
        <polygon points="0,0 10,0 5,8" fill-rule="evenodd" fill="#abc"/>
      </svg>"##;
    let i = imp(svg);
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let text = msx_parser::scene_to_msx(&i.scene).expect("an imported scene is writable");
    let back = msx_parser::parse_scene(&text).unwrap_or_else(|e| panic!("written source must parse: {e}\n{text}"));
    assert_eq!(format!("{:?}", i.scene.canvas), format!("{:?}", back.canvas));
    assert_eq!(format!("{:?}", i.scene.defs), format!("{:?}", back.defs));
    assert_eq!(format!("{:?}", i.scene.elements), format!("{:?}", back.elements), "{text}");
}

// ── Conditional processing ───────────────────────────────────────────────────

#[test]
fn switch_picks_the_first_child_whose_conditions_hold() {
    let i = imp(&doc(
        r#"<switch>
             <rect id="ext" width="1" height="1" requiredExtensions="http://example.org/bogus"/>
             <rect id="ru" width="1" height="1" systemLanguage="ru"/>
             <rect id="en" width="1" height="1" systemLanguage="de, en-US"/>
             <rect id="last" width="1" height="1"/>
           </switch>"#,
    ));
    assert_eq!(i.scene.elements.len(), 1);
    assert_eq!(rect(&i.scene.elements[0]).id.as_deref(), Some("en"));
}

#[test]
fn system_language_applies_outside_switch_too() {
    let i = imp(&doc(
        r#"<rect id="a" width="1" height="1" systemLanguage="fr"/><rect id="b" width="1" height="1" systemLanguage="en"/>
           <g systemLanguage="ja"><rect id="c" width="1" height="1"/></g>"#,
    ));
    let ids: Vec<_> = i.scene.elements.iter().map(|e| rect(e).id.clone().unwrap()).collect();
    assert_eq!(ids, vec!["b".to_string()]);
}

// ── Stop colors ──────────────────────────────────────────────────────────────

#[test]
fn stop_color_current_color_and_inherit_follow_the_tree() {
    let i = imp(&doc(
        r##"<defs>
              <linearGradient id="g" color="#00ff00" stop-color="#ff0000">
                <stop offset="0" stop-color="currentColor"/>
                <stop offset="0.5" stop-color="inherit"/>
                <stop offset="1" stop-color="#0000ff" stop-opacity="inherit"/>
              </linearGradient>
            </defs>
            <rect width="10" height="10" fill="url(#g)"/>"##,
    ));
    let g = linear(&i, 0);
    assert_eq!(g.stops[0].color, Color::rgb(0, 255, 0), "currentColor uses the color set on the gradient");
    assert_eq!(g.stops[1].color, Color::rgb(255, 0, 0), "inherit takes the gradient's stop-color");
}

// ── Painting order and compositing ───────────────────────────────────────────

#[test]
fn paint_order_stroke_draws_the_stroke_first() {
    let i = imp(&doc(
        r##"<g paint-order="stroke"><rect id="r" width="10" height="10" fill="#ff0000" stroke="#0000ff" stroke-width="4"/></g>
            <rect width="10" height="10" fill="#ff0000" stroke="#0000ff" stroke-width="4"/>
            <rect width="10" height="10" fill="#ff0000" paint-order="stroke"/>"##,
    ));
    let els = &i.scene.elements;
    assert_eq!(els.len(), 4, "one shape split in two, then two plain shapes");
    let (first, second) = (rect(&els[0]), rect(&els[1]));
    assert_eq!((first.style.fill.clone(), stroke(&first.style)), (Some(Paint::None), Color::rgb(0, 0, 255)));
    assert_eq!((fill(&second.style), second.style.stroke.clone()), (Color::rgb(255, 0, 0), Some(Paint::None)));
    assert_eq!(first.id.as_deref(), Some("r"));
    assert!(second.id.is_none(), "the id stays on the first half");
}

#[test]
fn mix_blend_mode_becomes_a_layer_blend_and_isolation_an_isolated_layer() {
    let i = imp(&doc(
        r#"<rect width="1" height="1" style="mix-blend-mode:multiply"/>
           <g style="isolation:isolate"><rect width="1" height="1"/></g>
           <rect width="1" height="1" style="mix-blend-mode:no-such-mode"/>"#,
    ));
    let Element::Layer(l) = &i.scene.elements[0] else { panic!("a blended shape is wrapped in a layer") };
    assert_eq!(l.blend_mode, msx_ast::BlendMode::Multiply);
    assert_eq!(l.children.len(), 1);
    let Element::Layer(iso) = &i.scene.elements[1] else { panic!("isolation creates a layer") };
    assert_eq!((iso.opacity, iso.blend_mode), (1.0, msx_ast::BlendMode::Normal));
    assert!(matches!(i.scene.elements[2], Element::Rect(_)), "an unsupported blend mode draws normally");
    assert!(has_warning(&i, "mix-blend-mode: no-such-mode"));
}

#[test]
fn style_type_is_matched_without_regard_to_case() {
    let i = imp(&doc("<style type=\"TEXT/CSS\"> .k { fill: #010203; } </style><rect class=\"k\" width=\"1\" height=\"1\"/>"));
    assert_eq!(fill(&rect(&i.scene.elements[0]).style), Color::rgb(1, 2, 3));
}

#[test]
fn every_css_blend_keyword_maps_to_its_mode_without_a_warning() {
    use msx_ast::BlendMode as B;
    let cases = [
        ("multiply", B::Multiply), ("screen", B::Screen), ("overlay", B::Overlay),
        ("darken", B::Darken), ("lighten", B::Lighten), ("color-dodge", B::ColorDodge),
        ("color-burn", B::ColorBurn), ("hard-light", B::HardLight), ("soft-light", B::SoftLight),
        ("difference", B::Difference), ("exclusion", B::Exclusion), ("hue", B::Hue),
        ("saturation", B::Saturation), ("color", B::Color), ("luminosity", B::Luminosity),
        ("plus-lighter", B::PlusLighter),
    ];
    for (name, mode) in cases {
        let i = imp(&doc(&format!(r#"<rect width="1" height="1" style="mix-blend-mode:{name}"/>"#)));
        let Element::Layer(l) = &i.scene.elements[0] else { panic!("{name}: a blended shape is wrapped in a layer") };
        assert_eq!(l.blend_mode, mode, "{name}");
        assert!(i.warnings.is_empty(), "{name}: {:?}", i.warnings);
    }
}

#[test]
fn blend_mode_and_isolation_are_css_only_not_attributes() {
    let i = imp(&doc(r#"<rect width="1" height="1" mix-blend-mode="multiply"/><g isolation="isolate"><rect width="1" height="1"/></g>"#));
    assert!(i.scene.elements.iter().all(|e| matches!(e, Element::Rect(_))), "as plain attributes they have no effect");
}

// ── Transforms ───────────────────────────────────────────────────────────────

#[test]
fn css_transform_and_transform_origin() {
    let i = imp(&doc(
        r#"<rect width="10" height="10" style="transform: rotate(90deg); transform-origin: 50px 20px"/>
           <rect width="10" height="10" transform="scale(2)" style="transform: translate(5px, 6px)"/>
           <rect width="10" height="10" transform="rotate(45)" transform-origin="center"/>"#,
    ));
    let Some(Transform::Multiple(t)) = &rect(&i.scene.elements[0]).transform else { panic!("origin chain") };
    assert!(matches!(t[0], Transform::Translate { x, y } if x == 50.0 && y == 20.0));
    assert!(matches!(t[1], Transform::Rotate { angle, .. } if angle == 90.0));
    assert!(matches!(t[2], Transform::Translate { x, y } if x == -50.0 && y == -20.0));
    assert!(matches!(rect(&i.scene.elements[1]).transform, Some(Transform::Translate { x, y }) if x == 5.0 && y == 6.0), "the CSS property beats the attribute");
    let Some(Transform::Multiple(c)) = &rect(&i.scene.elements[2]).transform else { panic!("centered rotation") };
    assert!(matches!(c[0], Transform::Translate { x, y } if x == 50.0 && y == 50.0), "center of the 100 by 100 viewport");
}

// ── Things that cannot be drawn ──────────────────────────────────────────────

#[test]
fn a_path_must_start_with_a_moveto() {
    let i = imp(&doc(r#"<path d="A 5 5 0 0 1 50 50"/><path d="L 1 1 L 2 2"/>"#));
    assert!(i.scene.elements.is_empty());
    assert!(has_warning(&i, "must start with a moveto"));
}

#[test]
fn unusable_markers_and_context_paint_are_reported() {
    let i = imp(&doc(
        r##"<path d="M0 0 L 5 5" marker-end="url(#m)" stroke="#000"/>
            <path d="M0 0 L 5 5" style="marker: url(#m)" stroke="#000"/>
            <rect width="1" height="1" fill="context-stroke"/>"##,
    ));
    assert!(has_warning(&i, "#m"), "{:?}", i.warnings);
    assert!(has_warning(&i, "does not exist"));
    assert!(has_warning(&i, "context-stroke"));
    assert_eq!(i.scene.elements.len(), 3, "the shapes themselves are still imported");
}

#[test]
fn root_transform_origin_percentages_use_the_viewport() {
    // 200 by 200 canvas over a 100 by 100 viewBox: 25% 75% is (50, 150) in
    // the canvas, so scale(0.5) about that point sends user (20, 20) to (45, 95).
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200" viewBox="0 0 100 100" transform="scale(0.5)" transform-origin="25% 75%"><rect x="20" y="20" width="60" height="60"/></svg>"#;
    let i = imp(svg);
    let Element::Group(g) = &i.scene.elements[0] else { panic!("the root wrapper group") };
    let m = g.transform.as_ref().expect("root transform").to_matrix();
    let (x, y) = geom::apply(m, 20.0, 20.0);
    assert!(close(x, 45.0) && close(y, 95.0), "got ({x}, {y})");
}

#[test]
fn ignored_stroke_properties_are_reported() {
    let i = imp(&doc(r#"<path d="M0 0L9 9" vector-effect="non-scaling-stroke"/>"#));
    assert!(has_warning(&i, "vector-effect"), "{:?}", i.warnings);
    let plain = imp(&doc(r#"<path d="M0 0L9 9" vector-effect="none"/>"#));
    assert!(plain.warnings.is_empty(), "{:?}", plain.warnings);
}

/// The `word_spacing` of the first text of `body`, a `text` at font size 20 in a 100 by 100 canvas.
fn word_spacing_of(attrs: &str) -> Option<f64> {
    let i = imp(&doc(&format!(r#"<text x="0" y="50" font-size="20" {attrs}>a b</text>"#)));
    assert!(i.warnings.is_empty(), "{attrs}: {:?}", i.warnings);
    text(&i.scene.elements[0]).style.word_spacing
}

#[test]
fn word_spacing_takes_lengths_and_percent_of_the_viewport() {
    assert_eq!(word_spacing_of(r#"word-spacing="10""#), Some(10.0));
    assert_eq!(word_spacing_of(r#"word-spacing="-5""#), Some(-5.0));
    assert_eq!(word_spacing_of(r#"word-spacing="0.5em""#), Some(10.0));
    let mm = word_spacing_of(r#"word-spacing="2mm""#).unwrap();
    assert!((mm - 2.0 * 96.0 / 25.4).abs() < 1e-9, "{mm}");
    // 5 percent of the 100 by 100 viewport.
    assert_eq!(word_spacing_of(r#"word-spacing="5%""#), Some(5.0));
}

#[test]
fn word_spacing_normal_zero_and_invalid_are_no_spacing() {
    for v in ["normal", "0", "qwe"] {
        assert_eq!(word_spacing_of(&format!(r#"word-spacing="{v}""#)), None, "{v}");
    }
}

#[test]
fn word_spacing_is_inherited_and_a_span_can_change_it() {
    let g = imp(&doc(r#"<g word-spacing="4"><text x="0" y="50">a b</text></g>"#));
    assert_eq!(text(&g.scene.elements[0]).style.word_spacing, Some(4.0));
    let i = imp(&doc(r#"<text x="0" y="50" font-size="20" word-spacing="4">a b<tspan word-spacing="9">c d</tspan></text>"#));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let t = texts(&i);
    assert_eq!(t.len(), 2);
    assert_eq!((t[0].style.word_spacing, t[1].style.word_spacing), (Some(4.0), Some(9.0)));
    // The second piece starts after the first one, with its spacing.
    assert!((t[1].x - width_ws("a b", 20.0, 4.0)).abs() < 1e-9, "{}", t[1].x);
}

fn width_ws(s: &str, size: f64, word: f64) -> f64 {
    let style = msx_ast::Style { font_size: Some(size), word_spacing: Some(word), ..msx_ast::Style::default() };
    msx_text::advance_width(&Text { x: 0.0, y: 0.0, content: s.to_string(), id: None, transform: None, style, path: None })
}

#[test]
fn word_spacing_writes_and_parses_back() {
    let i = imp(&doc(r#"<text x="0" y="50" font-size="20" word-spacing="6">a b</text>"#));
    let src = msx_parser::scene_to_msx(&i.scene).expect("written");
    assert!(src.contains("word_spacing = 6"), "{src}");
    let back = msx_parser::parse_scene(&src).expect("parsed");
    assert_eq!(text(&back.elements[0]).style.word_spacing, Some(6.0));
}

#[test]
fn letter_spacing_decoration_and_font_style_are_carried_on_text() {
    let i = imp(&doc(r#"<text x="0" y="10" font-size="10" style="text-decoration: underline line-through; letter-spacing: 0.5em" font-style="italic">hi</text>"#));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let t = text(&i.scene.elements[0]);
    assert_eq!(t.style.letter_spacing, Some(5.0));
    assert_eq!(t.style.text_decoration, Some(TextDecoration { underline: true, overline: false, line_through: true }));
    assert_eq!(t.style.font_style, Some(FontStyle::Italic));
    let plain = imp(&doc(r#"<text x="0" y="10" style="text-decoration: none; letter-spacing: normal" font-style="normal">hi</text>"#));
    let p = text(&plain.scene.elements[0]);
    assert_eq!((p.style.letter_spacing, p.style.text_decoration, p.style.font_style), (None, None, None));
}

#[test]
fn text_properties_inherit_from_groups_and_a_none_keeps_the_ancestor_line() {
    let i = imp(&doc(r#"<g letter-spacing="2" font-style="oblique" text-decoration="underline"><text x="0" y="10" text-decoration="none">a</text></g>"#));
    let t = text(&i.scene.elements[0]);
    assert_eq!(t.style.letter_spacing, Some(2.0));
    assert_eq!(t.style.font_style, Some(FontStyle::Oblique));
    assert_eq!(t.style.text_decoration.map(|d| d.underline), Some(true));
}

#[test]
fn the_font_shorthand_sets_style_weight_size_and_family() {
    let i = imp(&doc(r#"<text x="0" y="10" style="font: italic bold 20px/1.5 Georgia, serif">hi</text>"#));
    let t = text(&i.scene.elements[0]);
    assert_eq!(t.style.font_style, Some(FontStyle::Italic));
    assert_eq!(t.style.font_weight, Some(FontWeight::Bold));
    assert_eq!(t.style.font_size, Some(20.0));
    assert_eq!(t.style.font_family.as_deref(), Some("Georgia, serif"));
    let longhand = imp(&doc(r#"<text x="0" y="10" style="font: 12px Arial; font-size: 30px">hi</text>"#));
    assert_eq!(text(&longhand.scene.elements[0]).style.font_size, Some(30.0));
    let broken = imp(&doc(r#"<text x="0" y="10" font-size="14" style="font: caption">hi</text>"#));
    assert_eq!(text(&broken.scene.elements[0]).style.font_size, Some(14.0));
}

/// Advance width of `s` at `size`, bold or not, as the importer measures it.
fn width(s: &str, size: f64, bold: bool) -> f64 {
    let font_weight = bold.then_some(FontWeight::Bold);
    let style = msx_ast::Style { font_size: Some(size), font_weight, ..msx_ast::Style::default() };
    msx_text::advance_width(&Text { x: 0.0, y: 0.0, content: s.to_string(), id: None, transform: None, style, path: None })
}

fn texts(i: &Imported) -> Vec<&Text> {
    i.scene.elements.iter().map(text).collect()
}

#[test]
fn differently_styled_spans_become_pieces_placed_one_after_another() {
    let i = imp(&doc(r#"<text x="10" y="50" font-size="20">Hello <tspan font-weight="bold">world</tspan>!</text>"#));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let t = texts(&i);
    assert_eq!(t.iter().map(|t| t.content.as_str()).collect::<Vec<_>>(), ["Hello", "world", "!"]);
    let w1 = width("Hello ", 20.0, false);
    let w2 = width("world", 20.0, true);
    assert!((t[0].x - 10.0).abs() < 1e-9);
    assert!((t[1].x - (10.0 + w1)).abs() < 1e-9, "{} vs {}", t[1].x, 10.0 + w1);
    assert!((t[2].x - (10.0 + w1 + w2)).abs() < 1e-9);
    assert_eq!(t[1].style.font_weight, Some(FontWeight::Bold));
    assert!(t.iter().all(|t| t.y == 50.0));
}

#[test]
fn neighbouring_spans_with_one_style_stay_one_text() {
    let i = imp(&doc(r#"<text x="0" y="10">a<tspan>b</tspan>c</text>"#));
    assert_eq!(texts(&i).iter().map(|t| t.content.as_str()).collect::<Vec<_>>(), ["abc"]);
}

#[test]
fn a_chunk_is_anchored_as_a_whole_and_its_pieces_start_at_their_own_x() {
    let i = imp(&doc(r#"<text x="100" y="10" font-size="20" text-anchor="middle">ab<tspan fill="red">cd</tspan></text>"#));
    let t = texts(&i);
    assert_eq!(t.len(), 2);
    let (w1, w2) = (width("ab", 20.0, false), width("cd", 20.0, false));
    assert!((t[0].x - (100.0 - (w1 + w2) / 2.0)).abs() < 1e-9);
    assert!((t[1].x - (t[0].x + w1)).abs() < 1e-9);
    assert!(t.iter().all(|t| t.style.text_anchor.is_none() || t.style.text_anchor == Some(TextAnchor::Start)));
}

#[test]
fn a_lone_piece_keeps_its_anchor() {
    let i = imp(&doc(r#"<text x="100" y="10" text-anchor="middle">hello</text>"#));
    let t = texts(&i);
    assert_eq!((t.len(), t[0].x), (1, 100.0));
    assert_eq!(t[0].style.text_anchor, Some(TextAnchor::Middle));
}

#[test]
fn white_space_between_spans_is_one_space_and_not_more() {
    let i = imp(&doc("<text x=\"0\" y=\"10\" font-size=\"16\">\n  <tspan>A</tspan>\n    <tspan fill=\"red\">B</tspan>\n</text>"));
    let t = texts(&i);
    assert_eq!(t.iter().map(|t| t.content.as_str()).collect::<Vec<_>>(), ["A", "B"]);
    assert!((t[1].x - width("A ", 16.0, false)).abs() < 1e-9, "{}", t[1].x);
}

#[test]
fn dx_moves_the_pen_and_dy_stays_for_what_follows() {
    let i = imp(&doc(r#"<text x="0" y="10" font-size="16">a<tspan dx="5" dy="4">b</tspan>c</text>"#));
    let t = texts(&i);
    // "b" and "c" share a style and the shifted baseline, so they are one text.
    assert_eq!(t.iter().map(|t| t.content.as_str()).collect::<Vec<_>>(), ["a", "bc"]);
    assert!((t[1].x - (width("a", 16.0, false) + 5.0)).abs() < 1e-9);
    assert_eq!((t[0].y, t[1].y), (10.0, 14.0));
}

#[test]
fn a_tspan_with_only_y_starts_a_chunk_where_the_pen_stopped() {
    let i = imp(&doc(r#"<text x="0" y="10" font-size="16">ab<tspan y="30">c</tspan></text>"#));
    let t = texts(&i);
    assert_eq!(t.len(), 2);
    assert!((t[1].x - width("ab", 16.0, false)).abs() < 1e-9, "{}", t[1].x);
    assert_eq!(t[1].y, 30.0);
}

#[test]
fn a_tspan_with_x_starts_a_new_chunk_at_that_x() {
    let i = imp(&doc(r#"<text x="0" y="10" text-anchor="end">ab<tspan x="80" y="30">cd</tspan></text>"#));
    let t = texts(&i);
    assert_eq!((t[1].x, t[1].y), (80.0, 30.0));
    assert_eq!(t[1].style.text_anchor, Some(TextAnchor::End));
}

/// The `y` of every text of `body`, a `text` at y 50 with a font size of 26.
fn ys(body: &str) -> Vec<f64> {
    let i = imp(&doc(&format!(r#"<text x="0" y="50" font-size="26">{body}</text>"#)));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    texts(&i).iter().map(|t| t.y).collect()
}

fn same(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-9)
}

#[test]
fn a_length_raises_the_span_and_a_negative_one_lowers_it() {
    let up = ys(r#"a<tspan baseline-shift="10">b</tspan>c"#);
    assert!(same(&up, &[50.0, 40.0, 50.0]), "{up:?}");
    let down = ys(r#"a<tspan baseline-shift="-10">b</tspan>c"#);
    assert!(same(&down, &[50.0, 60.0, 50.0]), "{down:?}");
}

#[test]
fn the_shift_leaves_the_pen_along_the_text_alone() {
    let i = imp(&doc(r#"<text x="0" y="50" font-size="26">a<tspan baseline-shift="10">b</tspan>c</text>"#));
    let t = texts(&i);
    assert!((t[1].x - width("a", 26.0, false)).abs() < 1e-9);
    assert!((t[2].x - width("ab", 26.0, false)).abs() < 1e-9);
}

#[test]
fn units_and_percent_resolve_against_the_font_size_of_the_span() {
    let pct = ys(r#"a<tspan baseline-shift="50%">b</tspan>"#);
    assert!(same(&pct, &[50.0, 37.0]), "{pct:?}");
    let em = ys(r#"a<tspan baseline-shift="0.5em">b</tspan>"#);
    assert!(same(&em, &[50.0, 37.0]), "{em:?}");
    let mm = ys(r#"a<tspan baseline-shift="2mm">b</tspan>"#);
    assert!((mm[1] - (50.0 - 2.0 * 96.0 / 25.4)).abs() < 1e-9, "{mm:?}");
    let own = ys(r#"a<tspan font-size="40" baseline-shift="50%">b</tspan>"#);
    assert!(same(&own, &[50.0, 30.0]), "{own:?}");
}

#[test]
fn sub_and_super_move_by_a_fraction_of_the_font_size() {
    let sup = ys(r#"a<tspan baseline-shift="super">b</tspan>"#);
    assert!((sup[1] - (50.0 - 26.0 * 0.35)).abs() < 1e-9, "{sup:?}");
    let sub = ys(r#"a<tspan baseline-shift="sub">b</tspan>"#);
    assert!((sub[1] - (50.0 + 26.0 * 0.075)).abs() < 1e-9, "{sub:?}");
}

#[test]
fn nested_shifts_add_up_and_baseline_adds_nothing() {
    let two = ys(r#"a<tspan baseline-shift="5">b<tspan baseline-shift="5">c</tspan></tspan>"#);
    assert!(same(&two, &[50.0, 45.0, 40.0]), "{two:?}");
    let level = ys(r#"<tspan baseline-shift="10"><tspan baseline-shift="baseline"><tspan baseline-shift="10">x</tspan></tspan></tspan>"#);
    assert!(same(&level, &[30.0]), "{level:?}");
    // The shift ends with its span.
    let after = ys(r#"<tspan baseline-shift="10">a<tspan baseline-shift="10">b</tspan>c</tspan>d"#);
    assert!(same(&after, &[40.0, 30.0, 40.0, 50.0]), "{after:?}");
}

#[test]
fn a_span_inside_a_shifted_span_rides_with_it() {
    let y = ys(r#"<tspan baseline-shift="10"><tspan fill="red">b</tspan></tspan>"#);
    assert!(same(&y, &[40.0]), "{y:?}");
}

#[test]
fn baseline_shift_is_not_inherited_and_the_text_element_ignores_it() {
    let g = imp(&doc(r#"<g baseline-shift="super"><text x="0" y="50" font-size="26">a<tspan fill="red">b</tspan></text></g>"#));
    assert!(texts(&g).iter().all(|t| t.y == 50.0));
    let on_text = imp(&doc(r#"<text x="0" y="50" font-size="26" baseline-shift="super">a<tspan fill="red">b</tspan></text>"#));
    assert!(texts(&on_text).iter().all(|t| t.y == 50.0));
}

#[test]
fn inherit_takes_the_value_of_the_parent_span() {
    let y = ys(r#"<tspan baseline-shift="10"><tspan baseline-shift="inherit">x</tspan></tspan>"#);
    assert!(same(&y, &[30.0]), "{y:?}");
    // The text element has no value to give.
    let none = ys(r#"<tspan baseline-shift="inherit">x</tspan>"#);
    assert!(same(&none, &[50.0]), "{none:?}");
}

#[test]
fn an_invalid_value_is_no_shift_and_no_warning() {
    // "a" and "b" share a style and a baseline, so they are one text.
    let y = ys(r#"a<tspan baseline-shift="qwe">b</tspan>"#);
    assert!(same(&y, &[50.0]), "{y:?}");
}

#[test]
fn baseline_shift_in_a_style_attribute_counts() {
    let y = ys(r#"a<tspan style="baseline-shift: 10">b</tspan>"#);
    assert!(same(&y, &[50.0, 40.0]), "{y:?}");
}

#[test]
fn neighbours_with_one_style_and_one_shift_stay_one_text_and_other_shifts_do_not_merge() {
    let i = imp(&doc(r#"<text x="0" y="50" font-size="26"><tspan baseline-shift="5">a</tspan><tspan baseline-shift="5">b</tspan><tspan baseline-shift="6">c</tspan></text>"#));
    let t = texts(&i);
    assert_eq!(t.iter().map(|t| t.content.as_str()).collect::<Vec<_>>(), ["ab", "c"]);
    assert_eq!((t[0].y, t[1].y), (45.0, 44.0));
}

#[test]
fn in_vertical_text_a_shift_moves_the_column_the_way_the_glyphs_point_up() {
    let i = imp(&doc(r#"<text x="50" y="20" font-size="20" writing-mode="tb">a<tspan baseline-shift="10">b</tspan></text>"#));
    let t = texts(&i);
    assert_eq!((t[0].x, t[1].x), (50.0, 60.0));
    assert!((t[1].y - (20.0 + width("a", 20.0, false))).abs() < 1e-9, "{}", t[1].y);
}

#[test]
fn a_text_path_shift_moves_the_baseline_across_the_path_and_ends_with_the_path() {
    let svg = |attrs: &str, inner: &str| doc(&format!(r##"<defs><path id="p" d="M 0 0 L 300 0"/></defs><text font-size="24"><textPath href="#p" {attrs}>{inner}</textPath>z</text>"##));
    let i = imp(&svg(r#"baseline-shift="10""#, "a"));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let t = texts(&i);
    assert!(t[0].path.is_some() && t[0].y == -10.0, "{:?}", t[0].y);
    // The text after the path is flat and unshifted.
    assert!(t[1].path.is_none() && t[1].y == 0.0, "{:?}", t[1].y);
    let span = imp(&svg("", r#"a<tspan baseline-shift="sub">b</tspan>"#));
    let t = texts(&span);
    assert_eq!(t[0].y, 0.0);
    assert!((t[1].y - 24.0 * 0.075).abs() < 1e-9, "{}", t[1].y);
}

#[test]
fn a_shifted_import_survives_write_and_parse() {
    let i = imp(&doc(r#"<text x="0" y="50" font-size="26">a<tspan baseline-shift="super" fill="red">b</tspan></text>"#));
    let text_src = msx_parser::scene_to_msx(&i.scene).expect("written");
    let back = msx_parser::parse_scene(&text_src).expect("parsed");
    let ys: Vec<f64> = back.elements.iter().map(|e| text(e).y).collect();
    assert!((ys[0] - 50.0).abs() < 1e-3 && (ys[1] - (50.0 - 26.0 * 0.35)).abs() < 1e-3, "{ys:?}");
}

/// The baseline of every text of `body`, a `text` at y 50 with a font size of 26.
fn baselines(body: &str) -> Vec<Option<String>> {
    let i = imp(&doc(&format!(r#"<text x="0" y="50" font-size="26">{body}</text>"#)));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    texts(&i).iter().map(|t| t.style.dominant_baseline.clone()).collect()
}

fn some(words: &[&str]) -> Vec<Option<String>> {
    words.iter().map(|w| Some(w.to_string())).collect()
}

#[test]
fn alignment_baseline_words_pick_the_baseline_of_the_text() {
    for (word, want) in [
        ("hanging", "hanging"),
        ("middle", "middle"),
        ("central", "central"),
        ("mathematical", "mathematical"),
        ("ideographic", "ideographic"),
        ("before-edge", "text-before-edge"),
        ("text-before-edge", "text-before-edge"),
        ("text-top", "text-before-edge"),
        ("after-edge", "text-after-edge"),
        ("text-after-edge", "text-after-edge"),
        ("text-bottom", "text-after-edge"),
    ] {
        let i = imp(&doc(&format!(r#"<text x="0" y="50" alignment-baseline="{word}">Text</text>"#)));
        assert!(i.warnings.is_empty(), "{word}: {:?}", i.warnings);
        assert_eq!(text(&i.scene.elements[0]).style.dominant_baseline.as_deref(), Some(want), "{word}");
    }
}

#[test]
fn auto_baseline_and_unknown_words_leave_the_baseline_alone() {
    for word in ["auto", "baseline", "alphabetic", "qwe"] {
        let i = imp(&doc(&format!(r#"<text x="0" y="50" alignment-baseline="{word}">Text</text>"#)));
        assert_eq!(text(&i.scene.elements[0]).style.dominant_baseline, None, "{word}");
    }
    let kept = imp(&doc(r#"<text x="0" y="50" dominant-baseline="middle" alignment-baseline="auto">Text</text>"#));
    assert_eq!(text(&kept.scene.elements[0]).style.dominant_baseline.as_deref(), Some("middle"));
    let alphabetic = imp(&doc(r#"<text x="0" y="50" dominant-baseline="middle" alignment-baseline="alphabetic">Text</text>"#));
    assert_eq!(text(&alphabetic.scene.elements[0]).style.dominant_baseline, None);
}

#[test]
fn alignment_baseline_is_not_inherited_but_inherit_takes_the_parent_value() {
    let g = imp(&doc(r#"<g alignment-baseline="hanging"><text x="0" y="50">Text</text></g>"#));
    assert_eq!(text(&g.scene.elements[0]).style.dominant_baseline, None);
    let inherit = imp(&doc(r#"<g alignment-baseline="hanging"><text x="0" y="50" alignment-baseline="inherit">Text</text></g>"#));
    assert_eq!(text(&inherit.scene.elements[0]).style.dominant_baseline.as_deref(), Some("hanging"));
    let two = imp(&doc(r#"<g alignment-baseline="central"><g alignment-baseline="inherit"><text x="0" y="50" alignment-baseline="inherit">Text</text></g></g>"#));
    assert_eq!(text(&two.scene.elements[0]).style.dominant_baseline.as_deref(), Some("central"));
    let none = imp(&doc(r#"<text x="0" y="50" alignment-baseline="inherit">Text</text>"#));
    assert_eq!(text(&none.scene.elements[0]).style.dominant_baseline, None);
}

#[test]
fn a_span_with_its_own_alignment_is_its_own_text() {
    let b = baselines(r#"Some <tspan alignment-baseline="hanging">long</tspan> text"#);
    assert_eq!(b, [None, Some("hanging".to_string()), None]);
}

#[test]
fn what_is_inside_an_aligned_span_goes_with_it() {
    let b = baselines(r#"a<tspan alignment-baseline="hanging">b<tspan fill="red">c</tspan></tspan>"#);
    assert_eq!(b, [None, Some("hanging".to_string()), Some("hanging".to_string())]);
    // An aligned text carries its spans.
    let i = imp(&doc(r#"<text x="0" y="50" alignment-baseline="middle">a<tspan fill="red">b</tspan></text>"#));
    assert_eq!(texts(&i).iter().map(|t| t.style.dominant_baseline.as_deref()).collect::<Vec<_>>(), [Some("middle"), Some("middle")]);
}

#[test]
fn the_innermost_alignment_wins() {
    let b = baselines(r#"<tspan alignment-baseline="hanging">a<tspan alignment-baseline="middle">b</tspan></tspan>"#);
    assert_eq!(b, some(&["hanging", "middle"]));
}

#[test]
fn alignment_and_baseline_shift_add_up() {
    let i = imp(&doc(r#"<text x="0" y="50" font-size="24">Some<tspan alignment-baseline="hanging" baseline-shift="-20">long</tspan></text>"#));
    let t = texts(&i);
    assert_eq!(t[1].style.dominant_baseline.as_deref(), Some("hanging"));
    assert_eq!(t[1].y, 70.0);
}

#[test]
fn alignment_baseline_in_a_style_attribute_counts() {
    let b = baselines(r#"a<tspan style="alignment-baseline: middle">b</tspan>"#);
    assert_eq!(b, [None, Some("middle".to_string())]);
}

#[test]
fn a_text_path_takes_the_alignment_of_its_element() {
    let i = imp(&doc(r##"<defs><path id="p" d="M 0 0 L 300 0"/></defs><text font-size="24"><textPath href="#p" alignment-baseline="middle">a</textPath><textPath href="#p">b</textPath></text>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let t = texts(&i);
    assert!(t[0].path.is_some() && t[1].path.is_some());
    assert_eq!((t[0].style.dominant_baseline.as_deref(), t[1].style.dominant_baseline.as_deref()), (Some("middle"), None));
}

fn mode(t: &Text) -> Option<WritingMode> {
    t.style.writing_mode
}

#[test]
fn writing_mode_words_pick_vertical_or_horizontal() {
    for (word, vertical) in [("tb", true), ("tb-rl", true), ("vertical-rl", true), ("vertical-lr", true), ("lr", false), ("lr-tb", false), ("rl", false), ("rl-tb", false), ("horizontal-tb", false), ("random", false)] {
        let i = imp(&doc(&format!(r#"<text x="40" y="100" writing-mode="{word}">Text</text>"#)));
        assert!(i.warnings.is_empty(), "{word}: {:?}", i.warnings);
        let t = text(&i.scene.elements[0]);
        assert_eq!(mode(t) == Some(WritingMode::Vertical), vertical, "{word}");
        assert_eq!((t.x, t.y), (40.0, 100.0), "{word}");
    }
}

#[test]
fn writing_mode_is_inherited_by_the_text_and_ignored_on_a_tspan() {
    let i = imp(&doc(r#"<g writing-mode="tb"><text x="120" y="30">Text</text></g>"#));
    assert_eq!(mode(text(&i.scene.elements[0])), Some(WritingMode::Vertical));
    let on_span = imp(&doc(r#"<text x="40" y="100"><tspan writing-mode="tb">Text</tspan></text>"#));
    assert_eq!(mode(text(&on_span.scene.elements[0])), None);
}

#[test]
fn vertical_spans_are_placed_down_the_column() {
    let i = imp(&doc(r#"<text x="50" y="20" font-size="20" writing-mode="tb">ab<tspan fill="red">cd</tspan></text>"#));
    let t = texts(&i);
    assert_eq!(t.len(), 2);
    assert!(t.iter().all(|t| t.x == 50.0 && mode(t) == Some(WritingMode::Vertical)));
    assert_eq!(t[0].y, 20.0);
    assert!((t[1].y - (20.0 + width("ab", 20.0, false))).abs() < 1e-9, "{}", t[1].y);
}

#[test]
fn in_vertical_text_dx_moves_the_column_and_dy_moves_along_the_text() {
    let i = imp(&doc(r#"<text x="70" y="40" font-size="48" writing-mode="tb"><tspan dx="50">Text</tspan></text>"#));
    let t = text(&i.scene.elements[0]);
    assert_eq!((t.x, t.y), (120.0, 40.0));
    let j = imp(&doc(r#"<text x="70" y="40" font-size="48" writing-mode="tb"><tspan dy="30">Text</tspan></text>"#));
    let u = text(&j.scene.elements[0]);
    assert_eq!((u.x, u.y), (70.0, 70.0));
}

#[test]
fn a_vertical_tspan_with_only_x_continues_down_from_where_the_pen_stopped() {
    let i = imp(&doc(r#"<text dy="40" font-size="48" writing-mode="tb"><tspan x="125" fill="red">Text</tspan><tspan x="125" dy="-105">Text</tspan></text>"#));
    let t = texts(&i);
    assert_eq!(t.len(), 2);
    assert_eq!((t[0].x, t[0].y), (125.0, 40.0));
    assert!((t[1].y - (40.0 + width("Text", 48.0, false) - 105.0)).abs() < 1e-9, "{}", t[1].y);
    assert_eq!(t[1].x, 125.0);
}

#[test]
fn vertical_text_keeps_its_anchor_along_y() {
    let i = imp(&doc(r#"<text x="120" y="100" text-anchor="middle" writing-mode="tb">Text</text>"#));
    let t = text(&i.scene.elements[0]);
    assert_eq!((t.x, t.y), (120.0, 100.0));
    assert_eq!(t.style.text_anchor, Some(TextAnchor::Middle));
}

#[test]
fn decoration_on_one_span_reaches_only_that_span() {
    let i = imp(&doc(r#"<text x="0" y="10">a<tspan text-decoration="underline">b</tspan></text>"#));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let t = texts(&i);
    assert_eq!(t.len(), 2);
    assert_eq!((t[0].style.text_decoration, t[1].style.text_decoration.map(|d| d.underline)), (None, Some(true)));
}

#[test]
fn radial_gradient_fr_and_an_outside_focal_point_are_carried() {
    let i = imp(&doc(
        r##"<defs><radialGradient id="r" cx="0.2" cy="0.2" r="0.2" fx="0.9" fy="0.9" fr="0.1"><stop offset="0" stop-color="#fff"/><stop offset="1" stop-color="#000"/></radialGradient></defs>
            <rect width="10" height="10" fill="url(#r)"/>"##,
    ));
    assert!(i.warnings.is_empty(), "nothing to report: {:?}", i.warnings);
    let Def::RadialGradient(g) = &i.scene.defs[0] else { panic!("radial") };
    assert_eq!((g.fx, g.fy), (0.9, 0.9), "the focal point is carried as written");
    assert_eq!(g.fr, 0.1);
    // Percentages, user units, and the values that count as no fr.
    for (attr, units, want) in [("fr=\"10%\"", "", 0.1), ("fr=\"-1\"", "", 0.0), ("fr=\"0\"", "", 0.0), ("fr=\"20\"", "gradientUnits=\"userSpaceOnUse\" ", 20.0), ("", "", 0.0)] {
        let i = imp(&doc(&format!(
            r##"<defs><radialGradient id="r" {units}cx="0.5" cy="0.5" r="0.5" {attr}><stop offset="0" stop-color="#fff"/><stop offset="1" stop-color="#000"/></radialGradient></defs>
                <rect width="10" height="10" fill="url(#r)"/>"##,
        )));
        let Def::RadialGradient(g) = &i.scene.defs[0] else { panic!("radial") };
        assert!((g.fr - want).abs() < 1e-9, "{attr} {units}: {}", g.fr);
    }
}

#[test]
fn bounding_box_gradient_on_an_empty_box_uses_the_fallback_color() {
    let i = imp(&doc(
        r##"<defs><linearGradient id="g"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient></defs>
            <line x1="0" y1="5" x2="10" y2="5" stroke="url(#g) #00ff00" stroke-width="2"/>
            <line x1="0" y1="9" x2="10" y2="9" stroke="url(#g)" stroke-width="2"/>"##,
    ));
    let Element::Line(a) = &i.scene.elements[0] else { panic!("line") };
    assert_eq!(stroke(&a.style), Color::rgb(0, 255, 0), "SVG paints the fallback when the box is empty");
    let Element::Line(b) = &i.scene.elements[1] else { panic!("line") };
    assert_eq!(b.style.stroke, Some(Paint::None), "and nothing when there is none");
    assert!(i.scene.defs.is_empty());
}

// ── clip-path, symbol and nested svg viewports, animation ────────────────────

fn layer(e: &Element) -> &Layer {
    match e {
        Element::Layer(l) => l,
        other => panic!("expected a layer, got {other:?}"),
    }
}

/// The geometry of a clip rect: `(x, y, width, height)`.
fn clip_rect(e: &Element) -> (f64, f64, f64, f64) {
    let r = rect(e);
    (r.x, r.y, r.width, r.height)
}

#[test]
fn clip_path_in_user_space_wraps_the_shape_in_a_clipped_layer() {
    let i = imp(&doc(r##"<defs><clipPath id="c"><rect x="10" y="10" width="30" height="30"/></clipPath></defs>
        <rect width="100" height="100" fill="red" clip-path="url(#c)"/>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert_eq!(i.scene.elements.len(), 1);
    let l = layer(&i.scene.elements[0]);
    let clip = l.clip_path.as_ref().expect("a clip path");
    assert_eq!(clip.len(), 1);
    assert_eq!(clip_rect(&clip[0]), (10.0, 10.0, 30.0, 30.0));
    assert_eq!(l.children.len(), 1);
    assert_eq!(rect(&l.children[0]).width, 100.0);
}

#[test]
fn clip_path_on_a_transformed_shape_moves_the_transform_to_the_layer() {
    let i = imp(&doc(r##"<defs><clipPath id="c"><rect width="10" height="10"/></clipPath></defs>
        <rect width="20" height="20" transform="translate(5 6)" clip-path="url(#c)"/>"##));
    let l = layer(&i.scene.elements[0]);
    assert!(matches!(l.transform, Some(Transform::Translate { x, y }) if x == 5.0 && y == 6.0), "{:?}", l.transform);
    assert!(rect(&l.children[0]).transform.is_none(), "the shape no longer carries it");
}

#[test]
fn clip_path_on_a_group_clips_the_whole_group() {
    let i = imp(&doc(r##"<defs><clipPath id="c"><circle cx="5" cy="5" r="5"/></clipPath></defs>
        <g clip-path="url(#c)" transform="translate(3 4)"><rect width="9" height="9"/><rect x="20" width="9" height="9"/></g>"##));
    let l = layer(&i.scene.elements[0]);
    assert!(l.clip_path.is_some());
    assert_eq!(l.children.len(), 2);
    assert!(l.transform.is_some());
}

#[test]
fn clip_path_object_bounding_box_units_map_the_unit_square_onto_the_shape() {
    let i = imp(&doc(r##"<defs><clipPath id="c" clipPathUnits="objectBoundingBox"><rect width="0.5" height="1"/></clipPath></defs>
        <rect x="20" y="10" width="40" height="20" clip-path="url(#c)"/>"##));
    let l = layer(&i.scene.elements[0]);
    let clip = l.clip_path.as_ref().unwrap();
    let Element::Group(g) = &clip[0] else { panic!("the unit square group") };
    let m = g.transform.as_ref().expect("bbox transform").to_matrix();
    let (x, y) = geom::apply(m, 0.5, 1.0);
    assert!(close(x, 40.0) && close(y, 30.0), "got ({x}, {y})");
    let (x0, y0) = geom::apply(m, 0.0, 0.0);
    assert!(close(x0, 20.0) && close(y0, 10.0));
}

#[test]
fn clip_path_object_bounding_box_on_an_empty_box_clips_everything() {
    let i = imp(&doc(r##"<defs><clipPath id="c" clipPathUnits="objectBoundingBox"><rect width="1" height="1"/></clipPath></defs>
        <g clip-path="url(#c)"><line x1="0" y1="0" x2="10" y2="0" stroke="red"/></g>"##));
    let l = layer(&i.scene.elements[0]);
    assert_eq!(l.clip_path.as_ref().map(Vec::len), Some(0));
}

#[test]
fn clip_path_uses_clip_rule_and_ignores_paint() {
    let i = imp(&doc(r##"<defs><clipPath id="c" clip-rule="evenodd"><rect width="5" height="5" fill="none" stroke="red" stroke-width="3" opacity=".1" fill-rule="nonzero"/>
            <circle cx="9" cy="9" r="2" clip-rule="nonzero"/></clipPath></defs>
        <rect width="20" height="20" clip-path="url(#c)"/>"##));
    let clip = layer(&i.scene.elements[0]).clip_path.as_ref().unwrap();
    let r = rect(&clip[0]);
    assert_eq!(r.style.fill_rule, Some(msx_ast::FillRule::EvenOdd), "clip-rule is inherited from the clipPath");
    assert_eq!(r.style.stroke, Some(Paint::None));
    assert_eq!(r.style.opacity, Some(1.0));
    let Element::Circle(c) = &clip[1] else { panic!("circle") };
    assert_eq!(c.style.fill_rule, None, "nonzero is the default and stays unwritten");
}

#[test]
fn clip_path_only_takes_shapes_with_an_area_text_and_use_of_those() {
    let i = imp(&doc(r##"<defs><clipPath id="c">
            <line x1="0" y1="0" x2="9" y2="9"/><g><rect width="9" height="9"/></g><image href="a.png" width="3" height="3"/>
            <rect id="ok" width="4" height="4"/><rect width="4" height="4" visibility="hidden"/><rect width="4" height="4" display="none"/>
            <text x="1" y="9">A</text><use href="#ok" x="10"/></clipPath>
          <symbol id="sym"><rect width="2" height="2"/></symbol><clipPath id="d"><use href="#sym"/></clipPath></defs>
        <rect width="20" height="20" clip-path="url(#c)"/><rect width="20" height="20" clip-path="url(#d)"/>"##));
    let c = layer(&i.scene.elements[0]).clip_path.as_ref().unwrap();
    assert_eq!(c.len(), 3, "rect, text and the use of the rect: {c:?}");
    assert!(matches!(c[1], Element::Text(_)));
    let d = layer(&i.scene.elements[1]).clip_path.as_ref().unwrap();
    assert!(d.is_empty(), "a use of a symbol is not a valid child");
}

#[test]
fn clip_path_on_a_clip_path_nests_a_second_layer() {
    let i = imp(&doc(r##"<defs><clipPath id="a" clip-path="url(#b)"><rect width="30" height="30"/></clipPath>
        <clipPath id="b"><rect width="10" height="40"/></clipPath></defs>
        <rect width="50" height="50" clip-path="url(#a)"/>"##));
    let outer = layer(&i.scene.elements[0]);
    assert_eq!(clip_rect(&outer.clip_path.as_ref().unwrap()[0]), (0.0, 0.0, 30.0, 30.0));
    let inner = layer(&outer.children[0]);
    assert_eq!(clip_rect(&inner.clip_path.as_ref().unwrap()[0]), (0.0, 0.0, 10.0, 40.0));
    assert_eq!(rect(&inner.children[0]).width, 50.0);
}

#[test]
fn unusable_clip_references_are_reported_and_draw_unclipped() {
    let i = imp(&doc(r##"<defs><clipPath id="self" clip-path="url(#self)"><rect width="5" height="5"/></clipPath><rect id="notclip" width="1" height="1"/></defs>
        <rect width="9" height="9" clip-path="url(#missing)"/>
        <rect width="9" height="9" clip-path="url(#notclip)"/>
        <rect width="9" height="9" clip-path="circle(5px)"/>
        <rect width="9" height="9" clip-path="url(#self)"/>"##));
    for needle in ["#missing", "#notclip", "circle(5px)", "refers back to itself"] {
        assert!(has_warning(&i, needle), "no warning for {needle}: {:?}", i.warnings);
    }
    assert!(i.scene.elements.iter().any(|e| matches!(e, Element::Rect(_))), "the unclipped rects are still drawn");
}

#[test]
fn symbol_viewport_clips_content_that_overflows_it() {
    // viewBox 0 0 10 10 scaled to the 100 by 100 use: the viewport is (0, 0, 10, 10) in symbol space.
    let i = imp(&doc(r##"<symbol id="s" viewBox="0 0 10 10"><rect width="20" height="20"/></symbol><use href="#s" width="100" height="100"/>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let l = layer(&i.scene.elements[0]);
    assert_eq!(clip_rect(&l.clip_path.as_ref().unwrap()[0]), (0.0, 0.0, 10.0, 10.0));
    assert!(matches!(l.transform, Some(Transform::Scale { x, y }) if x == 10.0 && y == 10.0), "{:?}", l.transform);
}

#[test]
fn symbol_without_a_viewbox_clips_to_the_use_viewport() {
    let i = imp(&doc(r##"<symbol id="s"><rect x="-20" y="-10" width="120" height="120"/></symbol><use href="#s"/>"##));
    let l = layer(&i.scene.elements[0]);
    assert_eq!(clip_rect(&l.clip_path.as_ref().unwrap()[0]), (0.0, 0.0, 100.0, 100.0));
}

#[test]
fn viewport_clip_is_skipped_when_the_content_fits_or_overflow_is_visible() {
    let fits = imp(&doc(r##"<symbol id="s" viewBox="0 0 24 24"><rect x="2" y="2" width="20" height="20"/></symbol><use href="#s" width="48" height="48"/>"##));
    assert!(matches!(fits.scene.elements[0], Element::Group(_)), "no layer for content that fits: {:?}", fits.scene.elements[0]);
    let visible = imp(&doc(r##"<symbol id="s" overflow="visible" viewBox="0 0 10 10"><rect width="20" height="20"/></symbol><use href="#s" width="100" height="100"/>"##));
    assert!(matches!(visible.scene.elements[0], Element::Group(_)));
    let auto = imp(&doc(r##"<defs><svg id="n" width="10" height="10" style="overflow:auto"><circle cx="5" cy="5" r="30"/></svg></defs><use href="#n"/>"##));
    assert!(!matches!(auto.scene.elements[0], Element::Layer(_)));
}

#[test]
fn stroke_poking_over_the_viewport_edge_is_clipped() {
    let i = imp(&doc(r##"<symbol id="s" viewBox="0 0 10 10"><rect width="10" height="10" fill="none" stroke="red" stroke-width="4"/></symbol><use href="#s" width="10" height="10"/>"##));
    assert!(matches!(i.scene.elements[0], Element::Layer(_)), "the outline reaches 2 units past the edge");
}

#[test]
fn text_inside_a_symbol_is_clipped_because_its_extent_is_unknown() {
    let i = imp(&doc(r##"<symbol id="s" viewBox="0 0 10 10"><text x="1" y="5">Hello there</text></symbol><use href="#s" width="10" height="10"/>"##));
    assert!(matches!(i.scene.elements[0], Element::Layer(_)));
}

#[test]
fn nested_svg_viewport_clips_through_a_use_size() {
    let i = imp(&doc(r##"<defs><svg id="s"><circle cx="10" cy="10" r="30"/></svg></defs><use href="#s" width="20" height="20"/>"##));
    let l = layer(&i.scene.elements[0]);
    assert_eq!(clip_rect(&l.clip_path.as_ref().unwrap()[0]), (0.0, 0.0, 20.0, 20.0));
    let plain = imp(&doc(r##"<svg x="5" y="5" width="30" height="30"><circle cx="10" cy="10" r="5"/></svg>"##));
    assert!(!matches!(plain.scene.elements[0], Element::Layer(_)));
}

#[test]
fn animations_without_a_channel_are_reported_instead_of_dropped_silently() {
    let i = imp(&doc(r##"<style>@keyframes spin { to { width: 9px } } .a { animation: spin 2s infinite }</style>
        <rect width="5" height="5"><animate attributeName="d" from="5" to="9" dur="1s"/></rect>
        <circle class="a" r="3"/><g><animateTransform attributeName="transform" type="skewX" to="30" dur="1s"/><rect width="1" height="1"/></g>
        <rect width="5" height="5"><set attributeName="points" to="9"/></rect>"##));
    for needle in ["keyframe property width", "<animate>", "CSS animation", "<animateTransform>", "<set>"] {
        assert!(has_warning(&i, needle), "no warning for {needle}: {:?}", i.warnings);
    }
    assert!(i.scene.elements.len() >= 3, "the static frame is still drawn");
    assert!(i.scene.animations.is_empty() && i.scene.duration == 0.0);
}

#[test]
fn clipped_imports_survive_write_and_parse() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="60">
        <defs><clipPath id="c" clip-rule="evenodd"><path d="M0 0H40V40H0Z M10 10H30V30H10Z"/><circle cx="60" cy="30" r="9"/></clipPath>
        <clipPath id="o" clipPathUnits="objectBoundingBox"><rect width=".5" height="1"/></clipPath></defs>
        <rect width="80" height="60" fill="#f00" clip-path="url(#c)"/>
        <g clip-path="url(#o)" transform="translate(5 5)"><rect width="40" height="20" fill="#00f"/></g></svg>"##;
    let i = imp(svg);
    let text = msx_parser::scene_to_msx(&i.scene).expect("written");
    let back = msx_parser::parse_scene(&text).expect("parsed");
    assert_eq!(format!("{:?}", i.scene.elements), format!("{:?}", back.elements));
}

#[test]
fn use_that_sets_only_a_width_keeps_the_nested_svg_height() {
    let i = imp(&doc(r##"<defs><svg id="s" x="40" y="40" width="80" height="80"><circle cx="100" cy="100" r="120"/></svg></defs><use href="#s" width="100"/>"##));
    let l = layer(&i.scene.elements[0]);
    assert_eq!(clip_rect(&l.clip_path.as_ref().unwrap()[0]), (0.0, 0.0, 100.0, 80.0));
}

#[test]
fn symbol_viewport_follows_a_view_box_that_does_not_start_at_the_origin() {
    // The viewBox covers -100..100, so content past 100 is clipped and 20..100 stays.
    let i = imp(&doc(r##"<symbol id="s" viewBox="-100 -100 200 200"><rect x="20" y="20" width="160" height="160"/></symbol><use href="#s" width="100" height="100"/>"##));
    let l = layer(&i.scene.elements[0]);
    assert_eq!(clip_rect(&l.clip_path.as_ref().unwrap()[0]), (-100.0, -100.0, 200.0, 200.0));
}

#[test]
fn hidden_shapes_still_count_toward_an_object_bounding_box_clip() {
    let svg = r##"<clipPath id="c" clipPathUnits="objectBoundingBox"><circle cx=".5" cy=".5" r=".45"/></clipPath>
        <g clip-path="url(#c)"><rect x="20" y="20" width="160" height="160" fill="red" visibility="hidden"/><rect x="40" y="40" width="120" height="120" fill="green"/></g>"##;
    let i = imp(&doc(svg));
    let l = layer(&i.scene.elements[0]);
    let Element::Group(g) = &l.clip_path.as_ref().unwrap()[0] else { panic!("bbox group") };
    let m = g.transform.as_ref().unwrap().to_matrix();
    let (x1, y1) = geom::apply(m, 1.0, 1.0);
    assert!(close(x1, 180.0) && close(y1, 180.0), "the hidden rect sets the box: ({x1}, {y1})");
    assert_eq!(l.children.len(), 2);
    assert_eq!(rect(&l.children[0]).style.fill, Some(Paint::None), "the hidden rect draws nothing");
    // Without such a clip path, hidden shapes are dropped as before.
    let plain = imp(&doc(r#"<g><rect width="9" height="9" visibility="hidden"/><rect width="5" height="5"/></g>"#));
    assert_eq!(plain.scene.elements.len(), 1);
}

// ── mask ─────────────────────────────────────────────────────────────────────

fn mask_of(e: &Element) -> (&Vec<Element>, MaskType) {
    let l = layer(e);
    (l.mask.as_ref().expect("a mask"), l.mask_type)
}

#[test]
fn mask_wraps_the_shape_in_a_layer_with_the_mask_content() {
    let i = imp(&doc(r##"<defs><mask id="m"><rect x="10" y="10" width="30" height="30" fill="white"/></mask></defs>
        <rect x="10" y="10" width="50" height="50" fill="red" mask="url(#m)"/>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let (content, kind) = mask_of(&i.scene.elements[0]);
    assert_eq!(kind, MaskType::Luminance);
    assert_eq!(content.len(), 1);
    assert_eq!(rect(&content[0]).width, 30.0, "content inside the region needs no clip layer");
    assert_eq!(rect(&layer(&i.scene.elements[0]).children[0]).width, 50.0);
}

#[test]
fn mask_region_defaults_to_120_percent_of_the_box_and_clips_larger_content() {
    // The box is (10, 10, 50, 50), so the region is 5 to 65.
    let i = imp(&doc(r##"<defs><mask id="m"><rect width="100" height="100" fill="white"/></mask></defs>
        <rect x="10" y="10" width="50" height="50" mask="url(#m)"/>"##));
    let (content, _) = mask_of(&i.scene.elements[0]);
    let clip = layer(&content[0]).clip_path.as_ref().expect("the region clips the content");
    assert_eq!(clip_rect(&clip[0]), (5.0, 5.0, 60.0, 60.0));
}

#[test]
fn mask_user_space_region_and_percent_units() {
    let i = imp(&doc(r##"<defs><mask id="m" maskUnits="userSpaceOnUse" x="0" y="0" width="40" height="30"><rect width="100" height="100" fill="white"/></mask></defs>
        <rect width="80" height="80" mask="url(#m)"/>"##));
    let (content, _) = mask_of(&i.scene.elements[0]);
    assert_eq!(clip_rect(&layer(&content[0]).clip_path.as_ref().unwrap()[0]), (0.0, 0.0, 40.0, 30.0));
    let pct = imp(&doc(r##"<defs><mask id="m" x="0%" y="0%" width="50%" height="100%"><rect width="100" height="100" fill="white"/></mask></defs>
        <rect x="20" y="0" width="40" height="40" mask="url(#m)"/>"##));
    let (c, _) = mask_of(&pct.scene.elements[0]);
    assert_eq!(clip_rect(&layer(&c[0]).clip_path.as_ref().unwrap()[0]), (20.0, 0.0, 20.0, 40.0));
}

#[test]
fn mask_content_units_object_bounding_box_map_the_unit_square() {
    let i = imp(&doc(r##"<defs><mask id="m" maskContentUnits="objectBoundingBox"><rect width="0.5" height="1" fill="white"/></mask></defs>
        <rect x="20" y="10" width="40" height="20" mask="url(#m)"/>"##));
    let (content, _) = mask_of(&i.scene.elements[0]);
    let Element::Group(g) = &content[0] else { panic!("unit square group") };
    let (x, y) = geom::apply(g.transform.as_ref().unwrap().to_matrix(), 0.5, 1.0);
    assert!(close(x, 40.0) && close(y, 30.0), "({x}, {y})");
}

#[test]
fn mask_type_comes_from_the_attribute_or_the_style() {
    let attr = imp(&doc(r##"<defs><mask id="m" mask-type="alpha"><rect width="9" height="9"/></mask></defs><rect width="9" height="9" mask="url(#m)"/>"##));
    assert_eq!(mask_of(&attr.scene.elements[0]).1, MaskType::Alpha);
    let style = imp(&doc(r##"<defs><mask id="m" style="mask-type:alpha"><rect width="9" height="9"/></mask></defs><rect width="9" height="9" mask="url(#m)"/>"##));
    assert_eq!(mask_of(&style.scene.elements[0]).1, MaskType::Alpha);
    let bad = imp(&doc(r##"<defs><mask id="m" mask-type="nonsense"><rect width="9" height="9"/></mask></defs><rect width="9" height="9" mask="url(#m)"/>"##));
    assert_eq!(mask_of(&bad.scene.elements[0]).1, MaskType::Luminance);
}

#[test]
fn mask_content_keeps_its_own_paint_and_effects() {
    let i = imp(&doc(r##"<defs><linearGradient id="g"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient>
        <mask id="m"><rect x="10" y="10" width="20" height="20" fill="url(#g)" opacity=".5"/></mask></defs>
        <rect x="10" y="10" width="20" height="20" mask="url(#m)"/>"##));
    let (content, _) = mask_of(&i.scene.elements[0]);
    let r = rect(&content[0]);
    assert!(matches!(r.style.fill, Some(Paint::Ref(_))), "{:?}", r.style.fill);
    assert_eq!(r.style.opacity, Some(0.5));
}

#[test]
fn mask_on_a_mask_nests_a_masked_layer_in_the_content() {
    let i = imp(&doc(r##"<defs><mask id="a" mask="url(#b)"><rect x="10" y="10" width="20" height="20" fill="white"/></mask>
        <mask id="b" mask-type="alpha"><rect x="10" y="10" width="10" height="20"/></mask></defs>
        <rect x="10" y="10" width="20" height="20" mask="url(#a)"/>"##));
    let (content, kind) = mask_of(&i.scene.elements[0]);
    assert_eq!(kind, MaskType::Luminance);
    let inner = layer(&content[0]);
    assert_eq!(inner.mask_type, MaskType::Alpha);
    assert_eq!(inner.mask.as_ref().map(Vec::len), Some(1));
    assert_eq!(rect(&inner.children[0]).width, 20.0);
}

#[test]
fn mask_on_a_transformed_shape_or_a_group_keeps_the_space() {
    let i = imp(&doc(r##"<defs><mask id="m"><rect width="9" height="9" fill="white"/></mask></defs>
        <rect width="9" height="9" transform="translate(5 6)" mask="url(#m)"/>
        <g mask="url(#m)" transform="translate(1 2)"><rect width="3" height="3"/><rect x="5" width="3" height="3"/></g>"##));
    let a = layer(&i.scene.elements[0]);
    assert!(matches!(a.transform, Some(Transform::Translate { x, y }) if x == 5.0 && y == 6.0));
    assert!(rect(&a.children[0]).transform.is_none());
    let g = layer(&i.scene.elements[1]);
    assert!(g.mask.is_some() && g.transform.is_some() && g.children.len() == 2);
}

#[test]
fn unusable_masks_are_reported_or_hide_the_element() {
    let i = imp(&doc(r##"<defs><mask id="self"><rect width="5" height="5" fill="white" mask="url(#self)"/></mask><rect id="notmask" width="1" height="1"/>
        <mask id="empty" maskUnits="userSpaceOnUse" x="0" y="0" width="0" height="10"><rect width="5" height="5"/></mask></defs>
        <rect width="9" height="9" mask="url(#missing)"/>
        <rect width="9" height="9" mask="url(#notmask)"/>
        <rect width="9" height="9" mask="url(#self)"/>
        <rect width="9" height="9" mask="url(#empty)"/>"##));
    for needle in ["#missing", "#notmask", "refers back to itself"] {
        assert!(has_warning(&i, needle), "no warning for {needle}: {:?}", i.warnings);
    }
    let hidden = i.scene.elements.iter().filter_map(|e| if let Element::Layer(l) = e { Some(l) } else { None }).find(|l| l.mask.as_ref().is_some_and(Vec::is_empty));
    assert!(hidden.is_some(), "an empty region leaves a mask with nothing in it, which hides the element");
    let line = imp(&doc(r##"<defs><mask id="m"><rect width="9" height="9" fill="white"/></mask></defs><line x1="0" y1="5" x2="20" y2="5" stroke="red" mask="url(#m)"/>"##));
    assert_eq!(layer(&line.scene.elements[0]).mask.as_ref().map(Vec::len), Some(0), "a line has no box, so a box based mask hides it");
}

#[test]
fn masks_inside_a_clip_path_have_no_effect() {
    let i = imp(&doc(r##"<defs><mask id="m"><rect width="1" height="1" fill="black"/></mask><clipPath id="c"><rect width="9" height="9" mask="url(#m)"/></clipPath></defs>
        <rect width="20" height="20" clip-path="url(#c)"/>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert!(layer(&i.scene.elements[0]).mask.is_none());
}

#[test]
fn masked_imports_survive_write_and_parse() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="60">
        <defs><linearGradient id="g"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient>
        <mask id="m"><rect width="80" height="60" fill="url(#g)"/></mask>
        <mask id="a" mask-type="alpha" maskContentUnits="objectBoundingBox"><circle cx=".5" cy=".5" r=".4"/></mask></defs>
        <rect width="80" height="60" fill="#f00" mask="url(#m)"/>
        <g mask="url(#a)" transform="translate(5 5)"><rect width="40" height="20" fill="#00f"/></g></svg>"##;
    let i = imp(svg);
    let text = msx_parser::scene_to_msx(&i.scene).expect("written");
    let back = msx_parser::parse_scene(&text).expect("parsed");
    assert_eq!(format!("{:?}", i.scene.elements), format!("{:?}", back.elements));
}

// ── images ───────────────────────────────────────────────────────────────────

fn png_uri(w: u32, h: u32) -> String {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    format!("data:image/png;base64,{}", STANDARD.encode(raster::tests_support::fake_png(w, h)))
}

fn image_of(e: &Element) -> &msx_ast::Image {
    match e {
        Element::Image(i) => i,
        other => panic!("expected an image, got {other:?}"),
    }
}

fn geometry(i: &msx_ast::Image) -> (f64, f64, f64, f64) {
    (i.x, i.y, i.width, i.height)
}

#[test]
fn a_png_data_uri_becomes_an_embedded_image() {
    let i = imp(&doc(&format!(r#"<image x="5" y="6" width="40" height="20" href="{}"/>"#, png_uri(40, 20))));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let img = image_of(&i.scene.elements[0]);
    assert_eq!(geometry(img), (5.0, 6.0, 40.0, 20.0));
    assert!(matches!(&img.source, msx_ast::MediaSource::Embedded(b) if b.starts_with(&[0x89, b'P'])));
}

#[test]
fn base64_with_line_breaks_and_the_xlink_href_work() {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let b64 = STANDARD.encode(raster::tests_support::fake_png(8, 8));
    let broken: String = b64.as_bytes().chunks(12).map(|c| std::str::from_utf8(c).unwrap()).collect::<Vec<_>>().join("\n    ");
    let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="50" height="50"><image width="8" height="8" xlink:href="data:image/png;base64,
    {broken}"/></svg>"#);
    let i = imp(&svg);
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert_eq!(image_of(&i.scene.elements[0]).width, 8.0);
}

#[test]
fn a_missing_size_comes_from_the_image() {
    let uri = png_uri(40, 20);
    let both = imp(&doc(&format!(r#"<image x="1" y="2" href="{uri}"/>"#)));
    assert_eq!(geometry(image_of(&both.scene.elements[0])), (1.0, 2.0, 40.0, 20.0));
    let only_w = imp(&doc(&format!(r#"<image width="80" href="{uri}"/>"#)));
    assert_eq!(geometry(image_of(&only_w.scene.elements[0])), (0.0, 0.0, 80.0, 40.0));
    let only_h = imp(&doc(&format!(r#"<image height="10" href="{uri}"/>"#)));
    assert_eq!(geometry(image_of(&only_h.scene.elements[0])), (0.0, 0.0, 20.0, 10.0));
}

#[test]
fn preserve_aspect_ratio_is_baked_into_the_placement() {
    let uri = png_uri(40, 20);
    let place = |par: &str| {
        let i = imp(&doc(&format!(r#"<image x="10" y="20" width="100" height="100" preserveAspectRatio="{par}" href="{uri}"/>"#)));
        geometry(image_of(&i.scene.elements[0]))
    };
    assert_eq!(place("xMidYMid meet"), (10.0, 45.0, 100.0, 50.0));
    assert_eq!(place("xMinYMin meet"), (10.0, 20.0, 100.0, 50.0));
    assert_eq!(place("xMaxYMax meet"), (10.0, 70.0, 100.0, 50.0));
    assert_eq!(place("none"), (10.0, 20.0, 100.0, 100.0));
}

#[test]
fn a_slice_that_spills_is_clipped_to_the_box_and_the_transform_moves_to_the_layer() {
    let uri = png_uri(40, 20);
    let i = imp(&doc(&format!(r#"<image x="10" y="20" width="100" height="100" preserveAspectRatio="xMidYMid slice" transform="translate(3 4)" href="{uri}"/>"#)));
    let l = layer(&i.scene.elements[0]);
    assert_eq!(clip_rect(&l.clip_path.as_ref().unwrap()[0]), (10.0, 20.0, 100.0, 100.0));
    assert!(matches!(l.transform, Some(Transform::Translate { x, y }) if x == 3.0 && y == 4.0));
    let img = image_of(&l.children[0]);
    assert_eq!(geometry(img), (-40.0, 20.0, 200.0, 100.0));
    assert!(img.transform.is_none());
    let fits = imp(&doc(&format!(r#"<image width="40" height="20" preserveAspectRatio="xMidYMid slice" href="{uri}"/>"#)));
    assert!(matches!(fits.scene.elements[0], Element::Image(_)), "a slice that covers exactly needs no clip");
}

#[test]
fn image_opacity_transform_and_jpeg_are_kept() {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    let jpeg = format!("data:image/jpeg;base64,{}", STANDARD.encode(raster::tests_support::fake_jpeg(300, 200)));
    let i = imp(&doc(&format!(r#"<image width="60" height="40" opacity=".5" transform="rotate(10)" href="{jpeg}"/>"#)));
    let img = image_of(&i.scene.elements[0]);
    assert_eq!(img.style.opacity, Some(0.5));
    assert!(img.transform.is_some());
    // The mime type is not trusted: the bytes decide.
    let no_mime = imp(&doc(&format!(r#"<image width="30" href="data:;base64,{}"/>"#, STANDARD.encode(raster::tests_support::fake_jpeg(300, 200)))));
    assert_eq!(geometry(image_of(&no_mime.scene.elements[0])), (0.0, 0.0, 30.0, 20.0));
}

#[test]
fn images_take_part_in_clip_paths_and_masks() {
    let uri = png_uri(10, 10);
    let i = imp(&doc(&format!(r##"<defs><clipPath id="c"><circle cx="5" cy="5" r="4"/></clipPath></defs>
        <image x="0" y="0" width="10" height="10" transform="translate(7 8)" clip-path="url(#c)" href="{uri}"/>"##)));
    let l = layer(&i.scene.elements[0]);
    assert!(l.clip_path.is_some());
    assert!(matches!(l.transform, Some(Transform::Translate { x, y }) if x == 7.0 && y == 8.0));
    assert!(image_of(&l.children[0]).transform.is_none());
}

#[test]
fn images_msx_cannot_hold_are_reported_and_skipped() {
    let i = imp(&doc(r#"<image width="9" height="9" href="data:image/gif;base64,R0lGODlhAQABAAAAACw="/>
        <image width="9" height="9" href="data:image/svg+xml;utf8,%3Csvg xmlns='http://www.w3.org/2000/svg'/%3E"/>
        <image width="9" height="9" href="https://example.com/a.png"/>
        <image width="9" height="9" href="data:image/png;base64,@@@"/>"#));
    for needle in ["GIF", "SVG", "web address", "bad data URI"] {
        assert!(has_warning(&i, needle), "no warning for {needle}: {:?}", i.warnings);
    }
    assert!(i.scene.elements.is_empty());
}

#[test]
fn empty_or_zero_sized_images_draw_nothing_quietly() {
    let uri = png_uri(10, 10);
    let i = imp(&doc(&format!(r#"<image width="0" height="9" href="{uri}"/><image width="9" height="-1" href="{uri}"/><image width="9" height="9" href=""/><image width="9" height="9"/>"#)));
    assert!(i.scene.elements.is_empty());
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
}

#[test]
fn image_files_are_embedded_with_a_base_directory_and_kept_as_paths_without() {
    let dir = std::env::temp_dir().join(format!("msx-import-images-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("pic.png"), raster::tests_support::fake_png(30, 10)).unwrap();
    let svg = doc(r#"<image x="1" y="2" width="60" href="pic.png"/><image width="5" height="5" href="missing.png"/>"#);

    let with = import_svg_with(&svg, &ImportOptions { base_dir: Some(dir.clone()) }).unwrap();
    assert_eq!(geometry(image_of(&with.scene.elements[0])), (1.0, 2.0, 60.0, 20.0), "the height follows the embedded size");
    assert!(matches!(image_of(&with.scene.elements[0]).source, msx_ast::MediaSource::Embedded(_)));
    assert!(with.warnings.iter().any(|w| w.contains("missing.png") && w.contains("could not read")), "{:?}", with.warnings);
    assert_eq!(with.scene.elements.len(), 1, "the unreadable file is skipped");

    let without = imp(&doc(r#"<image x="1" y="2" width="60" height="20" href="pic.png"/>"#));
    assert!(matches!(&image_of(&without.scene.elements[0]).source, msx_ast::MediaSource::FileRef(p) if p == "pic.png"));
    assert!(has_warning(&without, "not embedded"));
    let sizeless = imp(&doc(r#"<image href="pic.png"/>"#));
    assert!(sizeless.scene.elements.is_empty() && has_warning(&sizeless, "size is unknown"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn imported_images_survive_write_and_parse() {
    let svg = format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80">
        <image x="10" y="10" width="100" height="60" preserveAspectRatio="xMidYMid slice" opacity=".8" href="{}"/>
        <image id="b" x="0" y="0" width="30" height="30" transform="rotate(5)" href="{}"/></svg>"##, png_uri(40, 20), png_uri(8, 8));
    let i = imp(&svg);
    let text = msx_parser::scene_to_msx(&i.scene).expect("written");
    let back = msx_parser::parse_scene(&text).expect("parsed");
    assert_eq!(format!("{:?}", i.scene.elements), format!("{:?}", back.elements));
}

// ── markers ──────────────────────────────────────────────────────────────────

/// Maps the point `(x, y)` in the marker content through a marker copy.
fn place(e: &Element, x: f64, y: f64) -> (f64, f64) {
    let m = |t: &Option<Transform>| t.as_ref().map(|t| t.to_matrix()).unwrap_or_else(msx_ast::Matrix2D::identity);
    match e {
        Element::Group(g) => geom::apply(m(&g.transform), x, y),
        Element::Layer(l) => {
            let (x, y) = match l.children.first() {
                Some(Element::Group(g)) => geom::apply(m(&g.transform), x, y),
                _ => (x, y),
            };
            geom::apply(m(&l.transform), x, y)
        }
        other => panic!("not a marker copy: {other:?}"),
    }
}

fn at(p: (f64, f64)) -> (f64, f64) {
    ((p.0 * 1000.0).round() / 1000.0, (p.1 * 1000.0).round() / 1000.0)
}

const M4: &str = r##"<defs><marker id="m" markerWidth="4" markerHeight="4" refX="2" refY="2"><rect width="4" height="4" fill="red"/></marker></defs>"##;

#[test]
fn a_marker_is_placed_at_the_vertex_and_scaled_by_the_stroke_width() {
    let i = imp(&doc(&format!(r##"{M4}<line x1="0" y1="0" x2="10" y2="0" stroke="#000" stroke-width="2" marker-end="url(#m)"/>"##)));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let l = layer(&i.scene.elements[0]);
    assert_eq!(l.children.len(), 2, "the line and one marker copy");
    assert!(matches!(l.children[0], Element::Line(_)));
    let copy = &l.children[1];
    assert_eq!(at(place(copy, 2.0, 2.0)), (10.0, 0.0), "the reference point lands on the end of the line");
    assert_eq!(at(place(copy, 4.0, 4.0)), (14.0, 4.0), "scaled by the stroke width of 2");
}

#[test]
fn start_mid_and_end_markers_go_on_the_right_vertices_in_that_order() {
    let svg = format!(r##"{M4}<polyline points="0,0 10,0 10,10 20,10" fill="none" stroke="#000" marker-start="url(#m)" marker-mid="url(#m)" marker-end="url(#m)"/>"##);
    let i = imp(&doc(&svg));
    let l = layer(&i.scene.elements[0]);
    let spots: Vec<(f64, f64)> = l.children[1..].iter().map(|c| at(place(c, 2.0, 2.0))).collect();
    assert_eq!(spots, vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (20.0, 10.0)]);
}

#[test]
fn only_the_marker_properties_that_are_set_draw() {
    let i = imp(&doc(&format!(r##"{M4}<polyline points="0,0 10,0 10,10" fill="none" stroke="#000" marker-mid="url(#m)"/>"##)));
    let l = layer(&i.scene.elements[0]);
    assert_eq!(l.children.len(), 2);
    assert_eq!(at(place(&l.children[1], 2.0, 2.0)), (10.0, 0.0));
    let none = imp(&doc(&format!(r##"{M4}<polyline points="0,0 10,0" stroke="#000"/>"##)));
    assert!(matches!(none.scene.elements[0], Element::Polyline(_)), "no markers, no layer");
}

#[test]
fn orient_auto_turns_the_marker_along_the_path() {
    let svg = r##"<defs><marker id="m" markerWidth="4" markerHeight="4" refX="0" refY="0" orient="auto" markerUnits="userSpaceOnUse"><rect width="4" height="4"/></marker></defs>
        <line x1="0" y1="0" x2="0" y2="10" stroke="#000" marker-end="url(#m)"/>"##;
    let i = imp(&doc(svg));
    let copy = &layer(&i.scene.elements[0]).children[1];
    assert_eq!(at(place(copy, 1.0, 0.0)), (0.0, 11.0), "the content x axis points down the path");
    let fixed = imp(&doc(&svg.replace(r#"orient="auto""#, r#"orient="90deg""#)));
    assert_eq!(at(place(&layer(&fixed.scene.elements[0]).children[1], 1.0, 0.0)), (0.0, 11.0));
    let reversed = imp(&doc(&svg.replace(r#"orient="auto""#, r#"orient="auto-start-reverse""#).replace("marker-end", "marker-start")));
    assert_eq!(at(place(&layer(&reversed.scene.elements[0]).children[1], 1.0, 0.0)), (0.0, -1.0), "the start marker is turned half a turn");
}

#[test]
fn marker_units_user_space_do_not_scale_with_the_stroke() {
    let svg = r##"<defs><marker id="m" markerWidth="4" markerHeight="4" refX="2" refY="2" markerUnits="userSpaceOnUse"><rect width="4" height="4"/></marker></defs>
        <line x1="0" y1="0" x2="10" y2="0" stroke="#000" stroke-width="5" marker-end="url(#m)"/>"##;
    let i = imp(&doc(svg));
    assert_eq!(at(place(&layer(&i.scene.elements[0]).children[1], 4.0, 4.0)), (12.0, 2.0));
    let zero = imp(&doc(&format!(r##"{M4}<line x1="0" y1="0" x2="10" y2="0" stroke="#000" stroke-width="0" marker-end="url(#m)"/>"##)));
    assert!(matches!(zero.scene.elements[0], Element::Line(_)), "a zero stroke width scales the marker away");
}

#[test]
fn marker_view_box_scales_the_content_into_the_marker_viewport() {
    // A 10 by 10 content box in a 20 by 20 viewport: scale 2, and the reference point is in content units.
    let svg = r##"<defs><marker id="m" markerWidth="20" markerHeight="20" viewBox="0 0 10 10" refX="5" refY="5" markerUnits="userSpaceOnUse"><rect width="10" height="10"/></marker></defs>
        <line x1="0" y1="0" x2="50" y2="0" stroke="#000" marker-end="url(#m)"/>"##;
    let i = imp(&doc(svg));
    let copy = &layer(&i.scene.elements[0]).children[1];
    assert_eq!(at(place(copy, 5.0, 5.0)), (50.0, 0.0));
    assert_eq!(at(place(copy, 10.0, 5.0)), (60.0, 0.0), "5 content units are 10 user units");
}

#[test]
fn marker_content_past_the_viewport_is_clipped_unless_overflow_is_visible() {
    let svg = |extra: &str| format!(r##"<defs><marker id="m" markerWidth="4" markerHeight="4" refX="0" refY="0" markerUnits="userSpaceOnUse" {extra}><rect width="9" height="9"/></marker></defs>
        <line x1="0" y1="0" x2="10" y2="0" stroke="#000" marker-end="url(#m)"/>"##);
    let clipped = imp(&doc(&svg("")));
    let copy = layer(&layer(&clipped.scene.elements[0]).children[1]);
    assert_eq!(clip_rect(&copy.clip_path.as_ref().unwrap()[0]), (0.0, 0.0, 4.0, 4.0));
    let visible = imp(&doc(&svg(r#"overflow="visible""#)));
    assert!(matches!(layer(&visible.scene.elements[0]).children[1], Element::Group(_)));
    let fits = imp(&doc(&format!(r##"{M4}<line x1="0" y1="0" x2="10" y2="0" stroke="#000" marker-end="url(#m)"/>"##)));
    assert!(matches!(layer(&fits.scene.elements[0]).children[1], Element::Group(_)), "content inside the viewport needs no clip");
}

#[test]
fn rects_circles_and_ellipses_get_markers_at_their_outline_vertices() {
    let all = r#"marker-start="url(#m)" marker-mid="url(#m)" marker-end="url(#m)""#;
    let rect = imp(&doc(&format!(r##"{M4}<rect x="20" y="20" width="160" height="160" fill="none" stroke="#000" {all}/>"##)));
    let spots: Vec<(f64, f64)> = layer(&rect.scene.elements[0]).children[1..].iter().map(|c| at(place(c, 2.0, 2.0))).collect();
    assert_eq!(spots, vec![(20.0, 20.0), (180.0, 20.0), (180.0, 180.0), (20.0, 180.0), (20.0, 20.0)]);
    let circle = imp(&doc(&format!(r##"{M4}<circle cx="100" cy="100" r="80" fill="none" stroke="#000" {all}/>"##)));
    assert_eq!(layer(&circle.scene.elements[0]).children.len(), 1 + 6, "the circle, then a start, four mids and an end");
}

#[test]
fn marker_properties_inherit_and_the_marker_attribute_is_ignored() {
    let inherited = imp(&doc(&format!(r##"{M4}<g marker-end="url(#m)"><path d="M0 0 L10 0" stroke="#000"/><path d="M0 5 L10 5" stroke="#000" marker-end="none"/></g>"##)));
    let l = layer(&inherited.scene.elements[0]);
    assert!(matches!(&inherited.scene.elements[1], Element::Path(_)), "the second path switches it off");
    assert_eq!(l.children.len(), 2);
    let css = imp(&doc(&format!(r##"{M4}<path d="M0 0 L10 0" stroke="#000" style="marker: url(#m)"/>"##)));
    assert_eq!(layer(&css.scene.elements[0]).children.len(), 1 + 2, "the CSS shorthand sets all three");
    let attr = imp(&doc(&format!(r##"{M4}<path d="M0 0 L10 0" stroke="#000" marker="url(#m)"/>"##)));
    assert!(matches!(attr.scene.elements[0], Element::Path(_)), "marker is valid only in CSS");
}

#[test]
fn markers_fade_clip_and_transform_with_their_shape() {
    let svg = format!(r##"{M4}<defs><clipPath id="c"><rect width="50" height="50"/></clipPath></defs>
        <line x1="0" y1="0" x2="10" y2="0" stroke="#000" opacity=".5" transform="translate(7 8)" clip-path="url(#c)" marker-end="url(#m)"/>"##);
    let i = imp(&doc(&svg));
    let l = layer(&i.scene.elements[0]);
    assert_eq!(l.opacity, 0.5, "the shape and its markers fade together");
    let Element::Line(line) = &l.children[0] else { panic!("line") };
    assert_eq!(line.style.opacity, Some(1.0));
    assert!(line.transform.is_none(), "the transform moved to the layer");
    assert!(matches!(l.transform, Some(Transform::Translate { x, y }) if x == 7.0 && y == 8.0));
    assert!(l.clip_path.is_some());
}

#[test]
fn unusable_markers_are_reported_and_cycles_stop() {
    let i = imp(&doc(r##"<defs><marker id="zero" markerWidth="0" markerHeight="4"><rect width="1" height="1"/></marker><rect id="notmarker" width="1" height="1"/>
        <marker id="loop" markerWidth="4" markerHeight="4"><path id="inner" d="M0 0 L2 2" stroke="#000" marker-end="url(#loop)"/></marker></defs>
        <path d="M0 0 L10 0" stroke="#000" marker-end="url(#missing)"/>
        <path d="M0 0 L10 0" stroke="#000" marker-end="url(#notmarker)"/>
        <path d="M0 0 L10 0" stroke="#000" marker-end="url(#zero)"/>
        <path d="M0 0 L10 0" stroke="#000" marker-end="url(#loop)"/>"##));
    for needle in ["#missing", "#notmarker", "refers back to itself"] {
        assert!(has_warning(&i, needle), "no warning for {needle}: {:?}", i.warnings);
    }
    assert_eq!(i.scene.elements.iter().filter(|e| matches!(e, Element::Path(_))).count(), 3, "the plain paths stay plain");
}

#[test]
fn a_marker_that_uses_the_shape_it_marks_still_draws_both_ends() {
    // The shape of the recursive tests: the marker content is a use of a path that has markers of its own.
    let svg = r##"<defs><marker id="a" markerWidth="6" markerHeight="6" refX="1" refY="3"><use href="#p"/></marker>
        <marker id="b" markerWidth="6" markerHeight="6" refX="5" refY="3"><use href="#p"/></marker>
        <path id="p" d="M1 1 5 3 1 5" fill="none" stroke="#00f" marker-start="url(#a)" marker-end="url(#b)"/></defs>
        <path d="M10 10 L190 190" fill="none" stroke="#0a0" stroke-width="5" marker-start="url(#a)" marker-end="url(#b)"/>"##;
    let i = imp(&doc(svg));
    let l = layer(&i.scene.elements[0]);
    assert!(l.children.len() >= 3, "the path, a start copy and an end copy: {}", l.children.len());
}

#[test]
fn imported_markers_survive_write_and_parse() {
    let svg = format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="60">{M4}
        <polyline points="5,5 40,5 40,40 80,40" fill="none" stroke="#06f" stroke-width="2" marker-start="url(#m)" marker-mid="url(#m)" marker-end="url(#m)"/></svg>"##);
    let i = imp(&svg);
    let text = msx_parser::scene_to_msx(&i.scene).expect("written");
    let back = msx_parser::parse_scene(&text).expect("parsed");
    assert_eq!(format!("{:?}", i.scene.elements), format!("{:?}", back.elements));
}

#[test]
fn overflow_inherit_takes_the_parent_value_and_falls_back_to_visible() {
    let content = r##"<marker id="m" overflow="inherit" markerWidth="4" markerHeight="4" markerUnits="userSpaceOnUse"><rect width="9" height="9"/></marker>
        <line x1="0" y1="0" x2="10" y2="0" stroke="#000" marker-end="url(#m)"/>"##;
    let svg = |attrs: &str| format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" {attrs}>{content}</svg>"#);
    let open = imp(&svg(r#"overflow="visible""#));
    assert!(matches!(layer(&open.scene.elements[0]).children[1], Element::Group(_)), "a visible parent leaves the marker unclipped");
    let closed = imp(&svg(r#"overflow="hidden""#));
    assert!(matches!(layer(&closed.scene.elements[0]).children[1], Element::Layer(_)), "a hidden parent clips it");
    let nothing = imp(&svg(""));
    assert!(matches!(layer(&nothing.scene.elements[0]).children[1], Element::Group(_)), "with no value up the tree it is visible");
}

// ── SMIL animation ───────────────────────────────────────────────────────────

fn find_rect(el: &Element, acc: msx_ast::Matrix2D) -> Option<(msx_ast::Matrix2D, &Rect)> {
    let with = |t: &Option<Transform>| acc.concat(t.as_ref().map_or(msx_ast::Matrix2D::identity(), |t| t.to_matrix()));
    match el {
        Element::Group(g) => g.children.iter().find_map(|c| find_rect(c, with(&g.transform))),
        Element::Layer(l) => l.children.iter().find_map(|c| find_rect(c, with(&l.transform))),
        Element::Rect(r) => Some((with(&r.transform), r)),
        _ => None,
    }
}

/// Where the first rect's local point lands in the scene at time `t`.
fn frame_point(i: &Imported, t: f64, x: f64, y: f64) -> (f64, f64) {
    let scene = msx_anim::resolve_at_time(&i.scene, t);
    let (m, _) = scene.elements.iter().find_map(|e| find_rect(e, msx_ast::Matrix2D::identity())).expect("a rect in the frame");
    geom::apply(m, x, y)
}

fn near(p: (f64, f64), q: (f64, f64)) -> bool {
    (p.0 - q.0).abs() < 1e-6 && (p.1 - q.1).abs() < 1e-6
}

fn track(i: &Imported, prop: msx_ast::AnimatedProperty) -> Vec<&msx_ast::AnimationTrack> {
    i.scene.animations.iter().filter(|t| t.property == prop).collect()
}

fn group(e: &Element) -> &Group {
    match e {
        Element::Group(g) => g,
        other => panic!("expected a group, got {other:?}"),
    }
}

const SPINNER: &str = r##"<rect id="r" x="10" y="10" width="20" height="20" fill="#f00">
    <animateTransform attributeName="transform" type="rotate" from="0 20 20" to="360 20 20" dur="2s" repeatCount="indefinite"/></rect>"##;

#[test]
fn a_spinner_becomes_a_looping_rotation_about_its_centre() {
    let i = imp(&doc(SPINNER));
    assert_eq!(i.scene.duration, 2.0);
    assert_eq!(i.scene.loop_mode, msx_ast::LoopMode::Loop);
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let tracks = track(&i, msx_ast::AnimatedProperty::Rotate);
    assert_eq!(tracks.len(), 1);
    assert_eq!(i.scene.animations.len(), 1, "only the rotation moves");
    let keys: Vec<(f64, f64)> = tracks[0].keyframes.iter().map(|k| (k.time, k.value)).collect();
    assert_eq!(keys, vec![(0.0, 0.0), (2.0, 360.0)]);
    // translate(centre) > wrapper > translate(-centre) > rect
    let outer = group(&i.scene.elements[0]);
    assert!(outer.id.is_none() && outer.transform.is_some());
    let wrapper = group(&outer.children[0]);
    assert_eq!(wrapper.id.as_deref(), Some(tracks[0].target_id.as_str()));
    assert_eq!(rect(&group(&wrapper.children[0]).children[0]).id.as_deref(), Some("r"));
    // A quarter turn after 0.5s of 2s takes (30,20), 10 right of the centre, to 10 below it.
    assert!(near(frame_point(&i, 0.5, 30.0, 20.0), (20.0, 30.0)));
    assert!(near(frame_point(&i, 1.0, 30.0, 20.0), (10.0, 20.0)));
    assert!(near(frame_point(&i, 0.0, 30.0, 20.0), (30.0, 20.0)));
    // The loop wraps.
    assert!(near(frame_point(&i, 2.5, 30.0, 20.0), (20.0, 30.0)));
}

#[test]
fn an_animation_sits_inside_the_static_transform() {
    let i = imp(&doc(r##"<g transform="translate(5 5)"><animateTransform attributeName="transform" type="translate" values="0 0;10 0;0 0" dur="1s" repeatCount="indefinite" additive="sum"/>
        <rect width="4" height="4"/></g>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert_eq!(i.scene.animations.len(), 1, "translate y never changes");
    let outer = group(&i.scene.elements[0]);
    assert!(matches!(outer.transform, Some(Transform::Translate { x, y }) if x == 5.0 && y == 5.0));
    assert!(near(frame_point(&i, 0.0, 0.0, 0.0), (5.0, 5.0)));
    assert!(near(frame_point(&i, 0.5, 0.0, 0.0), (15.0, 5.0)));
    assert!(near(frame_point(&i, 1.0, 0.0, 0.0), (5.0, 5.0)));
}

#[test]
fn a_rotation_is_applied_inside_a_static_scale() {
    // SMIL adds the animation after the static transform: scale(2 1) rotate(90).
    // (10,0) turns to (0,10) first and the stretch of x leaves it there. With the
    // animation on the outside the point would land on (0,20).
    let i = imp(&doc(r##"<rect width="10" height="10" transform="scale(2 1)" fill="#000">
        <animateTransform attributeName="transform" type="rotate" from="0" to="90" dur="1s" additive="sum" fill="freeze"/></rect>"##));
    assert!(near(frame_point(&i, 1.0, 10.0, 0.0), (0.0, 10.0)), "{:?}", frame_point(&i, 1.0, 10.0, 0.0));
    assert!(near(frame_point(&i, 1.0, 0.0, 10.0), (-20.0, 0.0)), "{:?}", frame_point(&i, 1.0, 0.0, 10.0));
}

#[test]
fn opacity_animation_replaces_the_static_opacity_and_loops() {
    let i = imp(&doc(r##"<circle cx="5" cy="5" r="4" opacity="0.5"><animate attributeName="opacity" values="0.5;1;0.5" dur="2s" repeatCount="indefinite"/></circle>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let Element::Layer(l) = &i.scene.elements[0] else { panic!("expected a layer, got {:?}", i.scene.elements[0]) };
    assert_eq!(l.opacity, 1.0);
    assert!(matches!(l.children[0], Element::Circle(_)), "the static 0.5 is left off the circle");
    let at = |t: f64| match &msx_anim::resolve_at_time(&i.scene, t).elements[0] {
        Element::Layer(l) => l.opacity,
        other => panic!("{other:?}"),
    };
    assert!(close(at(0.0), 0.5) && close(at(1.0), 1.0) && close(at(2.0), 0.5) && close(at(0.5), 0.75));
}

#[test]
fn a_delayed_frozen_animation_plays_once() {
    let i = imp(&doc(r##"<rect width="5" height="5"><animate attributeName="x" from="0" to="20" begin="1s" dur="2s" fill="freeze"/></rect>"##));
    assert_eq!(i.scene.loop_mode, msx_ast::LoopMode::Once);
    assert_eq!(i.scene.duration, 3.0);
    assert!(near(frame_point(&i, 0.5, 0.0, 0.0), (0.0, 0.0)));
    assert!(near(frame_point(&i, 2.0, 0.0, 0.0), (10.0, 0.0)));
    assert!(near(frame_point(&i, 3.0, 0.0, 0.0), (20.0, 0.0)));
    assert!(near(frame_point(&i, 9.0, 0.0, 0.0), (20.0, 0.0)), "frozen");
}

#[test]
fn x_animation_moves_by_the_difference_from_the_attribute() {
    let i = imp(&doc(r##"<rect x="30" y="10" width="5" height="5"><animate attributeName="x" from="30" to="50" dur="1s" fill="freeze"/>
        <animate attributeName="y" by="7" dur="1s" fill="freeze"/></rect>"##));
    assert!(near(frame_point(&i, 1.0, 30.0, 10.0), (50.0, 17.0)), "{:?}", frame_point(&i, 1.0, 30.0, 10.0));
    let c = imp(&doc(r##"<circle cx="10" cy="10" r="3"><animate attributeName="cx" values="10;40;10" dur="2s" repeatCount="indefinite"/></circle>"##));
    assert_eq!(track(&c, msx_ast::AnimatedProperty::TranslateX).len(), 1);
}

#[test]
fn several_animations_on_one_element_nest_in_document_order() {
    let i = imp(&doc(r##"<rect width="10" height="10" fill="#000">
        <animateTransform attributeName="transform" type="rotate" from="0" to="90" dur="1s" fill="freeze" additive="sum"/>
        <animateTransform attributeName="transform" type="translate" from="0 0" to="10 0" dur="1s" fill="freeze" additive="sum"/></rect>"##));
    let outer = group(&i.scene.elements[0]);
    let inner = group(&outer.children[0]);
    let id_of = |g: &Group| g.id.clone().unwrap();
    let prop_of = |id: String| i.scene.animations.iter().find(|t| t.target_id == id).unwrap().property;
    assert_eq!(prop_of(id_of(outer)), msx_ast::AnimatedProperty::Rotate);
    assert_eq!(prop_of(id_of(inner)), msx_ast::AnimatedProperty::TranslateX);
    // rotate(90) then translate(10,0) in local space: (0,0) goes to (10,0), then turns to (0,10).
    assert!(near(frame_point(&i, 1.0, 0.0, 0.0), (0.0, 10.0)), "{:?}", frame_point(&i, 1.0, 0.0, 0.0));
}

#[test]
fn an_animation_can_name_its_target_with_href() {
    let i = imp(&doc(r##"<rect id="r" width="5" height="5"/><animate href="#r" attributeName="opacity" from="1" to="0" dur="1s" fill="freeze"/>
        <animateTransform xlink:href="#r" attributeName="transform" type="translate" to="10 0" dur="1s" fill="freeze"/>"##));
    assert_eq!(i.scene.animations.len(), 2);
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
}

#[test]
fn repeating_animations_share_a_loop() {
    let i = imp(&doc(r##"<rect id="a" width="5" height="5"><animateTransform attributeName="transform" type="rotate" to="360" dur="1s" repeatCount="indefinite"/></rect>
        <rect id="b" width="5" height="5"><animateTransform attributeName="transform" type="rotate" to="360" dur="1.5s" repeatCount="indefinite"/></rect>"##));
    assert_eq!(i.scene.duration, 3.0);
    assert_eq!(i.scene.loop_mode, msx_ast::LoopMode::Loop);
    let lens: Vec<usize> = i.scene.animations.iter().map(|t| t.keyframes.len()).collect();
    assert_eq!(lens.len(), 2);
    assert!(lens.contains(&6) && lens.contains(&4), "unrolled to whole iterations: {lens:?}");
}

#[test]
fn key_splines_are_baked_into_keyframes() {
    let i = imp(&doc(r##"<rect width="5" height="5"><animate attributeName="x" values="0;100" calcMode="spline" keySplines="0.42 0 0.58 1" dur="1s" fill="freeze"/></rect>"##));
    let t = &track(&i, msx_ast::AnimatedProperty::TranslateX)[0];
    assert_eq!(t.keyframes.len(), 13);
    assert!((frame_point(&i, 0.5, 0.0, 0.0).0 - 50.0).abs() < 0.5);
    assert!(frame_point(&i, 0.1, 0.0, 0.0).0 < 10.0);
}

#[test]
fn animations_that_cannot_run_are_reported_and_the_static_frame_stays() {
    let i = imp(&doc(r##"<rect width="5" height="5"><animate attributeName="opacity" from="0" to="1" begin="click" dur="1s"/></rect>
        <rect width="5" height="5"><animate attributeName="points" from="1" to="9" dur="1s"/></rect>
        <rect width="5" height="5"><animate attributeName="opacity" from="0" to="1"/></rect>
        <rect width="5" height="5"><animateMotion path="M0 0 L9 9" calcMode="discrete" dur="1s"/></rect>
        <rect width="5" height="5"><animate attributeName="opacity" values="0;1" keyTimes="0;0.5" dur="1s"/></rect>
        <text x="1" y="1"><animate attributeName="x" from="0" to="5" dur="1s"/>hi</text>"##));
    for needle in ["waits for an event", "animating points", "no finite dur", "<animateMotion>", "keyTimes must rise", "x on <text>"] {
        assert!(has_warning(&i, needle), "no warning for {needle}: {:?}", i.warnings);
    }
    assert!(i.scene.animations.is_empty());
    assert_eq!(i.scene.elements.len(), 6);
    assert!(matches!(i.scene.elements[0], Element::Rect(_)), "no wrapper around a rect whose animation was refused");
}

#[test]
fn replacing_a_static_transform_is_noted() {
    let i = imp(&doc(r##"<rect width="5" height="5" transform="translate(5 5)"><animateTransform attributeName="transform" type="rotate" to="90" dur="1s"/></rect>"##));
    assert!(has_warning(&i, "replaces the transform attribute"), "{:?}", i.warnings);
    assert_eq!(i.scene.animations.len(), 1);
}

#[test]
fn animations_inside_a_mask_are_reported_and_left_static() {
    let i = imp(&doc(r##"<defs><mask id="m"><rect width="9" height="9" fill="#fff"><animate attributeName="opacity" from="0" to="1" dur="1s"/></rect></mask></defs>
        <rect width="20" height="20" mask="url(#m)"/>"##));
    assert!(has_warning(&i, "inside a mask or marker"), "{:?}", i.warnings);
    assert!(i.scene.animations.is_empty());
}

#[test]
fn use_copies_animate_independently() {
    let i = imp(&doc(r##"<defs><rect id="d" width="5" height="5"><animateTransform attributeName="transform" type="translate" to="10 0" dur="1s" fill="freeze"/></rect></defs>
        <use href="#d"/><use href="#d" y="20"/>"##));
    assert_eq!(i.scene.animations.len(), 2);
    assert_ne!(i.scene.animations[0].target_id, i.scene.animations[1].target_id);
}

#[test]
fn imported_animations_survive_write_and_parse() {
    let svg = doc(&format!(
        "{SPINNER}<circle cx=\"60\" cy=\"60\" r=\"9\" opacity=\".4\"><animate attributeName=\"opacity\" values=\".4;1;.4\" dur=\"1.5s\" repeatCount=\"indefinite\"/></circle>\
         <g transform=\"translate(3 4)\"><animateTransform attributeName=\"transform\" type=\"scale\" values=\"1;2;1\" calcMode=\"spline\" keySplines=\".4 0 .6 1;.4 0 .6 1\" dur=\"3s\" repeatCount=\"indefinite\" additive=\"sum\"/><rect width=\"9\" height=\"9\"/></g>"
    ));
    let i = imp(&svg);
    assert!(i.scene.animations.len() >= 3);
    let text = msx_parser::scene_to_msx(&i.scene).expect("animated scenes are writable");
    let back = msx_parser::parse_scene(&text).unwrap_or_else(|e| panic!("written source must parse: {e}"));
    assert_eq!(back.duration, i.scene.duration);
    assert_eq!(back.loop_mode, i.scene.loop_mode);
    assert_eq!(format!("{:?}", back.animations), format!("{:?}", i.scene.animations));
    for t in [0.0, 0.4, 1.1, 2.9, 3.7] {
        assert_eq!(format!("{:?}", msx_anim::resolve_at_time(&back, t).elements), format!("{:?}", msx_anim::resolve_at_time(&i.scene, t).elements), "frame at {t}");
    }
}

fn find_shape_matrix(el: &Element, acc: msx_ast::Matrix2D) -> Option<msx_ast::Matrix2D> {
    let with = |t: &Option<Transform>| acc.concat(t.as_ref().map_or(msx_ast::Matrix2D::identity(), |t| t.to_matrix()));
    match el {
        Element::Group(g) => g.children.iter().find_map(|c| find_shape_matrix(c, with(&g.transform))),
        Element::Layer(l) => l.children.iter().find_map(|c| find_shape_matrix(c, with(&l.transform))),
        Element::Circle(c) => Some(with(&c.transform)),
        Element::Rect(r) => Some(with(&r.transform)),
        _ => None,
    }
}

/// Where a local point of the first circle or rect lands at time `t`.
fn shape_point(i: &Imported, t: f64, x: f64, y: f64) -> (f64, f64) {
    let scene = msx_anim::resolve_at_time(&i.scene, t);
    let m = scene.elements.iter().find_map(|e| find_shape_matrix(e, msx_ast::Matrix2D::identity())).expect("a shape in the frame");
    geom::apply(m, x, y)
}

fn layer_opacity_at(i: &Imported, t: f64) -> f64 {
    match &msx_anim::resolve_at_time(&i.scene, t).elements[0] {
        Element::Layer(l) => l.opacity,
        other => panic!("expected a layer, got {other:?}"),
    }
}

#[test]
fn fill_opacity_on_a_filled_shape_fades_the_whole_shape() {
    let i = imp(&doc(r##"<circle cx="5" cy="5" r="4" fill="#f00"><animate attributeName="fill-opacity" values="1;.2;1" dur="2s" repeatCount="indefinite"/></circle>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert!(close(layer_opacity_at(&i, 0.0), 1.0) && close(layer_opacity_at(&i, 1.0), 0.2) && close(layer_opacity_at(&i, 0.5), 0.6));
    assert_eq!(i.scene.loop_mode, msx_ast::LoopMode::Loop);
}

#[test]
fn fill_opacity_animation_replaces_the_static_value() {
    // Animating from .5 up to 1 is allowed: the static .5 is left off the shape
    // and the layer carries the absolute value.
    let i = imp(&doc(r##"<circle cx="5" cy="5" r="4" fill="#f00" fill-opacity=".5"><animate attributeName="fill-opacity" values=".5;1;.5" dur="2s" repeatCount="indefinite"/></circle>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert!(close(layer_opacity_at(&i, 0.0), 0.5) && close(layer_opacity_at(&i, 1.0), 1.0) && close(layer_opacity_at(&i, 0.5), 0.75));
    let Element::Layer(l) = &i.scene.elements[0] else { panic!() };
    let Element::Circle(c) = &l.children[0] else { panic!("{:?}", l.children[0]) };
    let Some(Paint::Color(col)) = c.style.fill else { panic!("{:?}", c.style) };
    assert_eq!(col.a, 255, "the shape paints at full alpha, the layer fades it");
}

#[test]
fn a_static_fill_opacity_of_zero_is_a_valid_start() {
    let i = imp(&doc(r##"<circle cx="5" cy="5" r="4" fill-opacity="0"><animate attributeName="fill-opacity" from="0" to="1" dur="1s" fill="freeze"/></circle>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert!(close(layer_opacity_at(&i, 0.0), 0.0) && close(layer_opacity_at(&i, 1.0), 1.0));
}

#[test]
fn fill_opacity_on_a_shape_that_also_strokes_is_the_alpha_of_the_fill_color() {
    use msx_ast::AnimatedProperty as P;
    for body in [
        r##"<circle cx="5" cy="5" r="4" fill="#f00" stroke="#000" stroke-width="2"><animate attributeName="fill-opacity" values="1;0;1" dur="1s" repeatCount="indefinite"/></circle>"##,
        // A stroke inherited from the group counts as well.
        r##"<g stroke="#000"><circle cx="5" cy="5" r="4" fill="#f00"><animate attributeName="fill-opacity" values="1;0;1" dur="1s" repeatCount="indefinite"/></circle></g>"##,
    ] {
        let i = imp(&doc(body));
        assert!(i.warnings.is_empty(), "{:?}", i.warnings);
        assert_eq!(track(&i, P::FillA).len(), 1, "one alpha track, no layer fade: {body}");
        assert!(track(&i, P::Opacity).is_empty());
        let mid = resolved_circle(&i, 0.5);
        assert_eq!(mid.style.fill, Some(msx_ast::Paint::Color(msx_ast::Color::rgba(255, 0, 0, 0))), "the fill is clear at the middle");
        assert_eq!(resolved_circle(&i, 0.0).style.fill, Some(msx_ast::Paint::Color(msx_ast::Color::rgba(255, 0, 0, 255))));
        let stroke = mid.style.stroke.clone();
        assert!(matches!(stroke, Some(msx_ast::Paint::Color(c)) if c.a == 255), "the stroke is not faded: {stroke:?}");
    }
    // The opacity the shape already has is part of the alpha at rest.
    let half = imp(&doc(r##"<circle cx="5" cy="5" r="4" fill="#f00" fill-opacity="0.5" stroke="#000"><animate attributeName="fill-opacity" values="1;0;1" dur="1s" repeatCount="indefinite"/></circle>"##));
    assert!(half.warnings.is_empty(), "{:?}", half.warnings);
    assert_eq!(resolved_circle(&half, 0.0).style.fill, Some(msx_ast::Paint::Color(msx_ast::Color::rgba(255, 0, 0, 255))), "the animation replaces the static 0.5");
    // A shape that paints no fill has nothing to fade, and a paint that is not a color has no alpha to carry it.
    let none = imp(&doc(r##"<circle cx="5" cy="5" r="4" fill="none"><animate attributeName="fill-opacity" values="1;0;1" dur="1s" repeatCount="indefinite"/></circle>"##));
    assert!(has_warning(&none, "no fill to fade"), "{:?}", none.warnings);
    let gradient = imp(&doc(r##"<linearGradient id="g"><stop offset="0" stop-color="#f00"/></linearGradient><circle cx="5" cy="5" r="4" fill="url(#g)" stroke="#000"><animate attributeName="fill-opacity" values="1;0;1" dur="1s" repeatCount="indefinite"/></circle>"##));
    assert!(has_warning(&gradient, "also paints its stroke"), "{:?}", gradient.warnings);
    for i in [&none, &gradient] {
        assert!(i.scene.animations.is_empty());
    }
}

#[test]
fn stroke_opacity_fades_the_layer_when_only_the_stroke_paints_and_the_alpha_otherwise() {
    use msx_ast::AnimatedProperty as P;
    let i = imp(&doc(r##"<circle cx="5" cy="5" r="4" fill="none" stroke="#000" stroke-width="2"><animate attributeName="stroke-opacity" values="1;0;1" dur="2s" repeatCount="indefinite"/></circle>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert!(close(layer_opacity_at(&i, 1.0), 0.0));
    let filled = imp(&doc(r##"<circle cx="5" cy="5" r="4" fill="#0f0" stroke="#000"><animate attributeName="stroke-opacity" values="1;0;1" dur="2s" repeatCount="indefinite"/></circle>"##));
    assert!(filled.warnings.is_empty(), "{:?}", filled.warnings);
    assert_eq!(track(&filled, P::StrokeA).len(), 1);
    let mid = resolved_circle(&filled, 1.0);
    assert!(matches!(mid.style.stroke, Some(msx_ast::Paint::Color(c)) if c.a == 0), "{:?}", mid.style.stroke);
    assert!(matches!(mid.style.fill, Some(msx_ast::Paint::Color(c)) if c.a == 255), "the fill stays: {:?}", mid.style.fill);
}

/// The first circle of the frame at `t`, wherever it sits in the groups and layers.
fn resolved_circle(i: &Imported, t: f64) -> msx_ast::Circle {
    fn find(e: &Element) -> Option<msx_ast::Circle> {
        match e {
            Element::Circle(c) => Some(c.clone()),
            Element::Group(g) => g.children.iter().find_map(find),
            Element::Layer(l) => l.children.iter().find_map(find),
            _ => None,
        }
    }
    msx_anim::resolve_at_time(&i.scene, t).elements.iter().find_map(find).expect("a circle in the frame")
}

#[test]
fn circle_radius_is_a_radius_channel_and_the_centre_stays_put() {
    use msx_ast::AnimatedProperty as P;
    let i = imp(&doc(r##"<circle cx="10" cy="10" r="4" fill="#00f"><animate attributeName="r" from="4" to="12" dur="1s" fill="freeze"/></circle>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert_eq!(track(&i, P::R).len(), 1, "one radius track");
    assert!(track(&i, P::ScaleX).is_empty(), "no scale wrapper");
    for (t, r) in [(0.0, 4.0), (0.5, 8.0), (1.0, 12.0)] {
        let c = resolved_circle(&i, t);
        assert!(close(c.r, r) && (c.cx, c.cy) == (10.0, 10.0), "t={t}: {c:?}");
    }
}

#[test]
fn radius_combines_with_a_moving_centre_and_a_static_transform() {
    let i = imp(&doc(r##"<g transform="translate(100 0)"><circle cx="10" cy="10" r="2" fill="#00f">
        <animate attributeName="r" from="2" to="6" dur="1s" fill="freeze"/><animate attributeName="cx" from="10" to="30" dur="1s" fill="freeze"/></circle></g>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    // At the end the radius is 6 and the centre (30,10) inside translate(100 0).
    assert!(close(resolved_circle(&i, 1.0).r, 6.0));
    assert!(near(shape_point(&i, 1.0, 10.0, 10.0), (130.0, 10.0)), "{:?}", shape_point(&i, 1.0, 10.0, 10.0));
}

#[test]
fn radius_animates_on_a_stroked_circle_and_from_zero() {
    use msx_ast::AnimatedProperty as P;
    // A stroke keeps its width, which a scale would have changed.
    let stroked = imp(&doc(r##"<circle cx="10" cy="10" r="4" fill="#00f" stroke="#000" stroke-width="2"><animate attributeName="r" from="4" to="8" dur="1s" fill="freeze"/></circle>"##));
    assert!(stroked.warnings.is_empty(), "{:?}", stroked.warnings);
    assert!(close(resolved_circle(&stroked, 1.0).r, 8.0));
    assert!(close(resolved_circle(&stroked, 1.0).style.stroke_width.unwrap_or(1.0), 2.0));
    // A circle with no radius or a radius of 0 is still built, so there is something to grow.
    for r in [r#"r="0""#, ""] {
        let from_zero = imp(&doc(&format!(r##"<circle cx="10" cy="10" {r} fill="#00f"><animate attributeName="r" from="0" to="8" dur="1s" fill="freeze"/></circle>"##)));
        assert!(from_zero.warnings.is_empty(), "{r}: {:?}", from_zero.warnings);
        assert_eq!(track(&from_zero, P::R).len(), 1, "{r}");
        assert!(close(resolved_circle(&from_zero, 0.0).r, 0.0) && close(resolved_circle(&from_zero, 1.0).r, 8.0), "{r}");
    }
    // `r` is not an attribute of an ellipse.
    let ellipse = imp(&doc(r##"<ellipse cx="10" cy="10" rx="4" ry="2" fill="#00f"><animate attributeName="r" from="4" to="8" dur="1s"/></ellipse>"##));
    assert!(has_warning(&ellipse, "r on <ellipse>"), "{:?}", ellipse.warnings);
    assert!(ellipse.scene.animations.is_empty());
}

#[test]
fn geometry_animations_do_not_depend_on_their_order_in_the_file() {
    let r_first = r##"<animate attributeName="r" from="2" to="6" dur="1s" fill="freeze"/><animate attributeName="cx" from="10" to="30" dur="1s" fill="freeze"/>"##;
    let cx_first = r##"<animate attributeName="cx" from="10" to="30" dur="1s" fill="freeze"/><animate attributeName="r" from="2" to="6" dur="1s" fill="freeze"/>"##;
    for body in [r_first, cx_first] {
        let i = imp(&doc(&format!(r##"<circle cx="10" cy="10" r="2" fill="#00f">{body}</circle>"##)));
        assert!(close(resolved_circle(&i, 1.0).r, 6.0) && close(resolved_circle(&i, 0.5).r, 4.0), "{body}");
        assert!(near(shape_point(&i, 1.0, 10.0, 10.0), (30.0, 10.0)));
        assert!(near(shape_point(&i, 0.5, 10.0, 10.0), (20.0, 10.0)));
    }
}

#[test]
fn opacity_layers_go_outside_transform_wrappers() {
    let i = imp(&doc(r##"<rect width="4" height="4" fill="#000"><animateTransform attributeName="transform" type="translate" to="5 0" dur="1s" fill="freeze"/>
        <animate attributeName="opacity" from="1" to="0" dur="1s" fill="freeze"/></rect>"##));
    assert!(matches!(i.scene.elements[0], Element::Layer(_)), "the layer is outermost: {:?}", i.scene.elements[0]);
}

// ── CSS animation ────────────────────────────────────────────────────────────

const SPIN_CSS: &str = "<style>@keyframes spin { from { transform: rotate(0deg) } to { transform: rotate(360deg) } }
    .s { animation: spin 2s linear infinite; transform-origin: 20px 20px }</style>";

#[test]
fn a_css_spinner_becomes_a_looping_rotation_about_its_origin() {
    let i = imp(&doc(&format!(r##"{SPIN_CSS}<rect class="s" x="10" y="10" width="20" height="20" fill="#f00"/>"##)));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert_eq!(i.scene.duration, 2.0);
    assert_eq!(i.scene.loop_mode, msx_ast::LoopMode::Loop);
    let t = track(&i, msx_ast::AnimatedProperty::Rotate);
    assert_eq!(t.len(), 1);
    let keys: Vec<(f64, f64)> = t[0].keyframes.iter().map(|k| (k.time, k.value)).collect();
    assert_eq!(keys, vec![(0.0, 0.0), (2.0, 360.0)]);
    assert!(near(frame_point(&i, 0.5, 30.0, 20.0), (20.0, 30.0)));
    assert!(near(frame_point(&i, 1.0, 30.0, 20.0), (10.0, 20.0)));
    assert!(near(frame_point(&i, 2.5, 30.0, 20.0), (20.0, 30.0)), "the loop wraps");
}

#[test]
fn transform_box_fill_box_puts_the_origin_in_the_shape() {
    let css = "<style>@keyframes spin { to { transform: rotate(360deg) } } .s { animation: spin 2s linear infinite; transform-box: fill-box; transform-origin: center }</style>";
    let i = imp(&doc(&format!(r##"{css}<rect class="s" x="10" y="10" width="20" height="20" fill="#f00"/>"##)));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert!(near(frame_point(&i, 0.5, 30.0, 20.0), (20.0, 30.0)), "{:?}", frame_point(&i, 0.5, 30.0, 20.0));
    let g = imp(&doc(&format!(r##"{css}<g class="s"><rect x="0" y="0" width="10" height="10"/><rect x="30" y="10" width="10" height="10"/></g>"##)));
    // The box of the group is (0,0) to (40,20), so its centre is (20,10).
    assert!(near(frame_point(&g, 0.5, 10.0, 10.0), (20.0, 0.0)), "{:?}", frame_point(&g, 0.5, 10.0, 10.0));
}

#[test]
fn the_default_easing_is_ease_and_linear_is_honored() {
    let ease = imp(&doc(r##"<style>@keyframes k { to { transform: translate(100px, 0) } } .e { animation: k 1s infinite }</style><rect class="e" width="5" height="5"/>"##));
    let x = frame_point(&ease, 0.5, 0.0, 0.0).0;
    assert!(x > 75.0 && x < 85.0, "ease is ahead of linear at the middle: {x}");
    let lin = imp(&doc(r##"<style>@keyframes k { to { transform: translate(100px, 0) } } .e { animation: k 1s linear infinite }</style><rect class="e" width="5" height="5"/>"##));
    assert!(close(frame_point(&lin, 0.5, 0.0, 0.0).0, 50.0));
}

#[test]
fn alternate_runs_forward_then_back() {
    let i = imp(&doc(r##"<style>@keyframes k { from { transform: translate(0, 0) } to { transform: translate(100px, 0) } } .e { animation: k 1s linear infinite alternate }</style><rect class="e" width="5" height="5"/>"##));
    assert_eq!(i.scene.duration, 2.0);
    for (t, want) in [(0.0, 0.0), (0.5, 50.0), (1.0, 100.0), (1.5, 50.0), (2.0, 0.0), (2.5, 50.0)] {
        assert!(close(frame_point(&i, t, 0.0, 0.0).0, want), "t={t}: {:?}", frame_point(&i, t, 0.0, 0.0));
    }
}

#[test]
fn percent_stops_and_opacity_make_a_pulse() {
    let i = imp(&doc(r##"<style>@keyframes pulse { 0%, 100% { opacity: 1 } 50% { opacity: .2 } } .p { animation: pulse 2s linear infinite }</style><circle class="p" cx="5" cy="5" r="4"/>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert!(close(layer_opacity_at(&i, 0.0), 1.0) && close(layer_opacity_at(&i, 1.0), 0.2) && close(layer_opacity_at(&i, 0.5), 0.6) && close(layer_opacity_at(&i, 2.0), 1.0));
}

#[test]
fn a_delay_without_fill_shows_the_static_frame_and_forwards_holds_the_end() {
    let css = |fill: &str| format!(r##"<style>@keyframes k {{ from {{ transform: translate(5px, 0) }} to {{ transform: translate(15px, 0) }} }} .e {{ animation: k 1s linear 1s {fill} }}</style><rect class="e" width="5" height="5"/>"##);
    let plain = imp(&doc(&css("")));
    assert_eq!(plain.scene.loop_mode, msx_ast::LoopMode::Once);
    assert!(close(plain.scene.duration, 2.001), "one millisecond longer, so the last frame is the static one: {}", plain.scene.duration);
    assert!(close(frame_point(&plain, 0.5, 0.0, 0.0).0, 0.0), "before the delay: the static frame");
    assert!(close(frame_point(&plain, 1.5, 0.0, 0.0).0, 10.0));
    assert!((frame_point(&plain, 1.999, 0.0, 0.0).0 - 15.0).abs() < 0.02, "still at the end value a moment before");
    assert!(close(frame_point(&plain, 2.001, 0.0, 0.0).0, 0.0), "after the end it goes back");
    assert!(close(frame_point(&plain, 9.0, 0.0, 0.0).0, 0.0), "and stays there");
    let both = imp(&doc(&css("both")));
    assert!(close(frame_point(&both, 0.5, 0.0, 0.0).0, 5.0), "backwards holds the first keyframe: {:?}", frame_point(&both, 0.5, 0.0, 0.0));
    assert!(close(frame_point(&both, 2.0, 0.0, 0.0).0, 15.0), "forwards holds the last");
    assert!(close(frame_point(&both, 9.0, 0.0, 0.0).0, 15.0));
}

#[test]
fn a_negative_delay_starts_part_way_in() {
    let i = imp(&doc(&format!(r##"{}<rect class="s" x="10" y="10" width="20" height="20"/>"##, "<style>@keyframes spin { to { transform: rotate(360deg) } } .s { animation: spin 2s linear -0.5s infinite; transform-origin: 20px 20px }</style>")));
    assert!(near(frame_point(&i, 0.0, 30.0, 20.0), (20.0, 30.0)), "a quarter turn in at time 0");
    assert!(near(frame_point(&i, 0.5, 30.0, 20.0), (10.0, 20.0)));
}

#[test]
fn transform_functions_apply_in_list_order() {
    let tr_rot = imp(&doc(r##"<style>@keyframes k { to { transform: translate(10px, 0) rotate(90deg) } } .e { animation: k 1s linear forwards }</style><rect class="e" width="5" height="5"/>"##));
    assert!(i_near(&tr_rot, 1.0, (1.0, 0.0), (10.0, 1.0)), "translate then rotate: T.R");
    let rot_tr = imp(&doc(r##"<style>@keyframes k { to { transform: rotate(90deg) translate(10px, 0) } } .e { animation: k 1s linear forwards }</style><rect class="e" width="5" height="5"/>"##));
    assert!(i_near(&rot_tr, 1.0, (1.0, 0.0), (0.0, 11.0)), "rotate then translate: R.T");
    // Halfway the translation is 5 and the rotation 45 degrees.
    let (x, y) = frame_point(&tr_rot, 0.5, 0.0, 0.0);
    assert!(close(x, 5.0) && close(y, 0.0));
}

fn i_near(i: &Imported, t: f64, local: (f64, f64), want: (f64, f64)) -> bool {
    near(frame_point(i, t, local.0, local.1), want)
}

#[test]
fn two_css_animations_on_one_element_both_run() {
    let i = imp(&doc(r##"<style>@keyframes spin { to { transform: rotate(360deg) } } @keyframes fade { 50% { opacity: .2 } }
        .e { animation: spin 2s linear infinite, fade 1s linear infinite }</style><rect class="e" width="5" height="5"/>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert_eq!(i.scene.duration, 2.0);
    assert_eq!(track(&i, msx_ast::AnimatedProperty::Rotate).len(), 1);
    assert_eq!(track(&i, msx_ast::AnimatedProperty::Opacity).len(), 1);
    assert!(matches!(i.scene.elements[0], Element::Layer(_)), "the opacity layer is outermost");
}

#[test]
fn css_fill_opacity_follows_the_single_paint_rule() {
    let css = "<style>@keyframes f { 50% { fill-opacity: .2 } } .c { animation: f 1s linear infinite }</style>";
    let ok = imp(&doc(&format!(r##"{css}<circle class="c" cx="5" cy="5" r="4" fill="#00f"/>"##)));
    assert!(ok.warnings.is_empty(), "{:?}", ok.warnings);
    assert!(close(layer_opacity_at(&ok, 0.5), 0.2) && close(layer_opacity_at(&ok, 0.0), 1.0));
    let stroked = imp(&doc(&format!(r##"{css}<circle class="c" cx="5" cy="5" r="4" fill="#00f" stroke="#000"/>"##)));
    assert!(has_warning(&stroked, "also paints its stroke"), "{:?}", stroked.warnings);
    assert!(stroked.scene.animations.is_empty());
}

#[test]
fn css_animations_that_cannot_run_are_reported_and_left_static() {
    let cases = [
        (r##"@keyframes k { to { transform: skewX(20deg) } } .e { animation: k 1s }"##, "skewX() has no animation channel"),
        (r##"@keyframes k { to { transform: translate(5px, 0) } } .e { animation: k 1s steps(0) }"##, "steps() with a whole number"),
        (r##"@keyframes k { to { transform: translate(5px, 0) } } .e { animation: ghost 1s }"##, "@keyframes ghost is not defined"),
        (r##"@keyframes k { to { transform: translate(5px, 0) } } .e { animation: k 1s paused }"##, "paused"),
        (r##"@keyframes k { to { transform: translate(5px, 0) } } .e { animation: k 0s }"##, "0 or too short"),
        (r##"@keyframes k { from { transform: rotate(0deg) } to { transform: scale(2) } } .e { animation: k 1s }"##, "different functions"),
        (r##"@keyframes k { to { transform: translate(50%, 0) } } .e { animation: k 1s }"##, "is not a length in px"),
        (r##"@keyframes k { to { width: 9px } } .e { animation: k 1s }"##, "keyframe property width"),
    ];
    for (css, needle) in cases {
        let i = imp(&doc(&format!(r##"<style>{css}</style><rect class="e" width="5" height="5"/>"##)));
        assert!(has_warning(&i, needle), "no warning for {needle}: {:?}", i.warnings);
        assert!(i.scene.animations.is_empty(), "{needle}");
        assert!(matches!(i.scene.elements[0], Element::Rect(_)), "{needle}: the static frame stays");
    }
    let none = imp(&doc(r##"<style>.e { animation: k 1s }</style><rect class="e" width="5" height="5"/>"##));
    assert!(has_warning(&none, "defines no @keyframes"), "{:?}", none.warnings);
}

#[test]
fn css_animation_survives_write_and_parse() {
    let i = imp(&doc(&format!(r##"{SPIN_CSS}<rect class="s" x="10" y="10" width="20" height="20" fill="#f00"/>
        <style>@keyframes b {{ from {{ transform: translate(0, 0) }} 50% {{ transform: translate(30px, 0) }} to {{ transform: translate(0, 0) }} }} .b {{ animation: b 1.5s ease-in-out infinite alternate }}</style>
        <circle class="b" cx="5" cy="50" r="4" fill="#00f"/>"##)));
    assert!(i.scene.animations.len() >= 2, "{:?}", i.warnings);
    let text = msx_parser::scene_to_msx(&i.scene).expect("animated scenes are writable");
    let back = msx_parser::parse_scene(&text).unwrap_or_else(|e| panic!("written source must parse: {e}"));
    assert_eq!(back.duration, i.scene.duration);
    for t in [0.0, 0.7, 1.3, 2.9] {
        assert_eq!(format!("{:?}", msx_anim::resolve_at_time(&back, t).elements), format!("{:?}", msx_anim::resolve_at_time(&i.scene, t).elements), "frame at {t}");
    }
}

// ── context-fill and context-stroke ──────────────────────────────────────────

/// Every circle in the tree, in order, with its fill and stroke.
fn circles(el: &Element, out: &mut Vec<(Option<Paint>, Option<Paint>)>) {
    match el {
        Element::Group(g) => g.children.iter().for_each(|c| circles(c, out)),
        Element::Layer(l) => l.children.iter().for_each(|c| circles(c, out)),
        Element::Circle(c) => out.push((c.style.fill.clone(), c.style.stroke.clone())),
        _ => {}
    }
}

fn all_circles(i: &Imported) -> Vec<(Option<Paint>, Option<Paint>)> {
    let mut v = Vec::new();
    i.scene.elements.iter().for_each(|e| circles(e, &mut v));
    v
}

fn paint_rgb(p: &Option<Paint>) -> (u8, u8, u8) {
    match p {
        Some(Paint::Color(c)) => (c.r, c.g, c.b),
        other => panic!("expected a color, got {other:?}"),
    }
}

#[test]
fn context_paint_in_a_use_takes_the_paint_of_the_use() {
    let i = imp(&doc(r##"<defs><circle id="p" r="3" fill="context-stroke" stroke="context-fill" stroke-width="1"/></defs>
        <use href="#p" fill="#ff0000" stroke="#0000ff"/>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let c = all_circles(&i);
    assert_eq!(c.len(), 1);
    assert_eq!(paint_rgb(&c[0].0), (0, 0, 255), "fill is the use's stroke");
    assert_eq!(paint_rgb(&c[0].1), (255, 0, 0), "stroke is the use's fill");
}

#[test]
fn each_use_has_its_own_context() {
    let i = imp(&doc(r##"<defs><circle id="p" r="3" fill="context-fill"/></defs>
        <use href="#p" fill="#ff0000"/><use href="#p" fill="#00ff00" x="10"/>"##));
    let c = all_circles(&i);
    assert_eq!((paint_rgb(&c[0].0), paint_rgb(&c[1].0)), ((255, 0, 0), (0, 255, 0)));
}

#[test]
fn a_context_paint_on_a_nested_use_refers_to_the_enclosing_context() {
    let i = imp(&doc(r##"<defs><circle id="p" r="3" fill="context-fill"/><g id="outer"><use href="#p" fill="context-stroke"/></g></defs>
        <use href="#outer" fill="#ff0000" stroke="#00ff00"/>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let c = all_circles(&i);
    assert_eq!(paint_rgb(&c[0].0), (0, 255, 0), "the inner use's fill is the outer use's stroke, and the circle takes that");
}

#[test]
fn context_paint_takes_the_opacity_of_the_context() {
    let i = imp(&doc(r##"<defs><circle id="p" r="3" fill="context-fill"/></defs><use href="#p" fill="#ff0000" fill-opacity=".5"/>"##));
    let Some(Paint::Color(col)) = &all_circles(&i)[0].0 else { panic!() };
    assert!(col.a == 127 || col.a == 128, "{col:?}");
}

const CTX_MARKER: &str = r##"<defs><marker id="m" markerWidth="4" markerHeight="4" refX="2" refY="2" markerUnits="userSpaceOnUse"><circle cx="2" cy="2" r="2" fill="context-stroke"/></marker></defs>"##;

#[test]
fn context_paint_in_a_marker_takes_the_paint_of_the_marked_shape() {
    let i = imp(&doc(&format!(r##"{CTX_MARKER}<path d="M0 0 L 20 0" stroke="#00ff00" marker-end="url(#m)"/>"##)));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let c = all_circles(&i);
    assert_eq!(c.len(), 1);
    assert_eq!(paint_rgb(&c[0].0), (0, 255, 0));
}

#[test]
fn one_marker_is_built_for_each_context_it_is_used_in() {
    let i = imp(&doc(&format!(
        r##"{CTX_MARKER}<path d="M0 0 L 20 0" stroke="#00ff00" marker-end="url(#m)"/><path d="M0 10 L 20 10" stroke="#ff0000" marker-end="url(#m)"/><path d="M0 20 L 20 20" stroke="#00ff00" marker-end="url(#m)"/>"##
    )));
    let c = all_circles(&i);
    let colors: Vec<_> = c.iter().map(|x| paint_rgb(&x.0)).collect();
    assert_eq!(colors, vec![(0, 255, 0), (255, 0, 0), (0, 255, 0)]);
}

#[test]
fn a_marker_without_context_paint_is_still_shared() {
    let i = imp(&doc(
        r##"<defs><marker id="m" markerWidth="4" markerHeight="4" refX="2" refY="2" markerUnits="userSpaceOnUse"><circle cx="2" cy="2" r="2" fill="#123456"/></marker></defs>
        <path d="M0 0 L 20 0" stroke="#00ff00" marker-end="url(#m)"/><path d="M0 10 L 20 10" stroke="#ff0000" marker-end="url(#m)"/>"##,
    ));
    let colors: Vec<_> = all_circles(&i).iter().map(|x| paint_rgb(&x.0)).collect();
    assert_eq!(colors, vec![(0x12, 0x34, 0x56), (0x12, 0x34, 0x56)]);
    assert_eq!(i.warnings.len(), 0);
}

#[test]
fn a_marker_in_a_use_sees_the_marked_shape_not_the_use() {
    let i = imp(&doc(&format!(
        r##"{CTX_MARKER}<defs><path id="p" d="M0 0 L 20 0" stroke="#0000ff" marker-end="url(#m)"/></defs><use href="#p" stroke="#ff0000"/>"##
    )));
    // The path sets its own stroke, which is what the marker is for.
    assert_eq!(paint_rgb(&all_circles(&i)[0].0), (0, 0, 255));
}

#[test]
fn context_paint_without_a_context_is_reported_and_painted_as_none() {
    let i = imp(&doc(r##"<circle r="3" fill="context-fill"/>"##));
    assert!(has_warning(&i, "no context"), "{:?}", i.warnings);
    assert_eq!(all_circles(&i)[0].0, Some(Paint::None));
}

// ── SVG images ───────────────────────────────────────────────────────────────

fn svg_uri(svg: &str) -> String {
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    format!("data:image/svg+xml;base64,{}", STANDARD.encode(svg))
}

const INNER_50: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="50" height="50"><rect width="50" height="50" fill="#f00"/></svg>"##;
const INNER_WIDE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="50" height="25"><rect width="50" height="25" fill="#f00"/></svg>"##;

fn image_doc(inner: &str, attrs: &str) -> Imported {
    imp(&doc(&format!(r##"<image {attrs} href="{}"/>"##, svg_uri(inner))))
}

#[test]
fn an_svg_image_is_imported_and_placed_in_its_box() {
    let i = image_doc(INNER_50, r#"x="10" y="20" width="100" height="100""#);
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    // The 50 by 50 canvas is scaled to 100 by 100 and moved to (10,20).
    assert!(near(shape_point(&i, 0.0, 0.0, 0.0), (10.0, 20.0)));
    assert!(near(shape_point(&i, 0.0, 50.0, 50.0), (110.0, 120.0)));
    assert!(near(shape_point(&i, 0.0, 25.0, 25.0), (60.0, 70.0)));
}

#[test]
fn a_missing_size_comes_from_the_inner_canvas() {
    let i = image_doc(INNER_WIDE, r#"x="5" y="5""#);
    assert!(near(shape_point(&i, 0.0, 50.0, 25.0), (55.0, 30.0)), "natural size 50 by 25");
    let only_w = image_doc(INNER_WIDE, r#"width="100""#);
    assert!(near(shape_point(&only_w, 0.0, 50.0, 25.0), (100.0, 50.0)), "height follows the ratio");
}

#[test]
fn preserve_aspect_ratio_applies_to_svg_images() {
    // A 50 by 25 canvas in a 100 by 100 box.
    let meet = image_doc(INNER_WIDE, r#"width="100" height="100""#);
    assert!(near(shape_point(&meet, 0.0, 0.0, 0.0), (0.0, 25.0)), "centred: {:?}", shape_point(&meet, 0.0, 0.0, 0.0));
    assert!(near(shape_point(&meet, 0.0, 50.0, 25.0), (100.0, 75.0)));
    let min = image_doc(INNER_WIDE, r#"width="100" height="100" preserveAspectRatio="xMinYMin meet""#);
    assert!(near(shape_point(&min, 0.0, 0.0, 0.0), (0.0, 0.0)));
    let max = image_doc(INNER_WIDE, r#"width="100" height="100" preserveAspectRatio="xMaxYMax meet""#);
    assert!(near(shape_point(&max, 0.0, 0.0, 0.0), (0.0, 50.0)));
    let none = image_doc(INNER_WIDE, r#"width="100" height="100" preserveAspectRatio="none""#);
    assert!(near(shape_point(&none, 0.0, 50.0, 25.0), (100.0, 100.0)), "stretched to the box");
    let slice = image_doc(INNER_WIDE, r#"width="100" height="100" preserveAspectRatio="xMidYMid slice""#);
    assert!(near(shape_point(&slice, 0.0, 0.0, 0.0), (-50.0, 0.0)), "scaled by 4 and centred: {:?}", shape_point(&slice, 0.0, 0.0, 0.0));
    assert!(has_clip(&slice.scene.elements[0]), "the part outside the box is cut off");
    assert!(!has_clip(&meet.scene.elements[0]), "a meet that fits needs no clip");
}

fn has_clip(el: &Element) -> bool {
    match el {
        Element::Layer(l) => l.clip_path.is_some() || l.children.iter().any(has_clip),
        Element::Group(g) => g.children.iter().any(has_clip),
        _ => false,
    }
}

#[test]
fn what_an_svg_image_draws_outside_its_canvas_is_cut_off() {
    let inner = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect x="-20" width="60" height="10" fill="#f00"/></svg>"##;
    let i = image_doc(inner, r#"width="10" height="10""#);
    assert!(has_clip(&i.scene.elements[0]));
    let contained = image_doc(INNER_50, r#"width="50" height="50""#);
    assert!(!has_clip(&contained.scene.elements[0]), "nothing to cut off, so no clip");
}

#[test]
fn opacity_and_transform_on_an_svg_image_apply_to_the_whole_picture() {
    let i = image_doc(INNER_50, r#"width="50" height="50" opacity=".5" transform="translate(100 0)""#);
    let Element::Layer(l) = &i.scene.elements[0] else { panic!("{:?}", i.scene.elements[0]) };
    assert_eq!(l.opacity, 0.5);
    assert!(near(shape_point(&i, 0.0, 0.0, 0.0), (100.0, 0.0)));
}

#[test]
fn an_svg_image_keeps_its_ids_styles_and_gradients_to_itself() {
    let inner = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><style>rect { fill: #00ff00 }</style><defs><linearGradient id="g"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient></defs><rect id="r" width="10" height="10"/><circle id="c" cx="5" cy="5" r="2" fill="url(#g)"/></svg>"##;
    let i = imp(&doc(&format!(
        r##"<style>rect {{ fill: #ff0000 }}</style><linearGradient id="g"><stop offset="0" stop-color="#000000"/><stop offset="1" stop-color="#ffffff"/></linearGradient>
        <image width="10" height="10" href="{}"/><rect id="r" width="5" height="5" style="fill: url(#g)"/>"##,
        svg_uri(inner)
    )));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    // The inner rect and circle sit directly in the scene, then the outer rect.
    let Element::Rect(inner_rect) = &i.scene.elements[0] else { panic!("{:?}", i.scene.elements[0]) };
    assert_eq!(inner_rect.style.fill, Some(Paint::Color(Color::rgb(0, 255, 0))), "the image's own style applies inside it");
    let Element::Circle(inner_circle) = &i.scene.elements[1] else { panic!("{:?}", i.scene.elements[1]) };
    let outer = rect(&i.scene.elements[2]);
    let (Some(Paint::Ref(inner_ref)), Some(Paint::Ref(outer_ref))) = (&inner_circle.style.fill, &outer.style.fill) else { panic!("{:?} {:?}", inner_circle.style.fill, outer.style.fill) };
    assert_ne!(inner_ref, outer_ref, "both documents call their gradient g, so one of them got another id");
    let stops_of = |reference: &str| -> Vec<u8> {
        let id = reference.trim_start_matches("url(#").trim_end_matches(')');
        match i.scene.defs.iter().find(|d| d.id() == id) {
            Some(msx_ast::Def::LinearGradient(g)) => g.stops.iter().map(|s| s.color.r).collect(),
            other => panic!("no gradient {id}: {other:?}"),
        }
    };
    assert_eq!(stops_of(inner_ref), vec![255, 0], "the circle got the inner gradient, red to blue");
    assert_eq!(stops_of(outer_ref), vec![0, 255], "the outer rect still has its own, black to white");
    assert_eq!(i.scene.defs.len(), 2);
    let ids: Vec<&str> = i.scene.defs.iter().map(|d| d.id()).collect();
    assert_eq!(ids.iter().collect::<std::collections::HashSet<_>>().len(), ids.len(), "{ids:?}");
}

#[test]
fn warnings_of_an_svg_image_are_reported_with_the_image() {
    let inner = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="5" height="5"><animate attributeName="d" from="5" to="9" dur="1s"/></rect></svg>"##;
    let i = image_doc(inner, r#"id="pic" width="10" height="10""#);
    assert!(i.warnings.iter().any(|w| w.contains("<image id=\"pic\">") && w.contains("<animate>")), "{:?}", i.warnings);
}

#[test]
fn an_svg_image_can_hold_a_bitmap() {
    let inner = format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><image width="20" height="20" href="{}"/></svg>"##, png_uri(4, 4));
    let i = image_doc(&inner, r#"width="40" height="40""#);
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    fn find_image(el: &Element) -> Option<&msx_ast::Image> {
        match el {
            Element::Image(im) => Some(im),
            Element::Group(g) => g.children.iter().find_map(find_image),
            Element::Layer(l) => l.children.iter().find_map(find_image),
            _ => None,
        }
    }
    assert!(find_image(&i.scene.elements[0]).is_some());
}

#[test]
fn a_document_that_cannot_be_read_is_reported_and_skipped() {
    let i = imp(&doc(&format!(r##"<image width="10" height="10" href="{}"/><rect width="5" height="5"/>"##, svg_uri("<svg><oops></svg>"))));
    assert!(has_warning(&i, "could not be read"), "{:?}", i.warnings);
    assert_eq!(i.scene.elements.len(), 1, "only the rect is left");
    let not_svg = imp(&doc(&format!(r##"<image width="10" height="10" href="{}"/>"##, svg_uri("<html xmlns='http://www.w3.org/1999/xhtml'/>"))));
    assert!(not_svg.scene.elements.is_empty());
}

static IMG_SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let n = IMG_SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("msx-svgimg-{}-{tag}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn an_external_svg_image_is_read_from_the_base_directory_and_reads_its_own_files_from_its_folder() {
    let dir = temp_dir("ext");
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("sub/pic.png"), raster::tests_support::fake_png(4, 4)).unwrap();
    std::fs::write(dir.join("sub/inner.svg"), r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><rect width="20" height="20" fill="#f00"/><image width="20" height="20" href="pic.png"/></svg>"##).unwrap();
    let outer = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><image x="10" y="10" width="40" height="40" href="sub/inner.svg"/></svg>"##;
    let i = import_svg_with(outer, &ImportOptions { base_dir: Some(dir.clone()) }).unwrap();
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert!(near(shape_point(&i, 0.0, 20.0, 20.0), (50.0, 50.0)));
    fn embedded(el: &Element) -> bool {
        match el {
            Element::Image(im) => matches!(im.source, msx_ast::MediaSource::Embedded(_)),
            Element::Group(g) => g.children.iter().any(embedded),
            Element::Layer(l) => l.children.iter().any(embedded),
            _ => false,
        }
    }
    assert!(i.scene.elements.iter().any(embedded), "the bitmap next to the inner file was read and embedded");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_svg_image_that_embeds_itself_is_skipped_at_the_first_repeat() {
    let dir = temp_dir("rec");
    std::fs::write(dir.join("a.svg"), r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/><image width="10" height="10" href="a.svg"/></svg>"##).unwrap();
    let outer = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><image width="10" height="10" href="a.svg"/></svg>"##;
    let i = import_svg_with(outer, &ImportOptions { base_dir: Some(dir.clone()) }).unwrap();
    assert!(i.warnings.iter().any(|w| w.contains("already contains it")), "{:?}", i.warnings);
    assert_eq!(i.scene.elements.len(), 1, "a.svg is drawn once, without the copy of itself");
    // The document that is the top level is part of the chain too.
    std::fs::write(dir.join("top.svg"), r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><image width="10" height="10" href="b.svg"/></svg>"##).unwrap();
    std::fs::write(dir.join("b.svg"), r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="4" height="4"/><image width="10" height="10" href="top.svg"/></svg>"##).unwrap();
    let top = std::fs::read_to_string(dir.join("top.svg")).unwrap();
    let j = import_svg_with(&top, &ImportOptions { base_dir: Some(dir.clone()) }).unwrap();
    assert!(j.warnings.iter().any(|w| w.contains("already contains it")), "{:?}", j.warnings);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_long_chain_of_different_svg_images_stops_at_the_depth_limit() {
    let dir = temp_dir("chain");
    for n in 0..8 {
        let next = if n < 7 { format!(r##"<image width="10" height="10" href="f{}.svg"/>"##, n + 1) } else { String::new() };
        std::fs::write(dir.join(format!("f{n}.svg")), format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="{}" height="1"/>{next}</svg>"##, n + 1)).unwrap();
    }
    let outer = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><image width="10" height="10" href="f0.svg"/></svg>"##;
    let i = import_svg_with(outer, &ImportOptions { base_dir: Some(dir.clone()) }).unwrap();
    assert!(i.warnings.iter().any(|w| w.contains("nested") && w.contains("deep")), "{:?}", i.warnings);
    assert_eq!(i.scene.elements.len(), MAX_IMAGE_DEPTH, "{:?}", i.scene.elements.len());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_data_uri_svg_has_no_directory_to_read_files_from() {
    let dir = temp_dir("data");
    std::fs::write(dir.join("pic.png"), raster::tests_support::fake_png(4, 4)).unwrap();
    let inner = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><image width="10" height="10" href="pic.png"/></svg>"##;
    let outer = format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><image width="10" height="10" href="{}"/></svg>"##, svg_uri(inner));
    let i = import_svg_with(&outer, &ImportOptions { base_dir: Some(dir.clone()) }).unwrap();
    assert!(i.warnings.iter().any(|w| w.contains("pic.png") && w.contains("no base directory")), "{:?}", i.warnings);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn an_inner_gradient_is_renamed_when_the_outer_id_is_already_taken() {
    let inner = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><defs><linearGradient id="g"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient></defs><circle cx="5" cy="5" r="4" fill="url(#g)"/></svg>"##;
    let i = imp(&doc(&format!(
        r##"<linearGradient id="g"><stop offset="0" stop-color="#000000"/><stop offset="1" stop-color="#ffffff"/></linearGradient>
        <rect id="r" width="5" height="5" fill="url(#g)"/><image width="10" height="10" href="{}"/>"##,
        svg_uri(inner)
    )));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let outer = rect(&i.scene.elements[0]);
    let Element::Circle(c) = &i.scene.elements[1] else { panic!("{:?}", i.scene.elements[1]) };
    let (Some(Paint::Ref(o)), Some(Paint::Ref(n))) = (&outer.style.fill, &c.style.fill) else { panic!() };
    assert_eq!(o, "url(#g)");
    assert_ne!(n, "url(#g)", "the inner gradient was moved to a free id: {n}");
    let first_stop = |reference: &str| match i.scene.defs.iter().find(|d| d.id() == reference.trim_start_matches("url(#").trim_end_matches(')')) {
        Some(msx_ast::Def::LinearGradient(g)) => g.stops[0].color.r,
        other => panic!("{other:?}"),
    };
    assert_eq!((first_stop(o), first_stop(n)), (0, 255));
}

// ── patterns ─────────────────────────────────────────────────────────────────

fn pattern_parts(i: &Imported) -> (&msx_ast::Layer, &msx_ast::Layer, &Element) {
    let Element::Layer(outer) = &i.scene.elements[0] else { panic!("{:?}", i.scene.elements[0]) };
    let Element::Layer(pat) = &outer.children[0] else { panic!("{:?}", outer.children[0]) };
    (outer, pat, &outer.children[1])
}

fn tile_matrix(el: &Element) -> msx_ast::Matrix2D {
    let t = match el {
        Element::Group(g) => &g.transform,
        Element::Layer(l) => &l.transform,
        other => panic!("{other:?}"),
    };
    t.as_ref().map_or(msx_ast::Matrix2D::identity(), |t| t.to_matrix())
}

fn tile_origins(pat: &msx_ast::Layer) -> Vec<(f64, f64)> {
    pat.children.iter().map(|t| geom::apply(tile_matrix(t), 0.0, 0.0)).collect()
}

const PAT10: &str = r##"<defs><pattern id="p" width="10" height="10" patternUnits="userSpaceOnUse"><rect width="5" height="5" fill="#ff0000"/></pattern></defs>"##;

#[test]
fn a_pattern_fill_becomes_tiles_clipped_to_the_shape() {
    let i = imp(&doc(&format!(r##"{PAT10}<rect width="30" height="20" fill="url(#p)" stroke="#0000ff"/>"##)));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let (_, pat, shape) = pattern_parts(&i);
    let mut origins = tile_origins(pat);
    origins.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(origins, vec![(0.0, 0.0), (0.0, 10.0), (10.0, 0.0), (10.0, 10.0), (20.0, 0.0), (20.0, 10.0)], "a 3 by 2 grid, none for the edge that only touches");
    let clip = pat.clip_path.as_ref().expect("clipped to the shape");
    assert_eq!(clip.len(), 1);
    assert!(matches!(&clip[0], Element::Rect(r) if r.width == 30.0 && r.height == 20.0 && r.transform.is_none()));
    let r = rect(shape);
    assert_eq!(r.style.fill, Some(Paint::None), "the shape keeps no fill");
    assert_eq!(r.style.stroke, Some(Paint::Color(Color::rgb(0, 0, 255))), "and keeps its stroke");
}

#[test]
fn object_bounding_box_units_are_shares_of_the_shape() {
    let i = imp(&doc(r##"<defs><pattern id="p" x=".1" y="0" width=".5" height=".5"><rect width="5" height="5"/></pattern></defs><rect x="10" y="10" width="40" height="20" fill="url(#p)"/>"##));
    let (_, pat, _) = pattern_parts(&i);
    // Tiles are 20 by 10 and start at (10 + 4, 10): so one column starts left of the shape.
    let mut origins = tile_origins(pat);
    origins.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(origins, vec![(-6.0, 10.0), (-6.0, 20.0), (14.0, 10.0), (14.0, 20.0), (34.0, 10.0), (34.0, 20.0)], "{origins:?}");
}

#[test]
fn content_units_view_box_and_pattern_transform_shape_the_tiles() {
    // objectBoundingBox content units: the content is scaled by the box.
    let c = imp(&doc(r##"<defs><pattern id="p" width="20" height="20" patternUnits="userSpaceOnUse" patternContentUnits="objectBoundingBox"><rect width=".25" height=".5"/></pattern></defs><rect width="40" height="40" fill="url(#p)"/>"##));
    let (_, pat, _) = pattern_parts(&c);
    let m = tile_matrix(&pat.children[0]);
    assert!(near(geom::apply(m, 1.0, 1.0), (40.0, 40.0)), "content (1,1) is the far corner of the 40 by 40 box");
    // A viewBox maps the content into the tile.
    let v = imp(&doc(r##"<defs><pattern id="p" width="20" height="20" viewBox="0 0 10 10" patternUnits="userSpaceOnUse"><rect width="10" height="10"/></pattern></defs><rect x="20" y="0" width="20" height="20" fill="url(#p)"/>"##));
    let (_, pat, _) = pattern_parts(&v);
    assert_eq!(pat.children.len(), 1);
    assert!(near(geom::apply(tile_matrix(&pat.children[0]), 10.0, 10.0), (40.0, 20.0)), "viewBox 10 wide becomes 20 wide");
    // patternTransform scales the grid.
    let t = imp(&doc(r##"<defs><pattern id="p" width="10" height="10" patternUnits="userSpaceOnUse" patternTransform="scale(2)"><rect width="5" height="5"/></pattern></defs><rect width="40" height="40" fill="url(#p)"/>"##));
    let (_, pat, _) = pattern_parts(&t);
    assert_eq!(pat.children.len(), 4, "20 user units per tile");
    let mut o = tile_origins(pat);
    o.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(o, vec![(0.0, 0.0), (0.0, 20.0), (20.0, 0.0), (20.0, 20.0)]);
    assert!(near(geom::apply(tile_matrix(&pat.children[0]), 5.0, 5.0), (10.0, 10.0)), "and the content with it");
}

#[test]
fn a_rotated_pattern_covers_the_shape() {
    let i = imp(&doc(r##"<defs><pattern id="p" width="10" height="10" patternUnits="userSpaceOnUse" patternTransform="rotate(45)"><rect width="5" height="5"/></pattern></defs><rect width="30" height="30" fill="url(#p)"/>"##));
    let (_, pat, _) = pattern_parts(&i);
    // The bounds of the shape, seen from the pattern, are a diamond that needs more tiles than 3 by 3.
    assert!(pat.children.len() > 9 && pat.children.len() < 40, "{}", pat.children.len());
}

#[test]
fn content_that_reaches_past_the_tile_is_clipped_to_it() {
    let i = imp(&doc(r##"<defs><pattern id="p" width="10" height="10" patternUnits="userSpaceOnUse"><rect width="15" height="5"/></pattern></defs><rect width="20" height="10" fill="url(#p)"/>"##));
    let (_, pat, _) = pattern_parts(&i);
    assert_eq!(pat.children.len(), 2);
    assert!(pat.children.iter().all(|t| matches!(t, Element::Layer(l) if l.clip_path.is_some())));
    let ok = imp(&doc(&format!(r##"{PAT10}<rect width="20" height="10" fill="url(#p)"/>"##)));
    assert!(pattern_parts(&ok).1.children.iter().all(|t| matches!(t, Element::Group(_))), "no layers when the content fits");
}

#[test]
fn opacity_transform_and_fill_opacity_cover_tiles_and_shape_together() {
    let i = imp(&doc(&format!(r##"{PAT10}<rect width="20" height="10" fill="url(#p)" fill-opacity=".5" opacity=".25" transform="translate(7 3)"/>"##)));
    let (outer, pat, shape) = pattern_parts(&i);
    assert_eq!(outer.opacity, 0.25, "element opacity sits on the layer that holds both");
    assert_eq!(pat.opacity, 0.5, "fill-opacity fades the tiles");
    assert!(near(geom::apply(outer.transform.as_ref().unwrap().to_matrix(), 0.0, 0.0), (7.0, 3.0)));
    assert!(rect(shape).transform.is_none() && pat.clip_path.as_ref().unwrap().iter().all(|c| matches!(c, Element::Rect(r) if r.transform.is_none())));
    assert_eq!(rect(shape).style.opacity, Some(1.0), "not faded twice");
}

#[test]
fn patterns_inherit_through_href_and_can_nest() {
    let i = imp(&doc(r##"<defs><pattern id="a" width="10" height="10" patternUnits="userSpaceOnUse"><rect width="5" height="5"/></pattern>
        <pattern id="b" href="#a" width="20" height="20"/></defs><rect width="40" height="20" fill="url(#b)"/>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert_eq!(pattern_parts(&i).1.children.len(), 2, "b has its own size and a's content");
    let nested = imp(&doc(&format!(r##"{PAT10}<defs><pattern id="outer" width="20" height="20" patternUnits="userSpaceOnUse"><rect width="20" height="20" fill="url(#p)"/></pattern></defs><rect width="20" height="20" fill="url(#outer)"/>"##)));
    assert!(nested.warnings.is_empty(), "{:?}", nested.warnings);
    let (_, pat, _) = pattern_parts(&nested);
    fn has_layer(el: &Element) -> bool {
        match el {
            Element::Group(g) => g.children.iter().any(has_layer),
            Element::Layer(l) => l.clip_path.is_some() || l.children.iter().any(has_layer),
            _ => false,
        }
    }
    assert!(pat.children.iter().any(has_layer), "the inner pattern is expanded inside the tile");
}

#[test]
fn a_pattern_that_uses_itself_is_cut_at_the_repeat() {
    let i = imp(&doc(r##"<defs><pattern id="p" width="10" height="10" patternUnits="userSpaceOnUse"><rect width="10" height="10" fill="url(#p)"/><circle r="2" fill="#f00"/></pattern></defs><rect width="10" height="10" fill="url(#p)"/>"##));
    assert!(has_warning(&i, "uses itself"), "{:?}", i.warnings);
    assert!(!i.scene.elements.is_empty());
}

#[test]
fn a_pattern_that_needs_too_many_tiles_is_left_out_and_reported() {
    let i = imp(&doc(r##"<defs><pattern id="p" width="1" height="1" patternUnits="userSpaceOnUse"><rect width=".5" height=".5"/></pattern></defs><rect width="100" height="100" fill="url(#p)" stroke="#000"/>"##));
    assert!(has_warning(&i, "tiles for this shape"), "{:?}", i.warnings);
    let r = rect(&i.scene.elements[0]);
    assert_eq!(r.style.fill, Some(Paint::None));
    assert_eq!(i.scene.elements.len(), 1, "no layer, just the shape with its stroke");
}

#[test]
fn a_pattern_on_a_stroke_is_reported_and_a_degenerate_pattern_draws_nothing() {
    let s = imp(&doc(&format!(r##"{PAT10}<rect width="20" height="10" fill="none" stroke="url(#p)" stroke-width="3"/>"##)));
    assert!(has_warning(&s, "used on a stroke"), "{:?}", s.warnings);
    let zero = imp(&doc(r##"<defs><pattern id="p" width="0" height="10" patternUnits="userSpaceOnUse"><rect width="5" height="5"/></pattern></defs><rect width="20" height="10" fill="url(#p)"/>"##));
    assert_eq!(rect(&zero.scene.elements[0]).style.fill, Some(Paint::None));
    let empty = imp(&doc(r##"<defs><pattern id="p" width="10" height="10" patternUnits="userSpaceOnUse"/></defs><rect width="20" height="10" fill="url(#p)"/>"##));
    assert_eq!(rect(&empty.scene.elements[0]).style.fill, Some(Paint::None));
}

#[test]
fn circles_and_paths_get_pattern_fills_and_text_is_clipped_by_its_glyphs() {
    let c = imp(&doc(&format!(r##"{PAT10}<circle cx="10" cy="10" r="10" fill="url(#p)"/>"##)));
    let (_, pat, _) = pattern_parts(&c);
    assert_eq!(pat.children.len(), 4);
    assert!(matches!(&pat.clip_path.as_ref().unwrap()[0], Element::Circle(_)));
    let p = imp(&doc(&format!(r##"{PAT10}<path d="M0 0 L20 0 L10 20 Z" fill="url(#p)"/>"##)));
    assert!(matches!(&pattern_parts(&p).1.clip_path.as_ref().unwrap()[0], Element::Path(_)));
    let t = imp(&doc(&format!(r##"{PAT10}<text x="5" y="30" font-size="20" fill="url(#p)">Hi</text>"##)));
    assert!(t.warnings.iter().all(|w| !w.contains("pattern")), "{:?}", t.warnings);
    assert!(matches!(&pattern_parts(&t).1.clip_path.as_ref().unwrap()[0], Element::Text(_)));
}

#[test]
fn pattern_fills_survive_write_and_parse_without_markers() {
    let i = imp(&doc(&format!(r##"{PAT10}<rect width="30" height="20" fill="url(#p)" stroke="#00f"/>"##)));
    let text = msx_parser::scene_to_msx(&i.scene).expect("writable");
    assert!(!text.contains("pattern:"), "the marker never reaches the source");
    let back = msx_parser::parse_scene(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    assert_eq!(format!("{:?}", back.elements), format!("{:?}", i.scene.elements));
}

// ── Filters ───────────────────────────────────────────────────────────────

fn layer_of(e: &Element) -> &Layer {
    match e {
        Element::Layer(l) => l,
        other => panic!("expected a layer, got {other:?}"),
    }
}

/// The layer that carries the effects of a filtered element: inside the layer
/// that carries its transform and opacity.
fn filter_layer(i: &Imported) -> &Layer {
    layer_of(&layer_of(&i.scene.elements[0]).children[0])
}

fn region_of(l: &Layer) -> (f64, f64, f64, f64) {
    let r = rect(&l.clip_path.as_ref().expect("the filter region clips the layer")[0]);
    (r.x, r.y, r.width, r.height)
}

fn region_is(l: &Layer, want: (f64, f64, f64, f64)) -> bool {
    let got = region_of(l);
    close(got.0, want.0) && close(got.1, want.1) && close(got.2, want.2) && close(got.3, want.3)
}

fn filtered(filter: &str, shape: &str) -> Imported {
    imp(&doc(&format!("<defs>{filter}</defs>{shape}")))
}

const SQUARE: &str = r##"<rect x="20" y="20" width="60" height="60" fill="#010203" filter="url(#f)"/>"##;

#[test]
fn a_blur_filter_becomes_a_layer_with_a_blur_and_the_default_region() {
    let i = filtered(r#"<filter id="f"><feGaussianBlur stdDeviation="4"/></filter>"#, SQUARE);
    let l = filter_layer(&i);
    assert_eq!(l.effects, vec![msx_ast::Effect::Blur { radius: 4.0 }]);
    // minus 10 percent, 120 percent of the 60 by 60 box
    assert!(region_is(l, (14.0, 14.0, 72.0, 72.0)), "{:?}", region_of(l));
    assert_eq!(fill(&rect(&l.children[0]).style), Color::rgb(1, 2, 3));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
}

#[test]
fn the_element_transform_and_opacity_sit_outside_the_filter_layer() {
    let i = filtered(
        r#"<filter id="f"><feGaussianBlur stdDeviation="2"/></filter>"#,
        r##"<rect x="20" y="20" width="60" height="60" fill="#010203" opacity=".5" transform="translate(5 6)" filter="url(#f)"/>"##,
    );
    let outer = layer_of(&i.scene.elements[0]);
    assert!(outer.transform.is_some());
    assert!(close(outer.opacity, 0.5));
    let inner = filter_layer(&i);
    assert!(inner.transform.is_none());
    assert!(close(inner.opacity, 1.0));
    let r = rect(&inner.children[0]);
    assert!(r.transform.is_none());
    assert_eq!(r.style.opacity, Some(1.0));
}

#[test]
fn a_filter_on_a_group_wraps_all_its_children() {
    let i = filtered(
        r#"<filter id="f"><feGaussianBlur stdDeviation="3"/></filter>"#,
        r#"<g filter="url(#f)"><rect x="10" y="10" width="20" height="20"/><rect x="50" y="50" width="20" height="20"/></g>"#,
    );
    let l = filter_layer(&i);
    assert_eq!(l.children.len(), 2);
    // the children span 10..70, so the region is 10 - 6 .. 70 + 6
    assert!(region_is(l, (4.0, 4.0, 72.0, 72.0)), "{:?}", region_of(l));
}

#[test]
fn region_fractions_and_user_space_regions() {
    let i = filtered(r#"<filter id="f" x="0.1" y="0.2" width="0.8" height="0.6"><feGaussianBlur stdDeviation="1"/></filter>"#, SQUARE);
    assert!(region_is(filter_layer(&i), (26.0, 32.0, 48.0, 36.0)));
    let i = filtered(
        r#"<filter id="f" filterUnits="userSpaceOnUse" x="10" y="20" width="80" height="50"><feGaussianBlur stdDeviation="1"/></filter>"#,
        SQUARE,
    );
    assert!(region_is(filter_layer(&i), (10.0, 20.0, 80.0, 50.0)));
    let i = filtered(r#"<filter id="f" filterUnits="userSpaceOnUse"><feGaussianBlur stdDeviation="1"/></filter>"#, SQUARE);
    assert!(region_is(filter_layer(&i), (-10.0, -10.0, 120.0, 120.0)), "the default region is 120 percent of the viewport");
    let i = filtered(r#"<filter id="f" filterUnits="bogus"><feGaussianBlur stdDeviation="1"/></filter>"#, SQUARE);
    assert!(region_is(filter_layer(&i), (14.0, 14.0, 72.0, 72.0)), "an unknown unit reads as objectBoundingBox");
}

#[test]
fn elements_with_a_broken_filter_are_not_drawn() {
    let missing = imp(&doc(SQUARE));
    assert!(missing.scene.elements.is_empty());
    assert!(has_warning(&missing, "does not exist"));

    let empty = filtered(r#"<filter id="f"/>"#, SQUARE);
    assert!(empty.scene.elements.is_empty());
    assert!(has_warning(&empty, "no primitives"));

    let negative = filtered(r#"<filter id="f" width="-50"><feGaussianBlur stdDeviation="2"/></filter>"#, SQUARE);
    assert!(negative.scene.elements.is_empty());
    assert!(has_warning(&negative, "no area"));

    let not_a_filter = filtered(r#"<rect id="f" width="1" height="1"/>"#, SQUARE);
    assert!(not_a_filter.scene.elements.is_empty());
    assert!(has_warning(&not_a_filter, "is a <rect>"));

    let line = filtered(
        r#"<filter id="f"><feGaussianBlur stdDeviation="1"/></filter>"#,
        r##"<line x1="50" y1="10" x2="50" y2="90" stroke="#010203" stroke-width="10" filter="url(#f)"/>"##,
    );
    assert!(line.scene.elements.is_empty(), "objectBoundingBox units on a line have no area");
}

#[test]
fn deviations_that_blur_nothing_leave_the_picture_alone() {
    for std in ["", "-5", "0", "0 0", "5 10 15 20"] {
        let i = filtered(&format!(r#"<filter id="f"><feGaussianBlur stdDeviation="{std}"/></filter>"#), SQUARE);
        assert!(filter_layer(&i).effects.is_empty(), "stdDeviation=\"{std}\"");
        assert!(i.warnings.is_empty(), "stdDeviation=\"{std}\": {:?}", i.warnings);
    }
    let i = filtered(r#"<filter id="f"><feGaussianBlur/></filter>"#, SQUARE);
    assert!(filter_layer(&i).effects.is_empty());
    let i = filtered(r#"<filter id="f"><feGaussianBlur stdDeviation="4 4"/></filter>"#, SQUARE);
    assert_eq!(filter_layer(&i).effects, vec![msx_ast::Effect::Blur { radius: 4.0 }]);
}

#[test]
fn a_different_blur_per_axis_becomes_a_blur_xy() {
    for (std, rx, ry) in [("5 0", 5.0, 0.0), ("0 5", 0.0, 5.0), ("20 2", 20.0, 2.0)] {
        let i = filtered(&format!(r#"<filter id="f"><feGaussianBlur stdDeviation="{std}"/></filter>"#), SQUARE);
        assert_eq!(filter_layer(&i).effects, vec![msx_ast::Effect::BlurXY { rx, ry }], "stdDeviation=\"{std}\"");
        assert!(i.warnings.is_empty(), "stdDeviation=\"{std}\": {:?}", i.warnings);
    }
    // A shadow has one blur radius in the effect chain, so an uneven one is a graph.
    let i = filtered(r#"<filter id="f"><feDropShadow stdDeviation="5 1"/></filter>"#, SQUARE);
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let g = graph_of(&i);
    assert!(g.nodes.iter().any(|n| matches!(n.op, msx_ast::FilterOp::Blur { rx, ry, .. } if rx == 5.0 && ry == 1.0)), "{g:?}");
}

#[test]
fn a_chain_of_blurs_applies_in_order() {
    let i = filtered(r#"<filter id="f"><feGaussianBlur stdDeviation="-1"/><feGaussianBlur stdDeviation="4"/></filter>"#, SQUARE);
    assert_eq!(filter_layer(&i).effects, vec![msx_ast::Effect::Blur { radius: 4.0 }]);
    let i = filtered(
        r#"<filter id="f"><feGaussianBlur stdDeviation="2" result="a"/><feGaussianBlur in="a" stdDeviation="3"/></filter>"#,
        SQUARE,
    );
    assert_eq!(filter_layer(&i).effects, vec![msx_ast::Effect::Blur { radius: 2.0 }, msx_ast::Effect::Blur { radius: 3.0 }]);
}

#[test]
fn drop_shadow_primitives_become_drop_shadow_effects() {
    let i = filtered(
        r#"<filter id="f"><feDropShadow dx="4" dy="6" stdDeviation="3" flood-color="blue" flood-opacity=".5"/></filter>"#,
        SQUARE,
    );
    assert_eq!(
        filter_layer(&i).effects,
        vec![msx_ast::Effect::DropShadow { offset_x: 4.0, offset_y: 6.0, blur_radius: 3.0, color: Color::rgb(0, 0, 255), opacity: 0.5 }]
    );
    let i = filtered(r#"<filter id="f"><feDropShadow/></filter>"#, SQUARE);
    assert_eq!(
        filter_layer(&i).effects,
        vec![msx_ast::Effect::DropShadow { offset_x: 2.0, offset_y: 2.0, blur_radius: 2.0, color: Color::BLACK, opacity: 1.0 }]
    );
    let i = filtered(r#"<filter id="f"><feDropShadow stdDeviation="0" dx="6" dy="6" flood-color="rgba(0,0,255,.5)" flood-opacity=".5"/></filter>"#, SQUARE);
    let msx_ast::Effect::DropShadow { blur_radius, color, opacity, .. } = filter_layer(&i).effects[0].clone() else { panic!("a shadow") };
    assert_eq!(blur_radius, 0.0);
    assert_eq!(color, Color::rgb(0, 0, 255));
    assert!((opacity - 0.25).abs() < 0.01, "the color alpha and the flood opacity multiply, got {opacity}");
}

#[test]
fn offsets_move_the_content_before_the_effects() {
    let i = filtered(r#"<filter id="f"><feOffset dx="5" dy="3"/><feGaussianBlur stdDeviation="2"/></filter>"#, SQUARE);
    let l = filter_layer(&i);
    assert_eq!(l.effects, vec![msx_ast::Effect::Blur { radius: 2.0 }]);
    let Element::Group(g) = &l.children[0] else { panic!("the content sits in a moved group") };
    assert!(matches!(g.transform, Some(Transform::Translate { x, y }) if close(x, 5.0) && close(y, 3.0)));
}

#[test]
fn filters_inherit_attributes_and_primitives_through_href() {
    let i = filtered(
        r##"<filter id="base" x="0.1" y="0.2" width="0.8" height="0.6"/><filter id="f" xlink:href="#base"><feGaussianBlur stdDeviation="2"/></filter>"##,
        SQUARE,
    );
    assert!(region_is(filter_layer(&i), (26.0, 32.0, 48.0, 36.0)));
    let i = filtered(r##"<filter id="base"><feGaussianBlur stdDeviation="6"/></filter><filter id="f" xlink:href="#base"/>"##, SQUARE);
    assert_eq!(filter_layer(&i).effects, vec![msx_ast::Effect::Blur { radius: 6.0 }]);
    let i = filtered(r##"<rect id="r" width="1" height="1"/><filter id="f" xlink:href="#r"><feGaussianBlur stdDeviation="4"/></filter>"##, SQUARE);
    assert_eq!(filter_layer(&i).effects, vec![msx_ast::Effect::Blur { radius: 4.0 }], "an href to something else is ignored");
    let i = filtered(
        r##"<filter id="f" xlink:href="#g"><feGaussianBlur stdDeviation="4"/></filter><filter id="g" xlink:href="#f"><feGaussianBlur stdDeviation="9"/></filter>"##,
        SQUARE,
    );
    assert_eq!(filter_layer(&i).effects, vec![msx_ast::Effect::Blur { radius: 4.0 }], "a loop ends");
}

#[test]
fn primitives_without_a_layer_effect_are_reported_and_the_element_drawn_plain() {
    for body in [
        r#"<feImage/>"#,
        r#"<feImage href="a.png"/>"#,
        r#"<feGaussianBlur stdDeviation="3"/><feImage/>"#,
    ] {
        let i = filtered(&format!(r#"<filter id="f">{body}</filter>"#), SQUARE);
        assert!(matches!(i.scene.elements[0], Element::Rect(_)), "{body}");
        assert!(has_warning(&i, "which is not supported"), "{body}: {:?}", i.warnings);
    }
}

#[test]
fn primitive_units_scale_the_deviation_by_the_box() {
    let i = filtered(r#"<filter id="f" primitiveUnits="objectBoundingBox"><feGaussianBlur stdDeviation="0.1"/></filter>"#, SQUARE);
    assert_eq!(filter_layer(&i).effects, vec![msx_ast::Effect::Blur { radius: 6.0 }]);
    let i = filtered(
        r#"<filter id="f" primitiveUnits="objectBoundingBox"><feGaussianBlur stdDeviation="0.1"/></filter>"#,
        r##"<rect x="20" y="20" width="60" height="30" fill="#010203" filter="url(#f)"/>"##,
    );
    assert_eq!(filter_layer(&i).effects, vec![msx_ast::Effect::BlurXY { rx: 6.0, ry: 3.0 }], "the deviation follows each side of the box");
}

#[test]
fn css_blur_function() {
    let i = imp(&doc(r##"<rect x="20" y="20" width="60" height="60" fill="#010203" style="filter: blur(5px)"/>"##));
    let l = filter_layer(&i);
    assert_eq!(l.effects, vec![msx_ast::Effect::Blur { radius: 5.0 }]);
    assert!(l.clip_path.is_none(), "a filter function has no region clip");
    for ok_but_nothing in ["blur(0)", "blur()"] {
        let i = imp(&doc(&format!(r##"<rect width="10" height="10" style="filter: {ok_but_nothing}"/>"##)));
        assert!(matches!(i.scene.elements[0], Element::Rect(_)), "{ok_but_nothing}");
        assert!(i.warnings.is_empty(), "{ok_but_nothing}");
    }
    for bad in ["blur(-1px)", "blur(5px 5px)", "blur(10%)", "sepia(-1)", "grayscale(abc)", "invert(1 2)", "hue-rotate(10foo)"] {
        let i = imp(&doc(&format!(r##"<rect width="10" height="10" style="filter: {bad}"/>"##)));
        assert!(matches!(i.scene.elements[0], Element::Rect(_)), "{bad}");
        assert!(has_warning(&i, "which is not supported"), "{bad}: {:?}", i.warnings);
    }
}

#[test]
fn css_drop_shadow_function() {
    let red = Color::rgb(255, 0, 0);
    for value in ["drop-shadow(2px 3px 4px red)", "drop-shadow(red 2px 3px 4px)", "drop-shadow(2px 3px 4px #f00)", "drop-shadow(2px 3px 4px rgb(255, 0, 0))"] {
        let i = imp(&doc(&format!(r##"<rect width="10" height="10" style="filter: {value}"/>"##)));
        assert_eq!(
            filter_layer(&i).effects,
            vec![msx_ast::Effect::DropShadow { offset_x: 2.0, offset_y: 3.0, blur_radius: 4.0, color: red, opacity: 1.0 }],
            "{value}"
        );
    }
    let i = imp(&doc(r##"<rect width="10" height="10" color="#0000ff" style="filter: drop-shadow(1px 2px)"/>"##));
    assert_eq!(
        filter_layer(&i).effects,
        vec![msx_ast::Effect::DropShadow { offset_x: 1.0, offset_y: 2.0, blur_radius: 0.0, color: Color::rgb(0, 0, 255), opacity: 1.0 }],
        "the default color is currentColor"
    );
    for bad in ["drop-shadow()", "drop-shadow(2px)", "drop-shadow(2px, 3px)", "drop-shadow(2px 3px -1px)", "drop-shadow(10% 3px)", "drop-shadow(1px 2px 3px 4px)"] {
        let i = imp(&doc(&format!(r##"<rect width="10" height="10" style="filter: {bad}"/>"##)));
        assert!(matches!(i.scene.elements[0], Element::Rect(_)), "{bad}");
        assert!(has_warning(&i, "which is not supported"), "{bad}");
    }
}

#[test]
fn a_list_applies_its_filters_in_order_with_the_first_innermost() {
    let i = filtered(
        r#"<filter id="f"><feGaussianBlur stdDeviation="2"/></filter>"#,
        r##"<rect x="20" y="20" width="60" height="60" fill="#010203" style="filter: url(#f) drop-shadow(1px 1px)"/>"##,
    );
    let outer_fx = filter_layer(&i);
    assert!(matches!(outer_fx.effects[0], msx_ast::Effect::DropShadow { .. }));
    let inner_fx = layer_of(&outer_fx.children[0]);
    assert_eq!(inner_fx.effects, vec![msx_ast::Effect::Blur { radius: 2.0 }]);
}

#[test]
fn one_missing_url_in_a_list_is_skipped_when_another_filter_works() {
    let i = filtered(r#"<filter id="f"><feGaussianBlur stdDeviation="2"/></filter>"#, r#"<rect width="10" height="10" style="filter: url(#f) url(#nope)"/>"#);
    assert_eq!(filter_layer(&i).effects, vec![msx_ast::Effect::Blur { radius: 2.0 }]);
    assert!(has_warning(&i, "that entry of the list is skipped"), "{:?}", i.warnings);
}

#[test]
fn filtered_scenes_survive_write_and_parse() {
    let i = filtered(
        r##"<filter id="f" x="0" y="0" width="1.5" height="1.5"><feOffset dx="2" dy="2"/><feDropShadow dx="3" dy="3" stdDeviation="2" flood-color="#334455" flood-opacity=".6"/></filter>"##,
        r##"<rect x="20" y="20" width="60" height="60" fill="#010203" transform="rotate(5)" filter="url(#f)"/><circle cx="50" cy="50" r="10" style="filter: blur(3px)"/>"##,
    );
    let text = msx_parser::scene_to_msx(&i.scene).expect("written");
    let back = msx_parser::parse_scene(&text).expect("parsed");
    assert_eq!(msx_parser::scene_to_msx(&back).expect("written again"), text);
}

#[test]
fn em_in_a_filter_function_is_the_font_size_of_the_element() {
    let i = imp(&doc(r##"<rect width="10" height="10" font-size="20" style="filter: drop-shadow(blue 0.5em 1em 0.1em)"/>"##));
    assert_eq!(
        filter_layer(&i).effects,
        vec![msx_ast::Effect::DropShadow { offset_x: 10.0, offset_y: 20.0, blur_radius: 2.0, color: Color::rgb(0, 0, 255), opacity: 1.0 }]
    );
}

// ── set, visibility, display ────────────────────────────────────────────────

#[test]
fn set_holds_a_value_from_its_begin_to_the_end() {
    let i = imp(&doc(r##"<rect width="5" height="5"><set attributeName="opacity" to="0.25" begin="1s"/></rect>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert_eq!(i.scene.loop_mode, msx_ast::LoopMode::Once);
    assert!((i.scene.duration - 1.004).abs() < 1e-9, "{}", i.scene.duration);
    assert!(close(layer_opacity_at(&i, 0.5), 1.0));
    assert!(close(layer_opacity_at(&i, 1.5), 0.25));
    assert!(close(layer_opacity_at(&i, 99.0), 0.25));
}

#[test]
fn set_with_a_dur_goes_back_unless_it_freezes() {
    let back = imp(&doc(r##"<rect width="5" height="5"><set attributeName="opacity" to="0" begin="1s" dur="1s"/></rect>"##));
    assert!(close(layer_opacity_at(&back, 0.5), 1.0) && close(layer_opacity_at(&back, 1.5), 0.0) && close(layer_opacity_at(&back, 2.5), 1.0));
    let frozen = imp(&doc(r##"<rect width="5" height="5"><set attributeName="opacity" to="0" begin="1s" dur="1s" fill="freeze"/></rect>"##));
    assert!(close(layer_opacity_at(&frozen, 1.5), 0.0) && close(layer_opacity_at(&frozen, 2.5), 0.0));
    let repeated = imp(&doc(r##"<rect width="5" height="5"><set attributeName="opacity" to="0" begin="1s" dur="1s" repeatCount="3"/></rect>"##));
    assert!(close(layer_opacity_at(&repeated, 3.5), 0.0) && close(layer_opacity_at(&repeated, 4.5), 1.0), "a constant repeated is one hold of the whole active time");
}

#[test]
fn set_works_for_the_geometry_attributes_too() {
    let i = imp(&doc(r##"<circle cx="10" cy="10" r="3"><set attributeName="cx" to="30" begin="1s" fill="freeze"/></circle>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert!(near(shape_point(&i, 0.0, 10.0, 10.0), (10.0, 10.0)));
    assert!(near(shape_point(&i, 2.0, 10.0, 10.0), (30.0, 10.0)));
}

#[test]
fn set_without_a_readable_value_is_reported() {
    let i = imp(&doc(r##"<rect width="5" height="5"><set attributeName="opacity" begin="1s"/></rect><rect width="5" height="5"><set attributeName="opacity" to="lots"/></rect>"##));
    assert!(has_warning(&i, "it has no to"), "{:?}", i.warnings);
    assert!(has_warning(&i, "to=\"lots\" cannot be read"), "{:?}", i.warnings);
    assert!(i.scene.animations.is_empty());
}

#[test]
fn set_hides_a_visible_element_for_a_while() {
    for what in [r##"attributeName="visibility" to="hidden""##, r##"attributeName="display" to="none""##] {
        let i = imp(&doc(&format!(r##"<rect width="5" height="5"><set {what} begin="1s" dur="1s"/></rect>"##)));
        assert!(i.warnings.is_empty(), "{what}: {:?}", i.warnings);
        assert!(close(layer_opacity_at(&i, 0.5), 1.0) && close(layer_opacity_at(&i, 1.5), 0.0) && close(layer_opacity_at(&i, 2.5), 1.0), "{what}");
    }
}

#[test]
fn set_shows_an_element_that_starts_hidden() {
    for (start, what) in [
        (r##"visibility="hidden""##, r##"attributeName="visibility" to="visible""##),
        (r##"display="none""##, r##"attributeName="display" to="inline""##),
        (r##"style="display:none""##, r##"attributeName="display" to="block""##),
    ] {
        let i = imp(&doc(&format!(r##"<rect id="r" width="5" height="5" {start}><set {what} begin="2s" fill="freeze"/></rect>"##)));
        assert!(i.warnings.is_empty(), "{start}: {:?}", i.warnings);
        let Element::Layer(l) = &i.scene.elements[0] else { panic!("a layer: {:?}", i.scene.elements) };
        assert!(matches!(&l.children[0], Element::Rect(r) if r.id.as_deref() == Some("r")), "{start}: the rect is built");
        assert!(close(layer_opacity_at(&i, 1.0), 0.0) && close(layer_opacity_at(&i, 3.0), 1.0), "{start}");
    }
}

#[test]
fn only_the_animated_element_is_built_visible() {
    let i = imp(&doc(r##"<g visibility="hidden"><rect id="a" width="5" height="5"/><rect id="b" width="5" height="5"><set attributeName="visibility" to="visible" begin="1s" fill="freeze"/></rect></g>"##));
    let mut ids = Vec::new();
    fn collect(e: &Element, ids: &mut Vec<String>) {
        match e {
            Element::Group(g) => g.children.iter().for_each(|c| collect(c, ids)),
            Element::Layer(l) => l.children.iter().for_each(|c| collect(c, ids)),
            Element::Rect(r) => ids.push(r.id.clone().unwrap_or_default()),
            _ => {}
        }
    }
    i.scene.elements.iter().for_each(|e| collect(e, &mut ids));
    assert!(!ids.contains(&"a".to_string()), "the sibling stays hidden: {ids:?}");
    assert!(ids.contains(&"b".to_string()), "{ids:?}");
}

#[test]
fn a_set_that_never_shows_a_hidden_element_is_reported() {
    let i = imp(&doc(r##"<rect width="5" height="5" visibility="hidden"><set attributeName="visibility" to="hidden" begin="1s"/></rect>"##));
    assert!(has_warning(&i, "never changes its visibility"), "{:?}", i.warnings);
    assert!(i.scene.animations.is_empty());
    assert!(!i.scene.elements.iter().any(|e| matches!(e, Element::Layer(_))), "nothing is wrapped or shown");
}

#[test]
fn animate_switches_visibility_without_blending() {
    let i = imp(&doc(r##"<rect width="5" height="5"><animate attributeName="visibility" values="visible;hidden;visible" keyTimes="0;0.5;1" dur="2s" repeatCount="indefinite"/></rect>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert_eq!(i.scene.duration, 2.0);
    assert!(close(layer_opacity_at(&i, 0.5), 1.0) && close(layer_opacity_at(&i, 1.5), 0.0));
    assert!(close(layer_opacity_at(&i, 2.5), 1.0), "and loops");
    let from_to = imp(&doc(r##"<rect width="5" height="5"><animate attributeName="visibility" from="hidden" to="visible" dur="2s" fill="freeze"/></rect>"##));
    assert!(close(layer_opacity_at(&from_to, 0.5), 0.0) && close(layer_opacity_at(&from_to, 1.5), 1.0), "a discrete from-to switches halfway");
}

#[test]
fn set_visibility_keeps_the_element_opacity() {
    let i = imp(&doc(r##"<rect width="5" height="5" opacity=".5"><set attributeName="visibility" to="hidden" begin="1s" dur="1s"/></rect>"##));
    let Element::Layer(outer) = &i.scene.elements[0] else { panic!("a layer") };
    assert!(matches!(&outer.children[0], Element::Rect(r) if r.style.opacity == Some(0.5)), "{:?}", outer.children);
    assert!(close(layer_opacity_at(&i, 0.5), 1.0) && close(layer_opacity_at(&i, 1.5), 0.0));
}

// ── animateMotion ───────────────────────────────────────────────────────────

#[test]
fn animate_motion_follows_the_path_at_constant_speed() {
    let i = imp(&doc(r##"<rect id="r" width="4" height="4"><animateMotion path="M 0 0 L 10 0 L 10 10" dur="2s" fill="freeze"/></rect>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert_eq!(i.scene.duration, 2.0);
    assert_eq!(i.scene.animations.len(), 2, "no heading channel without rotate");
    for (t, want) in [(0.0, (0.0, 0.0)), (0.5, (5.0, 0.0)), (1.0, (10.0, 0.0)), (1.5, (10.0, 5.0)), (2.0, (10.0, 10.0)), (5.0, (10.0, 10.0))] {
        assert!(near(frame_point(&i, t, 0.0, 0.0), want), "t={t}: {:?}", frame_point(&i, t, 0.0, 0.0));
    }
}

#[test]
fn animate_motion_goes_back_after_its_end_unless_it_freezes() {
    let i = imp(&doc(r##"<rect width="4" height="4"><animateMotion path="M 3 0 L 13 0" begin="1s" dur="1s"/></rect><rect width="1" height="1" transform="translate(0 50)"/>"##));
    assert!(near(frame_point(&i, 0.5, 0.0, 0.0), (0.0, 0.0)));
    assert!(near(frame_point(&i, 1.5, 0.0, 0.0), (8.0, 0.0)));
    assert!(near(frame_point(&i, 3.0, 0.0, 0.0), (0.0, 0.0)));
}

#[test]
fn animate_motion_loops_when_it_repeats() {
    let i = imp(&doc(r##"<rect width="4" height="4"><animateMotion path="M 0 0 L 20 0" dur="2s" repeatCount="indefinite"/></rect>"##));
    assert_eq!(i.scene.loop_mode, msx_ast::LoopMode::Loop);
    assert_eq!(i.scene.duration, 2.0);
    assert!(near(frame_point(&i, 0.5, 0.0, 0.0), (5.0, 0.0)));
    assert!(near(frame_point(&i, 2.5, 0.0, 0.0), (5.0, 0.0)));
}

#[test]
fn rotate_auto_turns_the_element_along_the_path() {
    let i = imp(&doc(r##"<rect width="4" height="4"><animateMotion path="M 0 0 L 10 0 L 10 10" rotate="auto" dur="2s" fill="freeze"/></rect>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert_eq!(track(&i, msx_ast::AnimatedProperty::Rotate).len(), 1);
    let heading = |t: f64| track(&i, msx_ast::AnimatedProperty::Rotate)[0].evaluate(t).expect("a heading");
    assert!(heading(0.5).abs() < 1e-9 && (heading(1.5) - 90.0).abs() < 1e-9, "{} {}", heading(0.5), heading(1.5));
    // The corner is a quick turn, not a slow one.
    assert!(heading(0.99) < 1e-9 && (heading(1.01) - 90.0).abs() < 1e-9);
    // Half way along the second leg the element faces down, so its local (4, 0) is 4 below its place.
    let (x, y) = frame_point(&i, 1.5, 4.0, 0.0);
    assert!((x - 10.0).abs() < 1e-6 && (y - 9.0).abs() < 0.02, "({x}, {y}); the turn at the corner takes a millisecond");
    let rev = imp(&doc(r##"<rect width="4" height="4"><animateMotion path="M 0 0 L 10 0" rotate="auto-reverse" dur="1s" fill="freeze"/></rect>"##));
    assert!((track(&rev, msx_ast::AnimatedProperty::Rotate)[0].evaluate(0.5).unwrap() - 180.0).abs() < 1e-9);
    let fixed = imp(&doc(r##"<rect width="4" height="4"><animateMotion path="M 0 0 L 10 0" rotate="30" dur="1s" fill="freeze"/></rect>"##));
    assert!((track(&fixed, msx_ast::AnimatedProperty::Rotate)[0].evaluate(0.5).unwrap() - 30.0).abs() < 1e-9);
}

#[test]
fn a_curved_path_is_followed_closely() {
    // A half circle of radius 50 centred on (50, 0), taken in 4s.
    let i = imp(&doc(r##"<rect width="2" height="2"><animateMotion path="M 0 0 A 50 50 0 0 1 100 0" dur="4s" fill="freeze"/></rect>"##));
    let (x, y) = frame_point(&i, 2.0, 0.0, 0.0);
    assert!((x - 50.0).abs() < 0.3 && (y + 50.0).abs() < 0.3, "{x} {y}");
    for t in [0.3, 0.9, 1.7, 2.6, 3.4] {
        let (x, y) = frame_point(&i, t, 0.0, 0.0);
        assert!(((x - 50.0).hypot(y) - 50.0).abs() < 0.2, "t={t}: ({x}, {y}) is off the circle");
    }
}

#[test]
fn mpath_takes_the_path_of_another_element() {
    let i = imp(&doc(r##"<defs><path id="p" d="M 0 0 L 20 0"/></defs><rect width="4" height="4"><animateMotion dur="2s" fill="freeze"><mpath href="#p"/></animateMotion></rect>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert!(near(frame_point(&i, 1.0, 0.0, 0.0), (10.0, 0.0)));
    let wins = imp(&doc(r##"<defs><path id="p" d="M 0 0 L 20 0"/></defs><rect width="4" height="4"><animateMotion path="M 0 0 L 0 100" dur="2s" fill="freeze"><mpath xlink:href="#p"/></animateMotion></rect>"##));
    assert!(near(frame_point(&wins, 2.0, 0.0, 0.0), (20.0, 0.0)), "mpath beats path");
    let bad = imp(&doc(r##"<rect width="4" height="4"><animateMotion dur="2s"><mpath href="#nothing"/></animateMotion></rect>"##));
    assert!(has_warning(&bad, "mpath does not point at an element"), "{:?}", bad.warnings);
}

#[test]
fn key_points_set_how_far_along_the_path_at_each_key_time() {
    let i = imp(&doc(r##"<rect width="4" height="4"><animateMotion path="M 0 0 L 100 0" keyPoints="0;0.8;1" keyTimes="0;0.25;1" calcMode="linear" dur="4s" fill="freeze"/></rect>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert!(near(frame_point(&i, 1.0, 0.0, 0.0), (80.0, 0.0)));
    assert!(near(frame_point(&i, 0.5, 0.0, 0.0), (40.0, 0.0)));
    assert!(near(frame_point(&i, 4.0, 0.0, 0.0), (100.0, 0.0)));
    let no_times = imp(&doc(r##"<rect width="4" height="4"><animateMotion path="M 0 0 L 100 0" keyPoints="0;1" dur="4s" fill="freeze"/></rect>"##));
    assert!(has_warning(&no_times, "keyPoints without keyTimes"), "{:?}", no_times.warnings);
    let outside = imp(&doc(r##"<rect width="4" height="4"><animateMotion path="M 0 0 L 100 0" keyPoints="0;1.5" keyTimes="0;1" dur="4s"/></rect>"##));
    assert!(has_warning(&outside, "keyPoints must lie in 0 to 1"), "{:?}", outside.warnings);
}

#[test]
fn key_points_that_go_back_match_the_web_platform_test() {
    // web-platform-tests svg/animations/animateMotion-keyPoints-001: a path of 250, keyPoints 1;0 over 5s,
    // and the element's own transform comes first.
    let i = imp(&doc(r##"<rect width="100" height="100" transform="translate(100, -50)"><animateMotion dur="5s" keyPoints="1;0" keyTimes="0;1" path="M-200,50h250"/></rect>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    for (t, want) in [(1.0, 100.0), (2.0, 50.0), (3.0, 0.0)] {
        let (x, y) = frame_point(&i, t, 0.0, 0.0);
        assert!((x - want).abs() < 1e-3 && y.abs() < 1e-6, "t={t}: ({x}, {y}) wanted x {want}");
    }
    // The same with a bad keyPoints is ignored (the animation then runs forward over the path).
    let bad = imp(&doc(r##"<rect width="100" height="100" transform="translate(100, -50)"><animateMotion dur="5s" keyPoints="X" keyTimes="0;1" path="M-200,50h250"/></rect>"##));
    assert!(has_warning(&bad, "keyPoints is not a list of numbers"), "{:?}", bad.warnings);
}

#[test]
fn values_are_points_on_a_path() {
    let paced = imp(&doc(r##"<rect width="4" height="4"><animateMotion values="0,0; 10,0; 10,30" dur="4s" fill="freeze"/></rect>"##));
    assert!(paced.warnings.is_empty(), "{:?}", paced.warnings);
    assert!(near(frame_point(&paced, 1.0, 0.0, 0.0), (10.0, 0.0)), "paced: a quarter of the length takes a quarter of the time");
    let linear = imp(&doc(r##"<rect width="4" height="4"><animateMotion values="0,0; 4,0; 40,0" calcMode="linear" dur="4s" fill="freeze"/></rect>"##));
    assert!(near(frame_point(&linear, 2.0, 0.0, 0.0), (4.0, 0.0)), "linear: the values are evenly spaced in time");
    let by = imp(&doc(r##"<rect width="4" height="4"><animateMotion by="6,8" dur="2s" fill="freeze"/></rect>"##));
    assert!(near(frame_point(&by, 1.0, 0.0, 0.0), (3.0, 4.0)));
}

#[test]
fn animate_motion_sits_inside_the_transform_and_outside_the_geometry() {
    let i = imp(&doc(r##"<rect x="10" y="10" width="4" height="4" transform="translate(100 0)"><animateMotion path="M 0 0 L 20 0" dur="2s" fill="freeze"/><animate attributeName="x" from="10" to="30" dur="2s" fill="freeze"/></rect>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    // Static translate(100 0), motion +20 and x +20: the rect's corner (10, 10) lands at (100 + 20 + 20 + 10, 10).
    assert!(near(frame_point(&i, 2.0, 10.0, 10.0), (150.0, 10.0)), "{:?}", frame_point(&i, 2.0, 10.0, 10.0));
}

#[test]
fn animate_motion_that_cannot_run_is_reported() {
    for (attrs, needle) in [
        (r##"path="M 5 5" dur="1s""##, "no length"),
        (r##"path="M 0 0 L 9 9" calcMode="spline" keySplines=".4 0 .6 1" dur="1s""##, "calcMode=\"spline\" is not supported"),
        (r##"path="M 0 0 L 9 9" calcMode="discrete" dur="1s""##, "calcMode=\"discrete\" is not supported"),
        (r##"path="M 0 0 L 9 9" rotate="sideways" dur="1s""##, "rotate=\"sideways\""),
        (r##"dur="1s""##, "no path or mpath"),
        (r##"path="not a path" dur="1s""##, "cannot be read"),
        (r##"values="1,1" dur="1s""##, "only one point"),
    ] {
        let i = imp(&doc(&format!(r##"<rect width="4" height="4"><animateMotion {attrs}/></rect>"##)));
        assert!(has_warning(&i, needle), "no warning for {needle}: {:?}", i.warnings);
        assert!(i.scene.animations.is_empty(), "{needle}");
        assert!(matches!(i.scene.elements[0], Element::Rect(_)), "{needle}: the static frame stays");
    }
}

#[test]
fn set_and_motion_survive_write_and_parse() {
    let svg = doc(r##"<rect id="a" width="4" height="4"><animateMotion path="M 0 0 C 10 0 20 20 30 20 L 30 40" rotate="auto" dur="3s" repeatCount="indefinite"/></rect>
        <rect id="b" width="4" height="4" display="none"><set attributeName="display" to="inline" begin="1s" dur="1s"/></rect>"##);
    let i = imp(&svg);
    assert!(i.scene.animations.len() >= 4, "{}", i.scene.animations.len());
    let text = msx_parser::scene_to_msx(&i.scene).expect("written");
    let back = msx_parser::parse_scene(&text).unwrap_or_else(|e| panic!("written source must parse: {e}"));
    assert_eq!(format!("{:?}", back.animations), format!("{:?}", i.scene.animations));
    for t in [0.0, 0.7, 1.5, 2.9] {
        assert_eq!(format!("{:?}", msx_anim::resolve_at_time(&back, t).elements), format!("{:?}", msx_anim::resolve_at_time(&i.scene, t).elements), "frame at {t}");
    }
}

// ── CSS steps() ─────────────────────────────────────────────────────────────

fn stepped(timing: &str, extra: &str) -> Imported {
    imp(&doc(&format!(r##"<style>@keyframes fade {{ from {{ opacity: 0 }} to {{ opacity: 1 }} }} .a {{ animation: fade 2s {timing} {extra} }}</style><rect class="a" width="5" height="5"/>"##)))
}

#[test]
fn steps_hold_a_value_for_each_piece() {
    // steps(4) is jump-end: 0, 0.25, 0.5, 0.75 and 1 at the very end.
    let i = stepped("steps(4)", "forwards");
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    for (t, want) in [(0.1, 0.0), (0.4, 0.0), (0.6, 0.25), (1.1, 0.5), (1.6, 0.75), (1.95, 0.75), (2.5, 1.0)] {
        assert!(close(layer_opacity_at(&i, t), want), "t={t}: {}", layer_opacity_at(&i, t));
    }
}

#[test]
fn steps_can_jump_at_the_start_or_not_at_all_at_the_ends() {
    let start = stepped("steps(4, jump-start)", "forwards");
    for (t, want) in [(0.1, 0.25), (0.6, 0.5), (1.1, 0.75), (1.6, 1.0), (2.5, 1.0)] {
        assert!(close(layer_opacity_at(&start, t), want), "jump-start t={t}: {}", layer_opacity_at(&start, t));
    }
    let none = stepped("steps(5, jump-none)", "forwards");
    for (t, want) in [(0.1, 0.0), (0.5, 0.25), (1.0, 0.5), (1.5, 0.75), (1.9, 1.0)] {
        assert!(close(layer_opacity_at(&none, t), want), "jump-none t={t}: {}", layer_opacity_at(&none, t));
    }
    let both = stepped("steps(3, jump-both)", "forwards");
    for (t, want) in [(0.1, 0.25), (0.8, 0.5), (1.4, 0.75), (1.9, 0.75), (2.5, 1.0)] {
        assert!(close(layer_opacity_at(&both, t), want), "jump-both t={t}: {}", layer_opacity_at(&both, t));
    }
}

#[test]
fn step_start_and_step_end_are_one_step() {
    let end = stepped("step-end", "forwards");
    assert!(close(layer_opacity_at(&end, 1.0), 0.0) && close(layer_opacity_at(&end, 2.5), 1.0));
    let start = stepped("step-start", "forwards");
    assert!(close(layer_opacity_at(&start, 0.5), 1.0));
}

#[test]
fn steps_follow_the_direction_of_the_animation() {
    // Backwards, the animation shows what forward play shows at the mirrored time, so
    // jump-end becomes jump-start of the reversed play: 0.75 at first, then 0.5, 0.25 and 0.
    let rev = stepped("steps(4)", "reverse forwards");
    for (t, want) in [(0.1, 0.75), (0.6, 0.5), (1.1, 0.25), (1.6, 0.0), (2.5, 0.0)] {
        assert!(close(layer_opacity_at(&rev, t), want), "reverse t={t}: {}", layer_opacity_at(&rev, t));
    }
}

#[test]
fn a_steps_easing_on_a_keyframe_applies_to_its_interval_only() {
    let i = imp(&doc(r##"<style>@keyframes k { 0% { opacity: 0; animation-timing-function: steps(2) } 50% { opacity: 1 } 100% { opacity: 0 } } .a { animation: k 4s linear forwards }</style><rect class="a" width="5" height="5"/>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    // First half: two steps, 0 then 0.5. Second half: a plain linear fall from 1 to 0.
    assert!(close(layer_opacity_at(&i, 0.5), 0.0) && close(layer_opacity_at(&i, 1.5), 0.5));
    assert!(close(layer_opacity_at(&i, 3.0), 0.5), "{}", layer_opacity_at(&i, 3.0));
}

#[test]
fn steps_on_a_transform_survive_write_and_parse() {
    let i = imp(&doc(r##"<style>@keyframes slide { to { transform: translate(40px, 0) } } .a { animation: slide 2s steps(4) infinite }</style><rect class="a" width="5" height="5"/>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert!(near(frame_point(&i, 0.1, 0.0, 0.0), (0.0, 0.0)) && near(frame_point(&i, 0.6, 0.0, 0.0), (10.0, 0.0)));
    let text = msx_parser::scene_to_msx(&i.scene).expect("written");
    let back = msx_parser::parse_scene(&text).expect("parsed");
    assert_eq!(format!("{:?}", back.animations), format!("{:?}", i.scene.animations));
}

#[test]
fn imported_gradients_survive_write_and_parse() {
    let i = imp(&doc(
        r##"<defs>
          <linearGradient id="l" gradientUnits="userSpaceOnUse" x1="10" x2="40" spreadMethod="reflect" gradientTransform="skewX(15)">
            <stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient>
          <radialGradient id="r" cx="0.3" cy="0.5" r="0.3" fx="0.9" spreadMethod="repeat" gradientTransform="scale(1.5 1)">
            <stop offset="0" stop-color="#fff"/><stop offset="1" stop-color="#000"/></radialGradient>
        </defs>
        <rect width="50" height="60" fill="url(#l)"/><rect x="50" width="50" height="60" fill="url(#r)"/>"##,
    ));
    let text = msx_parser::scene_to_msx(&i.scene).expect("written");
    assert!(text.contains("units = \"user_space\"") && text.contains("spread = \"reflect\"") && text.contains("spread = \"repeat\""), "{text}");
    let back = msx_parser::parse_scene(&text).unwrap_or_else(|e| panic!("written source must parse: {e}"));
    assert_eq!(format!("{:?}", back.defs), format!("{:?}", i.scene.defs));
}


// ── Style animation: fill, stroke, stroke-width, stroke-dashoffset ───────────

/// The first element of the scene resolved at `t`, as a shape with its style.
fn shape_style_at(i: &Imported, t: f64) -> Style {
    match &msx_anim::resolve_at_time(&i.scene, t).elements[0] {
        Element::Circle(c) => c.style.clone(),
        Element::Rect(r) => r.style.clone(),
        Element::Path(p) => p.style.clone(),
        other => panic!("expected a shape, got {other:?}"),
    }
}

fn circle_id(i: &Imported) -> Option<String> {
    match &i.scene.elements[0] {
        Element::Circle(c) => c.id.clone(),
        other => panic!("expected a circle, got {other:?}"),
    }
}

#[test]
fn a_fill_color_animation_is_four_tracks_on_the_shape() {
    use msx_ast::AnimatedProperty as P;
    let i = imp(&doc(r##"<circle cx="5" cy="5" r="4" fill="#f00"><animate attributeName="fill" values="#f00;#00f;#f00" dur="2s" repeatCount="indefinite"/></circle>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let id = circle_id(&i).expect("the shape carries the id the tracks target");
    // Green and alpha never leave their static values, so they get no track.
    for prop in [P::FillR, P::FillB] {
        let t = track(&i, prop);
        assert_eq!(t.len(), 1, "{prop:?}");
        assert_eq!(t[0].target_id, id);
    }
    assert!(track(&i, P::FillG).is_empty() && track(&i, P::FillA).is_empty());
    assert_eq!(fill(&shape_style_at(&i, 0.0)), Color::rgba(255, 0, 0, 255));
    assert_eq!(fill(&shape_style_at(&i, 1.0)), Color::rgba(0, 0, 255, 255));
    assert_eq!(fill(&shape_style_at(&i, 0.25)), Color::rgba(191, 0, 64, 255));
    assert_eq!(i.scene.loop_mode, msx_ast::LoopMode::Loop);
}

#[test]
fn the_opacity_of_the_paint_stays_in_the_alpha_of_the_animated_color() {
    let i = imp(&doc(r##"<circle cx="5" cy="5" r="4" fill="#f00" fill-opacity=".5"><animate attributeName="fill" from="#f00" to="#00f" dur="1s" fill="freeze"/></circle>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert_eq!(fill(&shape_style_at(&i, 0.0)).a, 128);
    assert_eq!(fill(&shape_style_at(&i, 1.0)), Color::rgba(0, 0, 255, 128));
}

#[test]
fn a_color_animation_can_start_from_the_static_color_and_fades_alpha() {
    // No from: the static color is the start. An rgba end color moves the alpha too.
    let i = imp(&doc(r##"<rect width="5" height="5" fill="#fff"><animate attributeName="fill" to="rgba(0,0,0,0)" dur="2s" fill="freeze"/></rect>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert_eq!(fill(&shape_style_at(&i, 0.0)), Color::rgba(255, 255, 255, 255));
    assert_eq!(fill(&shape_style_at(&i, 2.0)), Color::rgba(0, 0, 0, 0));
}

#[test]
fn current_color_is_a_valid_value_and_a_valid_base() {
    let i = imp(&doc(r##"<circle cx="5" cy="5" r="4" color="#0f0" fill="currentColor"><animate attributeName="fill" from="currentColor" to="#f00" dur="1s" fill="freeze"/></circle>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert_eq!(fill(&shape_style_at(&i, 0.0)), Color::rgba(0, 255, 0, 255));
    assert_eq!(fill(&shape_style_at(&i, 1.0)), Color::rgba(255, 0, 0, 255));
}

#[test]
fn stroke_color_width_and_dash_offset_animate_on_one_shape() {
    use msx_ast::AnimatedProperty as P;
    let i = imp(&doc(r##"<circle cx="20" cy="20" r="10" fill="none" stroke="#000" stroke-width="2" stroke-dasharray="63" stroke-dashoffset="63">
        <animate attributeName="stroke-dashoffset" from="63" to="0" dur="2s" fill="freeze"/>
        <animate attributeName="stroke-width" values="2;6;2" dur="2s" fill="freeze"/>
        <animate attributeName="stroke" from="#000" to="#c80000" dur="2s" fill="freeze"/></circle>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let id = circle_id(&i).unwrap();
    for prop in [P::DashOffset, P::StrokeWidth, P::StrokeR] {
        let t = track(&i, prop);
        assert_eq!(t.len(), 1, "{prop:?}");
        assert_eq!(t[0].target_id, id, "all three animations share the shape");
    }
    let mid = shape_style_at(&i, 1.0);
    assert!(close(mid.stroke_dashoffset.unwrap(), 31.5), "{:?}", mid.stroke_dashoffset);
    assert!(close(mid.stroke_width.unwrap(), 6.0));
    assert_eq!(stroke(&mid), Color::rgba(100, 0, 0, 255));
    assert_eq!(mid.stroke_dasharray, Some(vec![63.0, 63.0]), "what is not animated stays (an odd dash array is made even)");
    assert!(close(shape_style_at(&i, 2.0).stroke_dashoffset.unwrap(), 0.0));
}

#[test]
fn set_and_animate_color_are_read_too() {
    let i = imp(&doc(r##"<rect width="5" height="5" fill="#f00"><set attributeName="fill" to="#00f" begin="1s" dur="1s"/></rect>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert_eq!(fill(&shape_style_at(&i, 0.5)), Color::rgba(255, 0, 0, 255));
    assert_eq!(fill(&shape_style_at(&i, 1.5)), Color::rgba(0, 0, 255, 255));
    let old = imp(&doc(r##"<rect width="5" height="5" fill="#f00"><animateColor attributeName="fill" from="#f00" to="#00f" dur="1s" fill="freeze"/></rect>"##));
    assert!(old.warnings.is_empty(), "{:?}", old.warnings);
    assert_eq!(fill(&shape_style_at(&old, 1.0)), Color::rgba(0, 0, 255, 255));
}

#[test]
fn css_keyframes_of_fill_stroke_width_and_dash_offset_become_style_tracks() {
    let i = imp(&doc(r##"<style>@keyframes k { from { fill: #f00; stroke-width: 1px } 50% { stroke-width: 5px } to { fill: #00f; stroke-width: 1px } } .e { animation: k 2s linear infinite }</style>
        <circle class="e" cx="5" cy="5" r="4" stroke="#000"/>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert_eq!(fill(&shape_style_at(&i, 0.0)), Color::rgba(255, 0, 0, 255));
    assert_eq!(fill(&shape_style_at(&i, 0.5)), Color::rgba(191, 0, 64, 255), "a quarter of the way to blue");
    assert!(close(shape_style_at(&i, 1.0).stroke_width.unwrap(), 5.0));
    assert!(close(shape_style_at(&i, 0.5).stroke_width.unwrap(), 3.0));
    let dash = imp(&doc(r##"<style>@keyframes d { to { stroke-dashoffset: 0px } } .e { animation: d 1s linear forwards }</style>
        <circle class="e" cx="5" cy="5" r="4" fill="none" stroke="#000" stroke-dasharray="25" stroke-dashoffset="25"/>"##));
    assert!(dash.warnings.is_empty(), "{:?}", dash.warnings);
    assert!(close(shape_style_at(&dash, 0.5).stroke_dashoffset.unwrap(), 12.5));
}

#[test]
fn a_css_keyframe_that_is_not_a_color_is_reported_and_the_rest_still_runs() {
    let i = imp(&doc(r##"<style>@keyframes k { from { fill: none; stroke-width: 1px } to { fill: none; stroke-width: 3px } } .e { animation: k 1s linear forwards }</style>
        <circle class="e" cx="5" cy="5" r="4" stroke="#000"/>"##));
    assert!(has_warning(&i, "is not a plain color"), "{:?}", i.warnings);
    assert!(close(shape_style_at(&i, 1.0).stroke_width.unwrap(), 3.0));
    assert_eq!(fill(&shape_style_at(&i, 1.0)), Color::BLACK, "the static fill is drawn");
}

#[test]
fn style_animations_that_cannot_target_a_single_plain_shape_are_reported() {
    let cases = [
        (r##"<g><animate attributeName="fill" from="red" to="blue" dur="1s"/><rect width="5" height="5"/></g>"##, "has no animation channel"),
        (r##"<linearGradient id="g"><stop offset="0" stop-color="#f00"/></linearGradient><rect width="5" height="5" fill="url(#g)"><animate attributeName="fill" from="red" to="blue" dur="1s"/></rect>"##, "paint server"),
        (r##"<rect width="5" height="5" fill="none" stroke="#000"><animate attributeName="fill" from="red" to="blue" dur="1s"/></rect>"##, "no fill"),
        (r##"<rect width="5" height="5"><animate attributeName="stroke" from="red" to="blue" dur="1s"/></rect>"##, "no stroke"),
        (r##"<rect width="5" height="5"><animate attributeName="fill" values="red;none" dur="1s"/></rect>"##, "cannot be read"),
        (r##"<line x1="0" y1="0" x2="5" y2="5" stroke="#000"><animate attributeName="fill" from="red" to="blue" dur="1s"/></line>"##, "a line has no fill"),
        (r##"<rect width="5" height="5" stroke="#000"><animate attributeName="stroke-width" from="-2" to="4" dur="1s"/></rect>"##, "cannot be read"),
    ];
    for (body, needle) in cases {
        let i = imp(&doc(body));
        assert!(has_warning(&i, needle), "no warning for {needle}: {:?}", i.warnings);
        assert!(i.scene.animations.is_empty(), "{needle}: {:?}", i.scene.animations);
    }
}

#[test]
fn a_color_and_an_opacity_animation_of_the_same_paint_are_not_combined() {
    let i = imp(&doc(r##"<circle cx="5" cy="5" r="4" fill="#f00"><animate attributeName="fill" from="#f00" to="#00f" dur="1s" fill="freeze"/>
        <animate attributeName="fill-opacity" values="1;.2;1" dur="1s" repeatCount="indefinite"/></circle>"##));
    assert!(has_warning(&i, "fill color and the fill-opacity together"), "{:?}", i.warnings);
    assert!(track(&i, msx_ast::AnimatedProperty::FillR).is_empty());
    assert!(!track(&i, msx_ast::AnimatedProperty::Opacity).is_empty(), "the fade still runs");
}

#[test]
fn a_shape_that_builds_to_several_elements_is_reported_not_guessed() {
    let i = imp(&doc(r##"<marker id="m" markerWidth="4" markerHeight="4"><circle cx="2" cy="2" r="2"/></marker>
        <path d="M 10 10 L 40 40" stroke="#000" marker-end="url(#m)"><animate attributeName="stroke" from="#000" to="#f00" dur="1s" fill="freeze"/></path>"##));
    assert!(has_warning(&i, "did not build to one shape"), "{:?}", i.warnings);
    assert!(i.scene.animations.is_empty());
}

#[test]
fn style_animation_survives_write_and_parse() {
    let i = imp(&doc(r##"<circle cx="20" cy="20" r="10" fill="#f00" stroke="#000" stroke-width="2" stroke-dasharray="63" stroke-dashoffset="63">
        <animate attributeName="fill" values="#f00;#00f;#f00" dur="2s" repeatCount="indefinite"/>
        <animate attributeName="stroke-dashoffset" from="63" to="0" dur="2s" repeatCount="indefinite"/>
        <animate attributeName="stroke-width" values="2;5;2" dur="2s" repeatCount="indefinite"/></circle>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let text = msx_parser::scene_to_msx(&i.scene).expect("style tracks are writable");
    let back = msx_parser::parse_scene(&text).unwrap_or_else(|e| panic!("written source must parse: {e}"));
    for t in [0.0, 0.4, 1.0, 1.7] {
        let want = format!("{:?}", msx_anim::resolve_at_time(&i.scene, t).elements);
        assert_eq!(format!("{:?}", msx_anim::resolve_at_time(&back, t).elements), want, "source at {t}");
    }
}

// ── Color matrix and per-axis blur ───────────────────────────────────────────

fn color_effect(i: &Imported) -> ([f64; 20], bool) {
    match filter_layer(i).effects.as_slice() {
        [msx_ast::Effect::ColorMatrix { values, linear }] => (*values, *linear),
        other => panic!("expected one color matrix, got {other:?}"),
    }
}

#[test]
fn fe_color_matrix_maps_its_four_types_and_works_in_linear_light_by_default() {
    use crate::color_matrix as cm;
    let cases = [
        (r#"<feColorMatrix type="saturate" values="0.25"/>"#, cm::saturate(0.25)),
        (r#"<feColorMatrix type="hueRotate" values="90"/>"#, cm::hue_rotate(90.0)),
        (r#"<feColorMatrix type="luminanceToAlpha"/>"#, cm::luminance_to_alpha()),
        (r#"<feColorMatrix values="0 1 0 0 0  1 0 0 0 0  0 0 1 0 0  0 0 0 1 0.5"/>"#, [0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.5]),
    ];
    for (primitive, want) in cases {
        let i = filtered(&format!(r#"<filter id="f">{primitive}</filter>"#), SQUARE);
        assert!(i.warnings.is_empty(), "{primitive}: {:?}", i.warnings);
        let (values, linear) = color_effect(&i);
        assert!(linear, "{primitive}");
        for (a, b) in values.iter().zip(want.iter()) {
            assert!((a - b).abs() < 1e-6, "{primitive}: {a} vs {b}");
        }
    }
}

#[test]
fn color_interpolation_filters_picks_the_space_from_the_primitive_the_filter_or_an_ancestor() {
    let on_primitive = filtered(r#"<filter id="f"><feColorMatrix type="saturate" values="0" color-interpolation-filters="sRGB"/></filter>"#, SQUARE);
    assert!(!color_effect(&on_primitive).1);
    let on_filter = filtered(r#"<filter id="f" color-interpolation-filters="sRGB"><feColorMatrix type="saturate" values="0"/></filter>"#, SQUARE);
    assert!(!color_effect(&on_filter).1);
    let overridden = filtered(r#"<filter id="f" color-interpolation-filters="sRGB"><feColorMatrix type="saturate" values="0" color-interpolation-filters="linearRGB"/></filter>"#, SQUARE);
    assert!(color_effect(&overridden).1);
}

#[test]
fn a_color_matrix_that_changes_nothing_adds_no_effect() {
    for primitive in [
        r#"<feColorMatrix/>"#,
        r#"<feColorMatrix type="qwe" values="1 2 3"/>"#,
        r#"<feColorMatrix type="matrix" values="1 0 0"/>"#,
        r#"<feColorMatrix type="saturate"/>"#,
        r#"<feColorMatrix type="hueRotate"/>"#,
        r#"<feColorMatrix type="saturate" values="1"/>"#,
    ] {
        let i = filtered(&format!(r#"<filter id="f">{primitive}</filter>"#), SQUARE);
        assert!(i.warnings.is_empty(), "{primitive}: {:?}", i.warnings);
        assert!(filter_layer(&i).effects.is_empty(), "{primitive}");
    }
}

#[test]
fn a_blur_and_a_color_matrix_chain_in_order() {
    let i = filtered(r#"<filter id="f"><feGaussianBlur stdDeviation="2"/><feColorMatrix type="saturate" values="0"/></filter>"#, SQUARE);
    let effects = filter_layer(&i).effects.clone();
    assert!(matches!(effects.as_slice(), [msx_ast::Effect::Blur { .. }, msx_ast::Effect::ColorMatrix { linear: true, .. }]), "{effects:?}");
}

#[test]
fn css_color_functions_become_color_matrix_effects_in_srgb() {
    use crate::color_matrix as cm;
    let cases = [
        ("grayscale(100%)", cm::grayscale(1.0)),
        ("grayscale(0.5)", cm::grayscale(0.5)),
        ("sepia(1)", cm::sepia(1.0)),
        ("saturate(200%)", cm::saturate(2.0)),
        ("brightness(1.5)", cm::brightness(1.5)),
        ("contrast(50%)", cm::contrast(0.5)),
        ("invert(1)", cm::invert(1.0)),
        ("opacity(25%)", cm::opacity(0.25)),
        ("hue-rotate(90deg)", cm::hue_rotate(90.0)),
        ("hue-rotate(0.25turn)", cm::hue_rotate(90.0)),
        ("hue-rotate(100grad)", cm::hue_rotate(90.0)),
        ("hue-rotate(45)", cm::hue_rotate(45.0)),
    ];
    for (function, want) in cases {
        let i = imp(&doc(&format!(r##"<rect x="20" y="20" width="60" height="60" fill="#010203" style="filter: {function}"/>"##)));
        assert!(i.warnings.is_empty(), "{function}: {:?}", i.warnings);
        let l = filter_layer(&i);
        assert!(l.clip_path.is_none(), "a filter function has no region clip");
        let [msx_ast::Effect::ColorMatrix { values, linear }] = l.effects.as_slice() else { panic!("{function}: {:?}", l.effects) };
        assert!(!linear, "{function} works on sRGB values");
        for (a, b) in values.iter().zip(want.iter()) {
            assert!((a - b).abs() < 1e-6, "{function}: {a} vs {b}");
        }
    }
}

#[test]
fn a_color_function_with_its_neutral_amount_draws_the_element_plain() {
    for function in ["grayscale(0)", "sepia(0%)", "saturate()", "saturate(1)", "brightness()", "contrast(100%)", "invert(0)", "opacity()", "hue-rotate(0deg)", "hue-rotate()"] {
        let i = imp(&doc(&format!(r##"<rect width="10" height="10" style="filter: {function}"/>"##)));
        assert!(matches!(i.scene.elements[0], Element::Rect(_)), "{function}");
        assert!(i.warnings.is_empty(), "{function}: {:?}", i.warnings);
    }
}

#[test]
fn a_list_of_color_functions_is_one_layer_each() {
    let i = imp(&doc(r##"<rect x="20" y="20" width="60" height="60" fill="#010203" style="filter: grayscale(1) blur(2px)"/>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let outer = filter_layer(&i);
    assert!(matches!(outer.effects.as_slice(), [msx_ast::Effect::Blur { .. }]), "the last function is outermost");
    let inner = layer_of(&outer.children[0]);
    assert!(matches!(inner.effects.as_slice(), [msx_ast::Effect::ColorMatrix { .. }]));
}

#[test]
fn a_missing_filter_in_a_list_is_skipped_and_hides_the_element_only_when_nothing_else_is_left() {
    // resvg: the invalid link is skipped, grayscale and opacity still apply.
    let i = imp(&doc(r##"<rect x="20" y="20" width="60" height="60" fill="#010203" filter="grayscale(0.5) url(#missing) opacity(0.5)"/>"##));
    assert!(has_warning(&i, "which does not exist; that entry of the list is skipped"), "{:?}", i.warnings);
    assert!(!i.scene.elements.is_empty(), "the element is drawn");
    let outer = filter_layer(&i);
    let inner = layer_of(&outer.children[0]);
    assert!(matches!(outer.effects.as_slice(), [msx_ast::Effect::ColorMatrix { .. }]));
    assert!(matches!(inner.effects.as_slice(), [msx_ast::Effect::ColorMatrix { .. }]));
    // Alone, or with nothing that works next to it, the link hides the element.
    for value in ["url(#missing)", "url(#missing) url(#also-missing)"] {
        let i = imp(&doc(&format!(r##"<rect width="10" height="10" fill="#010203" filter="{value}"/>"##)));
        assert!(i.scene.elements.is_empty(), "{value}");
        assert!(has_warning(&i, "which does not exist; the element is not drawn"), "{value}: {:?}", i.warnings);
    }
}

#[test]
fn imported_matrices_carry_no_float_noise() {
    let i = filtered(r#"<filter id="f"><feColorMatrix type="hueRotate" values="90"/></filter>"#, SQUARE);
    let (values, _) = color_effect(&i);
    for v in values {
        assert_eq!((v * 1e6).round() / 1e6, v, "{v} has more than six decimals");
    }
}

// ── Filter graph ─────────────────────────────────────────────────────────────

fn graph_of(i: &Imported) -> msx_ast::FilterGraph {
    match filter_layer(i).effects.as_slice() {
        [msx_ast::Effect::Graph(g)] => g.clone(),
        other => panic!("expected one filter graph, got {other:?}"),
    }
}

/// The nodes of the graph of the filter `body` (the inside of a `<filter id="f">`) on `SQUARE`.
fn nodes_of(body: &str) -> Vec<msx_ast::FilterNode> {
    let i = filtered(&format!(r#"<filter id="f">{body}</filter>"#), SQUARE);
    assert!(i.warnings.is_empty(), "{body}: {:?}", i.warnings);
    graph_of(&i).nodes
}

/// The filter region of the default filter on `SQUARE`: the box grown by a tenth on every side.
fn square_region() -> msx_ast::FilterRegion {
    msx_ast::FilterRegion { x: 14.0, y: 14.0, width: 72.0, height: 72.0 }
}

fn morphology_of(attrs: &str) -> (bool, f64, f64) {
    let nodes = nodes_of(&format!("<feMorphology {attrs}/>"));
    let msx_ast::FilterOp::Morphology { dilate, rx, ry, .. } = nodes[0].op else { panic!("{:?}", nodes[0].op) };
    assert_eq!(nodes[0].region, Some(square_region()), "{attrs}");
    (dilate, rx, ry)
}

#[test]
fn a_morphology_reads_its_operator_and_one_or_two_radii() {
    assert_eq!(morphology_of(r#"operator="dilate" radius="3 5""#), (true, 3.0, 5.0));
    assert_eq!(morphology_of(r#"radius="4""#), (false, 4.0, 4.0));
    assert_eq!(morphology_of(r#"radius="0.5""#), (false, 0.5, 0.5));
    assert_eq!(morphology_of(r#"operator="open" radius="2""#), (false, 2.0, 2.0), "an unknown operator is erode");
}

#[test]
fn a_radius_that_cannot_be_used_is_a_radius_of_one_like_resvg() {
    for attrs in ["", r#"radius="""#, r#"radius="0""#, r#"radius="-5""#, r#"radius="10 20 30""#, r#"radius="qwe""#] {
        assert_eq!(morphology_of(attrs), (false, 1.0, 1.0), "{attrs}");
    }
    assert_eq!(morphology_of(r#"radius="10 0""#), (false, 10.0, 1.0));
    assert_eq!(morphology_of(r#"radius="0 10""#), (false, 1.0, 10.0));
}

#[test]
fn a_morphology_radius_follows_primitive_units() {
    let i = filtered(r#"<filter id="f" primitiveUnits="objectBoundingBox"><feMorphology radius="0.1 0.5"/></filter>"#, SQUARE);
    let msx_ast::FilterOp::Morphology { rx, ry, .. } = graph_of(&i).nodes[0].op else { panic!() };
    assert!((rx - 6.0).abs() < 1e-9 && (ry - 30.0).abs() < 1e-9, "{rx} {ry}");
}

#[test]
fn a_tile_reads_the_region_of_the_node_it_follows() {
    let nodes = nodes_of(r#"<feFlood flood-color="red" x="20" y="22" width="10" height="12"/><feOffset dx="5" dy="5"/><feTile/>"#);
    assert_eq!(nodes.len(), 3);
    let flood_region = msx_ast::FilterRegion { x: 20.0, y: 22.0, width: 10.0, height: 12.0 };
    assert_eq!(nodes[0].region, Some(flood_region));
    // An offset without a region of its own has the region of its input.
    assert_eq!(nodes[1].region, Some(flood_region));
    assert!(matches!(nodes[2].op, msx_ast::FilterOp::Tile { input: msx_ast::FilterInput::Node(1) }));
    assert_eq!(nodes[2].region, None);
}

#[test]
fn an_offset_keeps_its_own_region_and_one_after_a_plain_node_has_none() {
    let own = nodes_of(r#"<feFlood x="20" y="22" width="10" height="12"/><feOffset dx="5" x="30" y="30" width="5" height="5"/>"#);
    assert_eq!(own[1].region, Some(msx_ast::FilterRegion { x: 30.0, y: 30.0, width: 5.0, height: 5.0 }));
    let plain = nodes_of(r#"<feFlood/><feOffset dx="5"/>"#);
    assert_eq!(plain[1].region, None);
    let from_source = nodes_of(r#"<feOffset dx="5" in="SourceGraphic"/><feFlood/>"#);
    assert_eq!(from_source[0].region, None);
}

fn convolve_of(attrs: &str) -> Option<msx_ast::FilterOp> {
    let nodes = nodes_of(&format!("<feConvolveMatrix {attrs}/>"));
    match &nodes[0].op {
        msx_ast::FilterOp::ConvolveMatrix { .. } => {
            assert_eq!(nodes[0].region, Some(square_region()), "{attrs}");
            Some(nodes[0].op.clone())
        }
        msx_ast::FilterOp::Offset { input: msx_ast::FilterInput::SourceGraphic, dx, dy } if (*dx, *dy) == (0.0, 0.0) => None,
        other => panic!("{attrs}: {other:?}"),
    }
}

#[test]
fn a_convolve_matrix_takes_the_defaults_of_the_specification() {
    let Some(msx_ast::FilterOp::ConvolveMatrix { columns, rows, kernel, divisor, bias, target_x, target_y, edge, preserve_alpha, .. }) =
        convolve_of(r#"kernelMatrix="1 2 3 4 5 6 7 8 9""#)
    else {
        panic!("not a convolve matrix")
    };
    assert_eq!((columns, rows, kernel.len()), (3, 3, 9));
    assert_eq!((divisor, bias, target_x, target_y, edge, preserve_alpha), (45.0, 0.0, 1, 1, msx_ast::ConvolveEdge::Duplicate, false));
    // A kernel that sums to zero divides by one.
    let Some(msx_ast::FilterOp::ConvolveMatrix { divisor, .. }) = convolve_of(r#"order="3 1" kernelMatrix="1 -2 1""#) else { panic!() };
    assert_eq!(divisor, 1.0);
}

#[test]
fn a_convolve_matrix_reads_order_target_edge_bias_and_alpha() {
    let Some(msx_ast::FilterOp::ConvolveMatrix { columns, rows, divisor, bias, target_x, target_y, edge, preserve_alpha, .. }) =
        convolve_of(r#"order="4 2" kernelMatrix="1 1 1 1 1 1 1 1" divisor="2" bias="0.25" targetX="0" targetY="1" edgeMode="wrap" preserveAlpha="true""#)
    else {
        panic!("not a convolve matrix")
    };
    assert_eq!((columns, rows, divisor, bias, target_x, target_y, edge, preserve_alpha), (4, 2, 2.0, 0.25, 0, 1, msx_ast::ConvolveEdge::Wrap, true));
    let Some(msx_ast::FilterOp::ConvolveMatrix { edge, .. }) = convolve_of(r#"order="1" kernelMatrix="1" edgeMode="none""#) else { panic!() };
    assert_eq!(edge, msx_ast::ConvolveEdge::None);
    let Some(msx_ast::FilterOp::ConvolveMatrix { columns, rows, .. }) = convolve_of(r#"order="2" kernelMatrix="1 1 1 1""#) else { panic!() };
    assert_eq!((columns, rows), (2, 2));
}

#[test]
fn a_convolve_matrix_that_cannot_work_is_skipped_like_resvg() {
    let kernel = r#"kernelMatrix="0.1 0.1 0.1 0.1 0.1 0.1 0.1 0.1 0.1""#;
    for attrs in [
        r#"order="0" kernelMatrix="0.1 0.1""#.to_string(),
        r#"order="-2" kernelMatrix="0.1 0.1 0.1 0.1""#.to_string(),
        r#"order="4 -2" kernelMatrix="0.1 0.1 0.1 0.1""#.to_string(),
        r#"order="3.5" kernelMatrix="0.1 0.1 0.1""#.to_string(),
        r#"order="1 2 3" kernelMatrix="0.1""#.to_string(),
        r#"order="40" kernelMatrix="1""#.to_string(),
        String::new(),
        r#"kernelMatrix="""#.to_string(),
        r#"kernelMatrix="0.1 0.1""#.to_string(),
        r#"kernelMatrix="0.1 0.1 0.1 0.1 0.1 0.1 0.1 0.1 0.1 0.1""#.to_string(),
    ] {
        assert!(convolve_of(&attrs).is_none(), "{attrs}");
    }
    for attrs in [format!(r#"{kernel} targetX="0""#), format!(r#"{kernel} targetX="2" targetY="2""#)] {
        assert!(convolve_of(&attrs).is_some(), "{attrs}");
    }
}

#[test]
fn a_divisor_of_zero_and_a_target_outside_the_kernel_fall_back_to_the_defaults() {
    let kernel = r#"kernelMatrix="1 1 1 1 1 1 1 1 1""#;
    let parts = |attrs: &str| match convolve_of(&format!("{kernel} {attrs}")) {
        Some(msx_ast::FilterOp::ConvolveMatrix { divisor, target_x, target_y, .. }) => (divisor, target_x, target_y),
        other => panic!("{attrs}: {other:?}"),
    };
    assert_eq!(parts(r#"divisor="0""#), (9.0, 1, 1));
    assert_eq!(parts(r#"targetX="-1""#), (9.0, 1, 1));
    assert_eq!(parts(r#"targetX="3" targetY="3""#), (9.0, 1, 1));
    assert_eq!(parts(r#"targetX="2" targetY="0" divisor="3""#), (3.0, 2, 0));
}

#[test]
fn a_primitive_region_is_cut_to_the_filter_region_and_an_empty_one_is_transparent() {
    // The filter region of SQUARE is 14 to 86.
    let nodes = nodes_of(r#"<feFlood x="0" y="10" width="30" height="20"/>"#);
    assert_eq!(nodes[0].region, Some(msx_ast::FilterRegion { x: 14.0, y: 14.0, width: 16.0, height: 16.0 }));
    let outside = nodes_of(r#"<feFlood flood-color="red" x="0" y="0" width="10" height="10"/><feOffset dx="5"/><feTile/>"#);
    assert!(matches!(outside[0].op, msx_ast::FilterOp::Flood { color } if color.a == 0), "{:?}", outside[0].op);
    assert_eq!((outside[0].region, outside[1].region), (None, None));
}

#[test]
fn the_new_primitives_survive_import_write_and_parse() {
    let i = filtered(
        r#"<filter id="f"><feFlood x="20" y="20" width="8" height="8"/><feTile/><feMorphology operator="dilate" radius="2"/><feConvolveMatrix order="3" kernelMatrix="0 1 0 1 1 1 0 1 0" edgeMode="none"/></filter>"#,
        SQUARE,
    );
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let src = msx_parser::scene_to_msx(&i.scene).expect("written");
    let back = msx_parser::parse_scene(&src).expect("parsed");
    let inner = |e: &Element| match e {
        Element::Layer(outer) => match &outer.children[0] {
            Element::Layer(l) => l.clone(),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    let msx_ast::Effect::Graph(before) = &filter_layer(&i).effects[0] else { panic!() };
    let msx_ast::Effect::Graph(after) = &inner(&back.elements[0]).effects[0] else { panic!("{src}") };
    assert_eq!(before.nodes.len(), 4);
    assert_eq!(before, after);
}

#[test]
fn a_filter_that_a_chain_can_say_stays_a_chain() {
    let i = filtered(r#"<filter id="f"><feGaussianBlur stdDeviation="2"/><feColorMatrix type="saturate" values="0"/></filter>"#, SQUARE);
    assert!(matches!(filter_layer(&i).effects.as_slice(), [msx_ast::Effect::Blur { .. }, msx_ast::Effect::ColorMatrix { .. }]));
}

#[test]
fn flood_composite_and_merge_with_named_results_become_a_graph() {
    use msx_ast::{CompositeOp, FilterInput as In, FilterOp};
    let i = filtered(
        r#"<filter id="f"><feFlood flood-color="lime" flood-opacity="0.5" result="tint"/>
            <feComposite in="tint" in2="SourceAlpha" operator="in" result="shape"/>
            <feMerge><feMergeNode in="shape"/><feMergeNode in="SourceGraphic"/></feMerge></filter>"#,
        SQUARE,
    );
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let g = graph_of(&i);
    assert_eq!(g.nodes.len(), 3);
    assert!(matches!(g.nodes[0].op, FilterOp::Flood { color } if color == msx_ast::Color::rgba(0, 255, 0, 128)), "{:?}", g.nodes[0].op);
    assert_eq!(g.nodes[1].op, FilterOp::Composite { a: In::Node(0), b: In::SourceAlpha, op: CompositeOp::In });
    assert_eq!(g.nodes[2].op, FilterOp::Merge { inputs: vec![In::Node(1), In::SourceGraphic] });
    assert!(g.nodes.iter().all(|n| n.region.is_none() && n.linear), "linearRGB is the default");
}

#[test]
fn inputs_that_name_nothing_fall_back_the_way_resvg_does() {
    use msx_ast::{FilterInput as In, FilterOp};
    let i = filtered(
        r#"<filter id="f"><feFlood flood-color="red"/><feOffset in="nope" dx="1"/><feOffset in="BackgroundImage" dx="2"/><feOffset in="FillPaint" dx="3"/><feOffset dx="4"/></filter>"#,
        SQUARE,
    );
    let g = graph_of(&i);
    let reads = |n: usize| match &g.nodes[n].op {
        FilterOp::Offset { input, .. } => *input,
        other => panic!("{other:?}"),
    };
    assert_eq!(reads(1), In::Node(0), "an unknown result is the previous one");
    assert_eq!(reads(2), In::SourceGraphic, "BackgroundImage reads the source graphic");
    assert_eq!(reads(3), In::SourceGraphic);
    assert_eq!(reads(4), In::Node(3), "no `in` is the previous result");
}

#[test]
fn a_later_primitive_can_reuse_a_result_name_and_reads_the_latest() {
    use msx_ast::{FilterInput as In, FilterOp};
    let i = filtered(
        r#"<filter id="f"><feFlood flood-color="red" result="a"/><feFlood flood-color="blue" result="a"/><feOffset in="a" dx="1"/></filter>"#,
        SQUARE,
    );
    assert!(matches!(graph_of(&i).nodes[2].op, FilterOp::Offset { input: In::Node(1), .. }));
}

#[test]
fn primitive_regions_default_to_the_filter_region_and_follow_the_units() {
    // User space: a value that is not given is the filter region's (the box plus 10 percent each side).
    let i = filtered(r#"<filter id="f"><feFlood flood-color="red" x="30" width="20"/></filter>"#, r##"<rect x="20" y="20" width="60" height="60" fill="#010203" filter="url(#f)"/>"##);
    let r = graph_of(&i).nodes[0].region.unwrap();
    assert!(close(r.x, 30.0) && close(r.width, 20.0), "{r:?}");
    assert!(close(r.y, 14.0) && close(r.height, 72.0), "the filter region is 14 to 86: {r:?}");
    // Object units: x and y are fractions of the box from its corner, width and height fractions of its size.
    let i = filtered(
        r#"<filter id="f" primitiveUnits="objectBoundingBox"><feFlood flood-color="red" x="0.25" width="0.5"/></filter>"#,
        r##"<rect x="20" y="20" width="60" height="60" fill="#010203" filter="url(#f)"/>"##,
    );
    let r = graph_of(&i).nodes[0].region.unwrap();
    assert!(close(r.x, 35.0) && close(r.width, 30.0), "{r:?}");
    assert!(close(r.y, 14.0) && close(r.height, 72.0), "{r:?}");
    // No attribute, no region.
    let i = filtered(r#"<filter id="f"><feFlood flood-color="red"/></filter>"#, SQUARE);
    assert!(graph_of(&i).nodes[0].region.is_none());
    // An area of nothing is not a filter MSX can draw.
    let i = filtered(r#"<filter id="f"><feFlood flood-color="red" width="0"/></filter>"#, SQUARE);
    assert!(has_warning(&i, "region without area"), "{:?}", i.warnings);
    assert!(matches!(i.scene.elements[0], Element::Rect(_)));
}

#[test]
fn a_filter_on_an_empty_group_draws_when_its_region_does_not_need_a_box() {
    let i = imp(&doc(r#"<filter id="f" filterUnits="userSpaceOnUse" x="20" y="20" width="60" height="60"><feFlood flood-color="red"/></filter><g filter="url(#f)"/>"#));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let l = filter_layer(&i);
    assert!(l.children.is_empty() && matches!(l.effects.as_slice(), [msx_ast::Effect::Graph(_)]));
    // With a region in box units there is no box, and the element is not drawn.
    let none = imp(&doc(r#"<filter id="f"><feFlood flood-color="red"/></filter><g filter="url(#f)"/>"#));
    assert!(none.scene.elements.is_empty());
    assert!(has_warning(&none, "without area"), "{:?}", none.warnings);
}

#[test]
fn fe_blend_reads_the_blend_modes_and_treats_unknown_ones_as_normal() {
    use msx_ast::{BlendMode, FilterOp};
    for (mode, want) in [("multiply", BlendMode::Multiply), ("screen", BlendMode::Screen), ("darken", BlendMode::Darken), ("color-dodge", BlendMode::ColorDodge), ("luminosity", BlendMode::Luminosity), ("plus-lighter", BlendMode::Normal), ("qwe", BlendMode::Normal)] {
        let i = filtered(&format!(r#"<filter id="f"><feFlood flood-color="red" result="a"/><feBlend in="SourceGraphic" in2="a" mode="{mode}"/></filter>"#), SQUARE);
        assert!(matches!(&graph_of(&i).nodes[1].op, FilterOp::Blend { mode: m, .. } if *m == want), "{mode}");
    }
}

#[test]
fn fe_composite_operators_and_constants() {
    use msx_ast::{CompositeOp, FilterOp};
    for (attrs, want) in [
        ("", CompositeOp::Over),
        (r#"operator="qwe""#, CompositeOp::Over),
        (r#"operator="atop""#, CompositeOp::Atop),
        (r#"operator="xor""#, CompositeOp::Xor),
        (r#"operator="out""#, CompositeOp::Out),
        (r#"operator="arithmetic" k2="0.5" k4="-1""#, CompositeOp::Arithmetic { k1: 0.0, k2: 0.5, k3: 0.0, k4: -1.0 }),
    ] {
        let i = filtered(&format!(r#"<filter id="f"><feFlood flood-color="red" result="a"/><feComposite in="SourceGraphic" in2="a" {attrs}/></filter>"#), SQUARE);
        assert!(matches!(&graph_of(&i).nodes[1].op, FilterOp::Composite { op, .. } if *op == want), "{attrs}");
    }
}

#[test]
fn fe_component_transfer_reads_each_channel_and_the_last_function_wins() {
    use msx_ast::{FilterOp, TransferFn};
    let i = filtered(
        r#"<filter id="f"><feComponentTransfer>
            <feFuncR type="table" tableValues="0 0.5 1"/>
            <feFuncG type="discrete" tableValues="0,1"/>
            <feFuncB type="linear" slope="2" intercept="-0.5"/>
            <feFuncA type="gamma" amplitude="2" exponent="3" offset="0.1"/>
            <feFuncA type="linear" slope="0.5"/>
        </feComponentTransfer></filter>"#,
        SQUARE,
    );
    let FilterOp::ComponentTransfer { funcs, .. } = &graph_of(&i).nodes[0].op else { panic!() };
    assert_eq!(funcs[0], TransferFn::Table(vec![0.0, 0.5, 1.0]));
    assert_eq!(funcs[1], TransferFn::Discrete(vec![0.0, 1.0]));
    assert_eq!(funcs[2], TransferFn::Linear { slope: 2.0, intercept: -0.5 });
    assert_eq!(funcs[3], TransferFn::Linear { slope: 0.5, intercept: 0.0 }, "the last feFuncA replaces the first");
    // No values, a token that is not a number and an unknown type leave the channel as it is.
    let none = filtered(
        r#"<filter id="f"><feComponentTransfer><feFuncR type="table"/><feFuncG type="table" tableValues="1px"/><feFuncB type="qwe"/><feFuncA type="discrete" tableValues=""/></feComponentTransfer></filter>"#,
        SQUARE,
    );
    let FilterOp::ComponentTransfer { funcs, .. } = &graph_of(&none).nodes[0].op else { panic!() };
    assert!(funcs.iter().all(|f| *f == TransferFn::Identity), "{funcs:?}");
}

#[test]
fn flood_color_and_opacity_read_inherit_from_the_filter_and_the_current_color() {
    use msx_ast::FilterOp;
    let flood = |i: &Imported| match graph_of(i).nodes[0].op {
        FilterOp::Flood { color } => color,
        ref other => panic!("{other:?}"),
    };
    let inherit = filtered(r#"<filter id="f" flood-color="green" flood-opacity="0.5"><feFlood flood-color="inherit" flood-opacity="inherit"/></filter>"#, SQUARE);
    assert_eq!(flood(&inherit), msx_ast::Color::rgba(0, 128, 0, 128));
    // `currentColor` is the `color` of the primitive, which it inherits from the filter and
    // not from the element that is filtered.
    let current = imp(&doc(r##"<filter id="f" color="#0000ff"><feFlood flood-color="currentColor"/></filter><rect width="10" height="10" color="#ff0000" filter="url(#f)"/>"##));
    assert_eq!(flood(&current), msx_ast::Color::rgba(0, 0, 255, 255));
    let alpha = filtered(r#"<filter id="f"><feFlood flood-color="rgba(255,0,0,0.5)" flood-opacity="0.5"/></filter>"#, SQUARE);
    assert_eq!(flood(&alpha).a, 64, "the color alpha and the flood opacity multiply");
}

#[test]
fn a_filter_graph_picks_the_color_space_of_each_primitive() {
    let i = filtered(
        r#"<filter id="f"><feFlood flood-color="red" result="a" color-interpolation-filters="sRGB"/><feComposite in="a" in2="SourceAlpha" operator="in"/></filter>"#,
        SQUARE,
    );
    let g = graph_of(&i);
    assert!(!g.nodes[0].linear && g.nodes[1].linear);
}

#[test]
fn a_drop_shadow_next_to_a_flood_is_part_of_the_graph() {
    use msx_ast::FilterOp;
    let i = filtered(
        r#"<filter id="f"><feDropShadow dx="3" dy="4" stdDeviation="2" flood-color="blue"/><feFlood flood-color="red" result="r"/></filter>"#,
        SQUARE,
    );
    let g = graph_of(&i);
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert!(g.nodes.iter().any(|n| matches!(n.op, FilterOp::Offset { dx, dy, .. } if dx == 3.0 && dy == 4.0)));
    assert!(g.nodes.iter().any(|n| matches!(n.op, FilterOp::Merge { .. })));
    assert!(g.validate().is_ok());
}

#[test]
fn a_graph_survives_write_and_parse() {
    let i = filtered(
        r#"<filter id="f"><feFlood flood-color="lime" result="tint" x="30" y="30" width="30" height="30"/>
            <feComposite in="tint" in2="SourceGraphic" operator="arithmetic" k2="0.5" k3="0.5"/>
            <feComponentTransfer><feFuncR type="table" tableValues="1 0"/></feComponentTransfer></filter>"#,
        SQUARE,
    );
    let text = msx_parser::scene_to_msx(&i.scene).expect("a filter graph is writable");
    let back = msx_parser::parse_scene(&text).unwrap_or_else(|e| panic!("written source must parse: {e}\n{text}"));
    let want = graph_of(&i);
    let reread = Imported { scene: back, warnings: Vec::new() };
    assert_eq!(filter_layer(&reread).effects, vec![msx_ast::Effect::Graph(want)]);
}

// ── Geometry channels in the importer ────────────────────────────────────────

fn resolved_rect(i: &Imported, t: f64) -> msx_ast::Rect {
    fn find(e: &Element) -> Option<msx_ast::Rect> {
        match e {
            Element::Rect(r) => Some(r.clone()),
            Element::Group(g) => g.children.iter().find_map(find),
            Element::Layer(l) => l.children.iter().find_map(find),
            _ => None,
        }
    }
    msx_anim::resolve_at_time(&i.scene, t).elements.iter().find_map(find).expect("a rect in the frame")
}

#[test]
fn rect_height_width_and_corner_radius_animate_as_channels() {
    use msx_ast::AnimatedProperty as P;
    let i = imp(&doc(r##"<rect x="2" y="3" width="10" height="20" fill="#00f">
        <animate attributeName="height" values="20;4;20" dur="2s" repeatCount="indefinite"/>
        <animate attributeName="width" from="10" to="30" dur="2s" fill="freeze"/>
        <animate attributeName="rx" from="0" to="5" dur="2s" fill="freeze"/></rect>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    for p in [P::Height, P::Width, P::Rx] {
        assert_eq!(track(&i, p).len(), 1, "{p:?}");
    }
    let mid = resolved_rect(&i, 1.0);
    assert!(close(mid.height, 4.0) && close(mid.width, 20.0), "{mid:?}");
    assert_eq!((mid.x, mid.y), (2.0, 3.0));
    assert!(close(mid.rx.unwrap(), 2.5), "{:?}", mid.rx);
}

#[test]
fn a_rect_with_no_size_is_built_when_its_size_is_animated() {
    let i = imp(&doc(r##"<rect x="2" y="3" fill="#00f"><animate attributeName="height" from="0" to="8" dur="1s" fill="freeze"/><animate attributeName="width" from="0" to="6" dur="1s" fill="freeze"/></rect>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let end = resolved_rect(&i, 1.0);
    assert!(close(end.width, 6.0) && close(end.height, 8.0));
    // Without an animation a rect with no size draws nothing, as before.
    let plain = imp(&doc(r##"<rect x="2" y="3" fill="#00f"/>"##));
    assert!(plain.scene.elements.is_empty());
}

#[test]
fn the_audio_bars_pattern_height_and_y_together() {
    // The usual bar: the top edge moves and the height changes, so both stay in step.
    let i = imp(&doc(r##"<rect x="2" y="10" width="4" height="0" fill="#00f">
        <animate attributeName="height" values="0;10;0" dur="1s" repeatCount="indefinite"/>
        <animate attributeName="y" values="10;0;10" dur="1s" repeatCount="indefinite"/></rect>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert!(close(resolved_rect(&i, 0.5).height, 10.0));
    // The rect is at y = 10 and the wrapper moves it by -10 at the middle of the cycle, so its top edge is at 0.
    assert!(close(shape_point(&i, 0.5, 2.0, 10.0).1, 0.0), "{:?}", shape_point(&i, 0.5, 2.0, 10.0));
}

#[test]
fn ellipse_radii_and_line_ends_animate_as_channels() {
    let e = imp(&doc(r##"<ellipse cx="10" cy="10" rx="2" ry="3" fill="#00f"><animate attributeName="rx" from="2" to="6" dur="1s" fill="freeze"/></ellipse>"##));
    assert!(e.warnings.is_empty(), "{:?}", e.warnings);
    let end = msx_anim::resolve_at_time(&e.scene, 1.0);
    let Element::Ellipse(el) = &end.elements[0] else { panic!("an ellipse, got {:?}", end.elements[0]) };
    assert!(close(el.rx, 6.0) && close(el.ry, 3.0));

    let l = imp(&doc(r##"<line x1="0" y1="0" x2="10" y2="0" stroke="#000"><animate attributeName="x2" from="10" to="20" dur="1s" fill="freeze"/><animate attributeName="y1" from="0" to="5" dur="1s" fill="freeze"/></line>"##));
    assert!(l.warnings.is_empty(), "{:?}", l.warnings);
    let Element::Line(ln) = &msx_anim::resolve_at_time(&l.scene, 1.0).elements[0] else { panic!("a line") };
    assert!(close(ln.x2, 20.0) && close(ln.y1, 5.0) && (ln.x1, ln.y2) == (0.0, 0.0));
}

#[test]
fn geometry_animations_on_the_wrong_element_or_with_bad_values_are_reported() {
    for (body, needle) in [
        (r##"<circle cx="5" cy="5" r="3"><animate attributeName="width" from="1" to="9" dur="1s"/></circle>"##, "width on <circle>"),
        (r##"<rect width="5" height="5"><animate attributeName="r" from="1" to="9" dur="1s"/></rect>"##, "r on <rect>"),
        (r##"<g><animate attributeName="height" from="1" to="9" dur="1s"/><rect width="5" height="5"/></g>"##, "height on <g>"),
        (r##"<rect width="5" height="5"><animate attributeName="width" from="-4" to="9" dur="1s"/></rect>"##, "cannot be read"),
        (r##"<path d="M0 0L5 5" stroke="#000"><animate attributeName="x1" from="1" to="9" dur="1s"/></path>"##, "x1 on <path>"),
    ] {
        let i = imp(&doc(body));
        assert!(has_warning(&i, needle), "no warning for {needle}: {:?}", i.warnings);
        assert!(i.scene.animations.is_empty(), "{needle}: {:?}", i.scene.animations);
    }
}

#[test]
fn a_dash_array_animation_is_two_channels_and_a_single_number_is_both() {
    use msx_ast::AnimatedProperty as P;
    let i = imp(&doc(r##"<circle cx="10" cy="10" r="8" fill="none" stroke="#000" stroke-width="2" stroke-dasharray="0 50">
        <animate attributeName="stroke-dasharray" values="0 50;40 10;0 50" dur="2s" repeatCount="indefinite"/></circle>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert_eq!(track(&i, P::DashArray0).len(), 1);
    assert!(!track(&i, P::DashArray1).is_empty(), "the gap changes too");
    let mid = msx_anim::resolve_at_time(&i.scene, 1.0);
    let Element::Circle(c) = &mid.elements[0] else { panic!("a circle") };
    assert_eq!(c.style.stroke_dasharray, Some(vec![40.0, 10.0]));
    // One number is the dash and the gap.
    let single = imp(&doc(r##"<circle cx="10" cy="10" r="8" fill="none" stroke="#000"><animate attributeName="stroke-dasharray" from="2" to="6" dur="1s" fill="freeze"/></circle>"##));
    assert!(single.warnings.is_empty(), "{:?}", single.warnings);
    let Element::Circle(c) = &msx_anim::resolve_at_time(&single.scene, 1.0).elements[0] else { panic!("a circle") };
    assert_eq!(c.style.stroke_dasharray, Some(vec![6.0, 6.0]));
    // Three or more entries have no channel.
    let long = imp(&doc(r##"<circle cx="10" cy="10" r="8" fill="none" stroke="#000"><animate attributeName="stroke-dasharray" values="1 2 3;4 5 6" dur="1s"/></circle>"##));
    assert!(has_warning(&long, "cannot be read"), "{:?}", long.warnings);
}

#[test]
fn geometry_animation_survives_write_and_parse() {
    let i = imp(&doc(r##"<rect x="2" y="3" width="10" height="20" rx="1" fill="#00f">
        <animate attributeName="height" values="20;4;20" dur="2s" repeatCount="indefinite"/>
        <animate attributeName="rx" from="1" to="5" dur="2s" repeatCount="indefinite"/></rect>
        <circle cx="30" cy="10" r="0" fill="#f00"><animate attributeName="r" values="0;8;0" dur="2s" repeatCount="indefinite"/></circle>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let text = msx_parser::scene_to_msx(&i.scene).expect("geometry tracks are writable");
    let back = msx_parser::parse_scene(&text).unwrap_or_else(|e| panic!("written source must parse: {e}"));
    for t in [0.0, 0.5, 1.0, 1.5] {
        assert_eq!(format!("{:?}", msx_anim::resolve_at_time(&back, t).elements), format!("{:?}", msx_anim::resolve_at_time(&i.scene, t).elements), "t={t}");
    }
}

// ── Syncbase begin and replaced transforms ───────────────────────────────────

/// Three dots that start 0.2 s after each other, 0.6 s long each, and the first one starts again
/// 0.25 s after the last ends. Each dot grows its radius.
const THREE_DOTS: &str = r##"
<circle cx="4" cy="12" r="0" fill="#00f"><animate id="a" begin="0;c.end+0.25s" attributeName="r" dur="0.6s" values="0;3" fill="freeze"/></circle>
<circle cx="12" cy="12" r="0" fill="#00f"><animate id="b" begin="a.begin+0.2s" attributeName="r" dur="0.6s" values="0;3" fill="freeze"/></circle>
<circle cx="20" cy="12" r="0" fill="#00f"><animate id="c" begin="b.begin+0.2s" attributeName="r" dur="0.6s" values="0;3" fill="freeze"/></circle>"##;

fn radii_at(i: &Imported, t: f64) -> Vec<f64> {
    msx_anim::resolve_at_time(&i.scene, t)
        .elements
        .iter()
        .filter_map(|e| match e {
            Element::Circle(c) => Some(c.r),
            Element::Group(g) => g.children.iter().find_map(|c| if let Element::Circle(c) = c { Some(c.r) } else { None }),
            _ => None,
        })
        .collect()
}

#[test]
fn animations_that_start_each_other_in_a_ring_repeat_with_the_period_of_the_ring() {
    let i = imp(&doc(THREE_DOTS));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    // The ring is 1.25 s: c starts at 0.4, ends at 1.0, and a starts again at 1.25.
    assert!(close(i.scene.duration, 1.25), "{}", i.scene.duration);
    let at = |t: f64| radii_at(&i, t);
    // Dot a grows from 0 at 0 and is full (frozen) by 0.6; b starts at 0.2; c at 0.4.
    assert!(at(0.3)[0] > 0.0 && at(0.3)[0] < 3.0, "a is growing: {:?}", at(0.3));
    assert!(close(at(0.3)[2], 3.0), "c has not started this round and holds the end of the last one: {:?}", at(0.3));
    assert!(close(at(0.4)[2], 0.0) && at(0.6)[2] > 0.0 && at(0.6)[2] < 3.0, "c starts at 0.4: {:?} {:?}", at(0.4), at(0.6));
    assert!(close(at(0.8)[0], 3.0) && at(0.8)[1] > 0.0, "{:?}", at(0.8));
    assert!(close(at(1.1)[2], 3.0), "c is full after 1.0: {:?}", at(1.1));
    // The loop closes: the frame at t and at t + the period are the same.
    for t in [0.1, 0.45, 0.9] {
        for (x, y) in at(t).iter().zip(at(t + 1.25).iter()) {
            assert!(close(*x, *y), "t={t}");
        }
    }
}

#[test]
fn a_begin_that_adds_an_offset_to_another_animation_is_that_time_plus_the_offset() {
    let i = imp(&doc(r##"<circle cx="4" cy="4" r="0" fill="#00f"><animate id="a" begin="0.5s" attributeName="r" dur="1s" values="0;4" fill="freeze"/></circle>
        <circle cx="12" cy="4" r="0" fill="#00f"><animate begin="a.begin+1s" attributeName="r" dur="1s" values="0;4" fill="freeze"/></circle>
        <circle cx="20" cy="4" r="0" fill="#00f"><animate begin="a.end-0.25s" attributeName="r" dur="1s" values="0;4" fill="freeze"/></circle>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let at = |t: f64| radii_at(&i, t);
    assert!(close(at(1.0)[0], 2.0), "a: halfway at 1.0: {:?}", at(1.0));
    assert!(close(at(1.5)[1], 0.0) && close(at(2.0)[1], 2.0), "b starts at 1.5: {:?} {:?}", at(1.5), at(2.0));
    assert!(close(at(1.25)[2], 0.0) && close(at(1.75)[2], 2.0), "c starts at 1.25: {:?} {:?}", at(1.25), at(1.75));
}

#[test]
fn a_begin_that_waits_for_an_event_or_for_nothing_is_still_reported() {
    for (begin, needle) in [
        ("click", "waits for an event"),
        ("a.click", "waits for an event"),
        ("ghost.end", "never starts"),
    ] {
        let i = imp(&doc(&format!(r##"<circle cx="4" cy="4" r="0" fill="#00f"><animate id="a" begin="{begin}" attributeName="r" dur="1s" values="0;4"/></circle>"##)));
        assert!(has_warning(&i, needle), "{begin}: {:?}", i.warnings);
        assert!(i.scene.animations.is_empty(), "{begin}");
    }
    // Two animations that wait for each other and nothing else never start.
    let ring = imp(&doc(r##"<circle cx="4" cy="4" r="0" fill="#00f"><animate id="a" begin="b.end" attributeName="r" dur="1s" values="0;4"/><animate id="b" begin="a.end" attributeName="r" dur="1s" values="0;4"/></circle>"##));
    assert!(has_warning(&ring, "never starts"), "{:?}", ring.warnings);
}

#[test]
fn a_list_of_plain_times_still_takes_the_earliest() {
    let i = imp(&doc(r##"<circle cx="4" cy="4" r="0" fill="#00f"><animate begin="2s;1s" attributeName="r" dur="1s" values="0;4" fill="freeze"/></circle>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert!(close(radii_at(&i, 1.5)[0], 2.0) && close(radii_at(&i, 0.9)[0], 0.0));
}

#[test]
fn an_animate_transform_that_replaces_the_transform_drops_the_static_one_when_it_runs_all_the_time() {
    // The static scale(0) would make the shape vanish. The animation replaces it.
    let i = imp(&doc(r##"<rect width="10" height="10" fill="#00f" transform="translate(50 50) scale(0)"><animateTransform attributeName="transform" type="translate" values="0 0;20 0" dur="1s" repeatCount="indefinite"/></rect>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    assert!(near(shape_point(&i, 0.5, 0.0, 0.0), (10.0, 0.0)), "{:?}", shape_point(&i, 0.5, 0.0, 0.0));
    // With additive="sum" the static transform stays.
    let sum = imp(&doc(r##"<rect width="10" height="10" fill="#00f" transform="translate(50 50)"><animateTransform attributeName="transform" type="translate" additive="sum" values="0 0;20 0" dur="1s" repeatCount="indefinite"/></rect>"##));
    assert!(sum.warnings.is_empty(), "{:?}", sum.warnings);
    assert!(near(shape_point(&sum, 0.5, 0.0, 0.0), (60.0, 50.0)), "{:?}", shape_point(&sum, 0.5, 0.0, 0.0));
    // An animation that does not run all the time cannot replace it, and the old note stays.
    let partial = imp(&doc(r##"<rect width="10" height="10" fill="#00f" transform="translate(50 50)"><animateTransform attributeName="transform" type="translate" values="0 0;20 0" begin="1s" dur="1s"/></rect>"##));
    assert!(has_warning(&partial, "replaces the transform attribute"), "{:?}", partial.warnings);
}

#[test]
fn a_step_written_as_a_dur_of_one_millisecond_is_taken() {
    let i = imp(&doc(r##"<circle cx="4" cy="4" r="3" fill="#00f"><animate attributeName="cx" dur="0.001s" values="20;4" fill="freeze"/></circle>"##));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    // The circle moves from 20 to 4 and stays there.
    assert!(near(shape_point(&i, 0.0, 4.0, 4.0), (20.0, 4.0)), "{:?}", shape_point(&i, 0.0, 4.0, 4.0));
    assert!(near(shape_point(&i, i.scene.duration, 4.0, 4.0), (4.0, 4.0)), "{:?}", shape_point(&i, i.scene.duration, 4.0, 4.0));
}

fn turbulence_of(attrs: &str) -> (bool, f64, f64, u8, i32, bool) {
    let nodes = nodes_of(&format!("<feTurbulence {attrs}/>"));
    assert_eq!(nodes[0].region, Some(square_region()), "{attrs}: the noise tiles over the filter region");
    let msx_ast::FilterOp::Turbulence { fractal, base_x, base_y, octaves, seed, stitch, origin } = nodes[0].op else { panic!("{:?}", nodes[0].op) };
    assert_eq!(origin, (0.0, 0.0), "{attrs}: the origin is set by the renderer");
    (fractal, base_x, base_y, octaves, seed, stitch)
}

#[test]
fn a_turbulence_reads_its_attributes_like_resvg() {
    assert_eq!(turbulence_of(""), (false, 0.0, 0.0, 1, 0, false), "every default");
    assert_eq!(turbulence_of(r#"baseFrequency="0.05" type="fractalNoise""#), (true, 0.05, 0.05, 1, 0, false), "one number is both axes");
    assert_eq!(turbulence_of(r#"baseFrequency="0.05 0.01" numOctaves="5" seed="20" stitchTiles="stitch""#), (false, 0.05, 0.01, 5, 20, true));
    assert_eq!(turbulence_of(r#"baseFrequency="0.05 0""#), (false, 0.05, 0.0, 1, 0, false), "a zero frequency on one axis stays");
    // A negative frequency makes the attribute invalid, so both are 0. So does a malformed list.
    assert_eq!(turbulence_of(r#"baseFrequency="-0.05""#).1, 0.0);
    assert_eq!(turbulence_of(r#"baseFrequency="0.05 -0.01""#).1, 0.0);
    assert_eq!(turbulence_of(r#"baseFrequency="0.05 0.01 0.02""#).1, 0.0);
    assert_eq!(turbulence_of(r#"baseFrequency="x""#).1, 0.0);
    // The octaves are rounded, a negative count is 1, and the count is held to a byte.
    for (raw, want) in [("0", 0), ("2.6", 3), ("2.4", 2), ("-1", 1), ("-0.4", 0), ("1000", 255), ("many", 1)] {
        assert_eq!(turbulence_of(&format!(r#"numOctaves="{raw}""#)).3, want, "numOctaves={raw}");
    }
    // The seed is cut toward zero.
    for (raw, want) in [("1.5", 1), ("-20", -20), ("-1.9", -1), ("99999999999", i32::MAX), ("x", 0)] {
        assert_eq!(turbulence_of(&format!(r#"seed="{raw}""#)).4, want, "seed={raw}");
    }
    // Only fractalNoise and stitch are the other values.
    assert!(!turbulence_of(r#"type="invalid""#).0 && !turbulence_of(r#"stitchTiles="noStitch""#).5);
}

#[test]
fn a_turbulence_keeps_its_own_region_and_is_clipped_to_the_filter_region() {
    let nodes = nodes_of(r#"<feTurbulence baseFrequency="0.1" x="20" y="20" width="30" height="30"/>"#);
    assert_eq!(nodes[0].region, Some(msx_ast::FilterRegion { x: 20.0, y: 20.0, width: 30.0, height: 30.0 }));
}

#[test]
fn a_displacement_map_reads_two_inputs_a_scale_and_two_channels() {
    use msx_ast::{ColorChannel as C, FilterInput as In, FilterOp};
    let nodes = nodes_of(r#"<feFlood result="m"/><feDisplacementMap in="SourceGraphic" in2="m" scale="12" xChannelSelector="R" yChannelSelector="G"/>"#);
    assert!(
        matches!(nodes[1].op, FilterOp::DisplacementMap { input: In::SourceGraphic, map: In::Node(0), scale_x, scale_y, x: C::R, y: C::G } if scale_x == 12.0 && scale_y == 12.0),
        "{:?}",
        nodes[1].op
    );
    // No scale is 0, no or an unknown selector is A, and a missing input is the node before.
    let nodes = nodes_of(r#"<feFlood result="m"/><feDisplacementMap in2="m" xChannelSelector="X" yChannelSelector="b"/>"#);
    assert!(matches!(nodes[1].op, FilterOp::DisplacementMap { input: In::Node(0), map: In::Node(0), scale_x, x: C::A, y: C::A, .. } if scale_x == 0.0), "{:?}", nodes[1].op);
    let nodes = nodes_of(r#"<feFlood result="m"/><feDisplacementMap in2="m" scale="-8" xChannelSelector="B" yChannelSelector="R"/>"#);
    assert!(matches!(nodes[1].op, FilterOp::DisplacementMap { scale_x, x: C::B, y: C::R, .. } if scale_x == -8.0), "{:?}", nodes[1].op);
}

#[test]
fn a_displacement_scale_in_box_units_uses_the_mean_of_the_box_sides() {
    let i = filtered(
        r#"<filter id="f" primitiveUnits="objectBoundingBox"><feFlood result="m"/><feDisplacementMap in2="m" scale="0.1"/></filter>"#,
        r##"<rect x="20" y="20" width="60" height="30" fill="#010203" filter="url(#f)"/>"##,
    );
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let nodes = graph_of(&i).nodes;
    assert!(matches!(nodes[1].op, msx_ast::FilterOp::DisplacementMap { scale_x, scale_y, .. } if (scale_x - 4.5).abs() < 1e-9 && (scale_y - 4.5).abs() < 1e-9), "{:?}", nodes[1].op);
}

#[test]
fn noise_and_displacement_survive_import_write_and_parse() {
    let i = filtered(
        r#"<filter id="f"><feTurbulence baseFrequency="0.02 0.04" numOctaves="2" seed="-3" type="fractalNoise" stitchTiles="stitch" result="n"/><feDisplacementMap in="SourceGraphic" in2="n" scale="8" xChannelSelector="R" yChannelSelector="G"/></filter>"#,
        SQUARE,
    );
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let src = msx_parser::scene_to_msx(&i.scene).expect("written");
    let back = msx_parser::parse_scene(&src).expect("parsed");
    let inner = |e: &Element| match e {
        Element::Layer(outer) => match &outer.children[0] {
            Element::Layer(l) => l.clone(),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    let msx_ast::Effect::Graph(before) = &filter_layer(&i).effects[0] else { panic!() };
    let msx_ast::Effect::Graph(after) = &inner(&back.elements[0]).effects[0] else { panic!("{src}") };
    assert_eq!(before.nodes.len(), 2);
    assert_eq!(before, after);
}

fn lit_op(body: &str) -> msx_ast::FilterOp {
    let nodes = nodes_of(body);
    assert_eq!(nodes[0].region, Some(square_region()), "{body}: lighting works over the filter region");
    nodes[0].op.clone()
}

#[test]
fn a_diffuse_lighting_reads_its_attributes_and_the_first_light() {
    use msx_ast::{FilterOp, LightSource as L, Reflection as R};
    let op = lit_op(r##"<feDiffuseLighting surfaceScale="2" diffuseConstant="0.5" lighting-color="#102030"><feDistantLight azimuth="45" elevation="30"/><fePointLight x="1"/></feDiffuseLighting>"##);
    let FilterOp::Lighting { reflection, surface_scale, light, color, scale, origin, input } = op else { panic!("{op:?}") };
    assert_eq!((reflection, surface_scale, light), (R::Diffuse { constant: 0.5 }, 2.0, L::Distant { azimuth: 45.0, elevation: 30.0 }), "the first light wins");
    assert_eq!(color, msx_ast::Color::rgb(16, 32, 48));
    assert_eq!((scale, origin, input), ((1.0, 1.0), (0.0, 0.0), msx_ast::FilterInput::SourceGraphic));
    // Every default: constants and scale 1, white light, a light at the origin.
    let FilterOp::Lighting { reflection, surface_scale, light, color, .. } = lit_op("<feDiffuseLighting><fePointLight/></feDiffuseLighting>") else { panic!() };
    assert_eq!((reflection, surface_scale, light, color), (R::Diffuse { constant: 1.0 }, 1.0, L::Point { x: 0.0, y: 0.0, z: 0.0 }, msx_ast::Color::WHITE));
}

#[test]
fn a_specular_lighting_and_a_spot_light_read_theirs() {
    use msx_ast::{FilterOp, LightSource as L, Reflection as R};
    let op = lit_op(r#"<feSpecularLighting specularConstant="2" specularExponent="12"><feSpotLight x="1" y="2" z="3" pointsAtX="4" pointsAtY="5" pointsAtZ="6" specularExponent="7" limitingConeAngle="25"/></feSpecularLighting>"#);
    let FilterOp::Lighting { reflection, light, .. } = op else { panic!() };
    assert_eq!(reflection, R::Specular { constant: 2.0, exponent: 12.0 });
    assert_eq!(light, L::Spot { x: 1.0, y: 2.0, z: 3.0, at_x: 4.0, at_y: 5.0, at_z: 6.0, focus: 7.0, cone: Some(25.0) });
    let FilterOp::Lighting { reflection, light, .. } = lit_op("<feSpecularLighting><feSpotLight/></feSpecularLighting>") else { panic!() };
    assert_eq!(reflection, R::Specular { constant: 1.0, exponent: 1.0 });
    assert_eq!(light, L::Spot { x: 0.0, y: 0.0, z: 0.0, at_x: 0.0, at_y: 0.0, at_z: 0.0, focus: 1.0, cone: None });
}

#[test]
fn lighting_without_a_light_source_is_transparent_black() {
    let nodes = nodes_of("<feDiffuseLighting/><feSpecularLighting><title/></feSpecularLighting>");
    for n in &nodes {
        assert_eq!(n.op, msx_ast::FilterOp::Flood { color: msx_ast::Color::rgba(0, 0, 0, 0) });
    }
}

#[test]
fn the_lighting_color_follows_the_color_rules_of_flood_color() {
    use msx_ast::FilterOp;
    let color_of = |body: &str| match lit_op(body) {
        FilterOp::Lighting { color, .. } => color,
        other => panic!("{other:?}"),
    };
    let light = "<fePointLight/>";
    assert_eq!(color_of(&format!(r#"<feDiffuseLighting style="lighting-color: red">{light}</feDiffuseLighting>"#)), msx_ast::Color::rgb(255, 0, 0));
    assert_eq!(color_of(&format!(r#"<feDiffuseLighting lighting-color="nonsense">{light}</feDiffuseLighting>"#)), msx_ast::Color::WHITE, "a color that does not parse is white");
    assert_eq!(color_of(&format!(r#"<feDiffuseLighting color="blue" lighting-color="currentColor">{light}</feDiffuseLighting>"#)), msx_ast::Color::rgb(0, 0, 255));
    assert_eq!(color_of(&format!(r#"<feDiffuseLighting lighting-color="rgba(0,255,0,0.2)">{light}</feDiffuseLighting>"#)).a, 255, "the alpha of the color is not used");
}

#[test]
fn lighting_survives_import_write_and_parse() {
    let i = filtered(
        r##"<filter id="f"><feSpecularLighting in="SourceAlpha" surfaceScale="3" specularConstant="1.5" specularExponent="20" lighting-color="#ffcc00" result="s"><feSpotLight x="10" y="20" z="30" pointsAtX="40" pointsAtY="50" pointsAtZ="0" specularExponent="2" limitingConeAngle="30"/></feSpecularLighting><feDiffuseLighting in="s" diffuseConstant="0.8"><feDistantLight azimuth="225" elevation="40"/></feDiffuseLighting></filter>"##,
        SQUARE,
    );
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let src = msx_parser::scene_to_msx(&i.scene).expect("written");
    let back = msx_parser::parse_scene(&src).expect("parsed");
    let inner = |e: &Element| match e {
        Element::Layer(outer) => match &outer.children[0] {
            Element::Layer(l) => l.clone(),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    let msx_ast::Effect::Graph(before) = &filter_layer(&i).effects[0] else { panic!() };
    let msx_ast::Effect::Graph(after) = &inner(&back.elements[0]).effects[0] else { panic!("{src}") };
    assert_eq!(before.nodes.len(), 2);
    assert_eq!(before, after);
}

#[test]
fn a_filter_with_its_own_region_cuts_the_source_to_it_first() {
    use msx_ast::Element;
    let i = filtered(r#"<filter id="f" x="0.2" y="0.2" width="0.5" height="0.5"><feGaussianBlur stdDeviation="2"/></filter>"#, SQUARE);
    let l = filter_layer(&i);
    assert!(l.clip_path.is_some(), "the result is cut to the region");
    let Element::Layer(inner) = &l.children[0] else { panic!("{:?}", l.children[0]) };
    assert!(inner.clip_path.is_some() && inner.effects.is_empty(), "and so is the source, before the effects run");
    // A region left at its default holds the content, so it costs no layer.
    let i = filtered(r#"<filter id="f"><feGaussianBlur stdDeviation="2"/></filter>"#, SQUARE);
    assert!(matches!(filter_layer(&i).children[0], Element::Rect(_)));
}

fn rotation(t: &Text) -> Option<f64> {
    match &t.transform {
        Some(Transform::Rotate { angle, .. }) => Some(*angle),
        _ => None,
    }
}

#[test]
fn a_rotate_list_turns_each_character_about_its_own_origin() {
    let i = imp(&doc(r#"<text x="10" y="50" font-size="20" rotate="30 60">ABC</text>"#));
    assert!(i.warnings.is_empty(), "{:?}", i.warnings);
    let t = texts(&i);
    // The last angle of a short list carries on to the characters left.
    assert_eq!(t.iter().map(|t| t.content.as_str()).collect::<Vec<_>>(), ["A", "B", "C"]);
    assert_eq!(t.iter().map(|t| rotation(t)).collect::<Vec<_>>(), [Some(30.0), Some(60.0), Some(60.0)]);
    match &t[1].transform {
        Some(Transform::Rotate { cx, cy, .. }) => assert_eq!((*cx, *cy), (Some(t[1].x), Some(t[1].y))),
        other => panic!("expected a rotation, got {other:?}"),
    }
    assert!(t[0].x < t[1].x && t[1].x < t[2].x);
}

#[test]
fn a_rotate_on_a_span_reaches_only_its_characters_and_an_unusable_one_is_ignored() {
    let i = imp(&doc(r#"<text x="10" y="50" font-size="20">A<tspan rotate="45">BC</tspan>D</text>"#));
    let t = texts(&i);
    assert_eq!(t.iter().map(|t| t.content.as_str()).collect::<Vec<_>>(), ["A", "B", "C", "D"]);
    assert_eq!(t.iter().map(|t| rotation(t)).collect::<Vec<_>>(), [None, Some(45.0), Some(45.0), None]);
    let bad = imp(&doc(r#"<text x="10" y="50" font-size="20" rotate="5mm">Text</text>"#));
    let t = texts(&bad);
    assert_eq!(t.len(), 1);
    assert_eq!(rotation(t[0]), None);
}

#[test]
fn an_x_list_puts_each_character_at_its_own_position() {
    let i = imp(&doc(r#"<text y="50" x="10 40 70" font-size="20">ABCD</text>"#));
    let t = texts(&i);
    // The values run out after the third character, which the last one carries on.
    assert_eq!(t.iter().map(|t| (t.content.as_str(), t.x)).collect::<Vec<_>>()[..2], [("A", 10.0), ("B", 40.0)]);
    assert_eq!(t[2].x, 70.0);
    assert_eq!(t[2].content, "CD");
}

#[test]
fn a_dy_list_moves_the_baseline_from_that_character_on() {
    let i = imp(&doc(r#"<text x="10" y="50" dy="0 5 5" font-size="20">ABC</text>"#));
    let t = texts(&i);
    assert_eq!(t.iter().map(|t| t.y).collect::<Vec<_>>(), [50.0, 55.0, 60.0]);
    assert!(t[0].x < t[1].x && t[1].x < t[2].x);
}

#[test]
fn neighbouring_characters_keep_their_pair_kerning() {
    let plain = width("AV", 40.0, false);
    let i = imp(&doc(r#"<text x="10" y="50" dy="0 3" font-size="40">AV</text>"#));
    let t = texts(&i);
    let a_alone = width("A", 40.0, false);
    assert!(plain < a_alone + width("V", 40.0, false) - 0.5, "the test pair must kern");
    assert!((t[1].x - (10.0 + plain - width("V", 40.0, false))).abs() < 1e-9, "{} vs {}", t[1].x, 10.0 + plain - width("V", 40.0, false));
}

#[test]
fn a_negative_dx_moves_the_left_edge_of_the_text_back_to_the_start() {
    let i = imp(&doc(r#"<text x="100" y="60" dx="0 -60" font-size="32">ABC</text>"#));
    let t = texts(&i);
    // B starts before A, so the text shifts right until B sits at x.
    assert_eq!(t[1].content, "BC");
    assert!((t[1].x - 100.0).abs() < 1e-9, "{}", t[1].x);
    assert!(t[0].x > 100.0);
}

#[test]
fn white_space_is_collapsed_across_spans_before_characters_are_counted() {
    let i = imp(&doc("<text y=\"5\" x=\"10 20 30\" font-size=\"10\">\n  A <tspan>B</tspan> C\n</text>"));
    let t = texts(&i);
    // "A B C": A at 10, the space at 20 (nothing to draw), B at 30 and the rest follows B.
    assert_eq!(t.iter().map(|t| (t.content.as_str(), t.x)).collect::<Vec<_>>(), [("A", 10.0), ("B C", 30.0)]);
}

#[test]
fn a_text_length_spreads_the_extra_space_over_the_gaps_between_characters() {
    let i = imp(&doc(r#"<text x="10" y="50" font-size="20" textLength="100">ABC</text>"#));
    let t = texts(&i);
    assert_eq!(t.len(), 1);
    let want = (100.0 - width("ABC", 20.0, false)) / 2.0;
    let got = t[0].style.letter_spacing.expect("letter spacing");
    assert!((got - want).abs() < 1e-9, "{got} vs {want}");
}

#[test]
fn a_text_length_replaces_the_letter_spacing_of_the_span() {
    let i = imp(&doc(r#"<text x="10" y="50" font-size="20" letter-spacing="9" textLength="100">AB</text>"#));
    let want = 100.0 - width("AB", 20.0, false);
    let got = texts(&i)[0].style.letter_spacing.expect("letter spacing");
    assert!((got - want).abs() < 1e-9, "{got} vs {want}");
}

#[test]
fn spacing_and_glyphs_scales_the_glyphs_about_the_start_of_the_text() {
    let i = imp(&doc(r#"<text x="10" y="50" font-size="20" textLength="100" lengthAdjust="spacingAndGlyphs">AB</text>"#));
    let t = texts(&i);
    assert_eq!(t[0].style.letter_spacing, None);
    let factor = 100.0 / width("AB", 20.0, false);
    match &t[0].transform {
        Some(Transform::Multiple(v)) => {
            assert_eq!(v.len(), 3);
            assert!(matches!(v[0], Transform::Translate { x, .. } if x == 10.0));
            assert!(matches!(v[1], Transform::Scale { x, y } if (x - factor).abs() < 1e-9 && y == 1.0));
            assert!(matches!(v[2], Transform::Translate { x, .. } if x == -10.0));
        }
        other => panic!("expected a chain, got {other:?}"),
    }
}

#[test]
fn a_negative_text_length_and_one_on_a_group_are_ignored() {
    let i = imp(&doc(r#"<text x="10" y="50" font-size="20" textLength="-5">AB</text><g textLength="100"><text x="10" y="80" font-size="20">AB</text></g>"#));
    for t in texts(&i) {
        assert_eq!(t.style.letter_spacing, None);
        assert!(t.transform.is_none());
    }
}

#[test]
fn a_single_character_has_no_gap_to_spread_and_spans_with_their_own_length_stay_apart() {
    let one = imp(&doc(r#"<text x="10" y="50" font-size="20" textLength="100">A</text>"#));
    assert_eq!(texts(&one)[0].style.letter_spacing, None);
    let two = imp(&doc(r#"<text x="10" y="50" font-size="20"><tspan textLength="60">AB</tspan><tspan textLength="90">CD</tspan></text>"#));
    let t = texts(&two);
    assert_eq!(t.len(), 2);
    let a = t[0].style.letter_spacing.expect("first");
    let b = t[1].style.letter_spacing.expect("second");
    assert!((a - (60.0 - width("AB", 20.0, false))).abs() < 1e-9);
    assert!((b - (90.0 - width("CD", 20.0, false))).abs() < 1e-9);
}
