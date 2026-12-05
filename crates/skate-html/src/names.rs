//! How HTML spells a name: lowercase, except SVG's and MathML's
//! mixed-case names, which a template writes as those specs do. A
//! browser reads any case and adjusts these by the HTML standard's
//! tables, which are the lists here; a template has one spelling for
//! each name, as XML would.

/// SVG's elements whose names aren't lowercase, from the HTML
/// standard's table for adjusting them.
const SVG_ELEMENTS: [&str; 37] = [
    "altGlyph",
    "altGlyphDef",
    "altGlyphItem",
    "animateColor",
    "animateMotion",
    "animateTransform",
    "clipPath",
    "feBlend",
    "feColorMatrix",
    "feComponentTransfer",
    "feComposite",
    "feConvolveMatrix",
    "feDiffuseLighting",
    "feDisplacementMap",
    "feDistantLight",
    "feDropShadow",
    "feFlood",
    "feFuncA",
    "feFuncB",
    "feFuncG",
    "feFuncR",
    "feGaussianBlur",
    "feImage",
    "feMerge",
    "feMergeNode",
    "feMorphology",
    "feOffset",
    "fePointLight",
    "feSpecularLighting",
    "feSpotLight",
    "feTile",
    "feTurbulence",
    "foreignObject",
    "glyphRef",
    "linearGradient",
    "radialGradient",
    "textPath",
];

/// SVG's attributes whose names aren't lowercase, from the HTML
/// standard's table for adjusting them.
const SVG_ATTRIBUTES: [&str; 58] = [
    "attributeName",
    "attributeType",
    "baseFrequency",
    "baseProfile",
    "calcMode",
    "clipPathUnits",
    "diffuseConstant",
    "edgeMode",
    "filterUnits",
    "glyphRef",
    "gradientTransform",
    "gradientUnits",
    "kernelMatrix",
    "kernelUnitLength",
    "keyPoints",
    "keySplines",
    "keyTimes",
    "lengthAdjust",
    "limitingConeAngle",
    "markerHeight",
    "markerUnits",
    "markerWidth",
    "maskContentUnits",
    "maskUnits",
    "numOctaves",
    "pathLength",
    "patternContentUnits",
    "patternTransform",
    "patternUnits",
    "pointsAtX",
    "pointsAtY",
    "pointsAtZ",
    "preserveAlpha",
    "preserveAspectRatio",
    "primitiveUnits",
    "refX",
    "refY",
    "repeatCount",
    "repeatDur",
    "requiredExtensions",
    "requiredFeatures",
    "specularConstant",
    "specularExponent",
    "spreadMethod",
    "startOffset",
    "stdDeviation",
    "stitchTiles",
    "surfaceScale",
    "systemLanguage",
    "tableValues",
    "targetX",
    "targetY",
    "textLength",
    "viewBox",
    "viewTarget",
    "xChannelSelector",
    "yChannelSelector",
    "zoomAndPan",
];

/// MathML's one attribute whose name isn't lowercase.
const MATHML_ATTRIBUTES: [&str; 1] = ["definitionURL"];

/// Where a name is: which spec's spelling holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Namespace {
    Html,
    Svg,
    MathMl,
}

impl Namespace {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Namespace::Html => "HTML",
            Namespace::Svg => "SVG",
            Namespace::MathMl => "MathML",
        }
    }
}

/// How an element called `lower` (lowercase) is written in `namespace`.
pub(crate) fn spell_element(lower: &str, namespace: Namespace) -> String {
    match namespace {
        Namespace::Svg => find_spelling(&SVG_ELEMENTS, lower),
        Namespace::Html | Namespace::MathMl => None,
    }
    .unwrap_or(lower)
    .to_string()
}

/// How an attribute called `lower` (lowercase) is written on an element
/// in `namespace`.
pub(crate) fn spell_attribute(lower: &str, namespace: Namespace) -> String {
    match namespace {
        Namespace::Svg => find_spelling(&SVG_ATTRIBUTES, lower),
        Namespace::MathMl => find_spelling(&MATHML_ATTRIBUTES, lower),
        Namespace::Html => None,
    }
    .unwrap_or(lower)
    .to_string()
}

/// The namespace that spells `lower` (an element when `element`) in mixed
/// case, for a note when it's written so outside it: `clipPath` in HTML.
pub(crate) fn find_mixed_case_home(
    lower: &str,
    element: bool,
) -> Option<(Namespace, &'static str)> {
    if element {
        return find_spelling(&SVG_ELEMENTS, lower).map(|name| (Namespace::Svg, name));
    }
    find_spelling(&SVG_ATTRIBUTES, lower)
        .map(|name| (Namespace::Svg, name))
        .or_else(|| find_spelling(&MATHML_ATTRIBUTES, lower).map(|name| (Namespace::MathMl, name)))
}

fn find_spelling(names: &[&'static str], lower: &str) -> Option<&'static str> {
    names
        .iter()
        .find(|name| name.eq_ignore_ascii_case(lower))
        .copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use html5ever::tendril::TendrilSink;
    use html5ever::{ParseOpts, QualName, local_name, namespace_url, ns, parse_fragment};
    use markup5ever_rcdom::{Handle, NodeData, RcDom};

    /// The names and attributes of the elements a browser builds from
    /// `html`, in order.
    fn read(html: &str) -> Vec<(String, Vec<String>)> {
        fn walk(node: &Handle, out: &mut Vec<(String, Vec<String>)>) {
            if let NodeData::Element { name, attrs, .. } = &node.data {
                let attrs = attrs
                    .borrow()
                    .iter()
                    .map(|a| a.name.local.to_string())
                    .collect();
                out.push((name.local.to_string(), attrs));
            }
            for child in node.children.borrow().iter() {
                walk(child, out);
            }
        }
        let context = QualName::new(None, ns!(html), local_name!("body"));
        let dom =
            parse_fragment(RcDom::default(), ParseOpts::default(), context, Vec::new()).one(html);
        let mut out = Vec::new();
        walk(&dom.document, &mut out);
        out
    }

    /// Each mixed-case spelling is the one a browser gives the lowercase
    /// name in its namespace, and only there.
    #[test]
    fn spellings_are_the_browsers() {
        for proper in SVG_ELEMENTS {
            let lower = proper.to_ascii_lowercase();
            let found = read(&format!(
                "<svg><{lower}></{lower}></svg><{lower}></{lower}>"
            ));
            assert_eq!(found[2].0, proper, "in SVG");
            assert_eq!(found[3].0, lower, "in HTML");
            assert_eq!(spell_element(&lower, Namespace::Svg), proper);
            assert_eq!(spell_element(&lower, Namespace::Html), lower);
        }
        for proper in SVG_ATTRIBUTES {
            let lower = proper.to_ascii_lowercase();
            let found = read(&format!("<svg {lower}=\"1\"></svg><p {lower}=\"1\"></p>"));
            assert_eq!(found[1].1, [proper], "in SVG");
            assert_eq!(found[2].1, [lower.as_str()], "in HTML");
            assert_eq!(spell_attribute(&lower, Namespace::Svg), proper);
            assert_eq!(spell_attribute(&lower, Namespace::MathMl), lower);
        }
        let found = read("<math definitionurl=\"1\"></math>");
        assert_eq!(found[1].1, ["definitionURL"]);
        assert_eq!(
            spell_attribute("definitionurl", Namespace::MathMl),
            "definitionURL"
        );
        assert_eq!(
            spell_attribute("definitionurl", Namespace::Svg),
            "definitionurl"
        );
        // A name with no mixed-case spelling stays lowercase everywhere.
        let found = read("<svg><rect strokewidth=\"1\"></rect></svg>");
        assert_eq!(
            found[2],
            ("rect".to_string(), vec!["strokewidth".to_string()])
        );
    }
}
