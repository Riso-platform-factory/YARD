//! Preserve the application's XML verbatim outside product-owned fields.

use std::ops::Range;

use yard_build_config::BuildConfig;

use super::xml_escape;

pub(super) fn render_metainfo(product: &BuildConfig) -> Result<Option<String>, String> {
    let Some(path) = &product.linux.metainfo else {
        return Ok(None);
    };
    let invalid = || {
        "`release.linux.metainfo` must be a desktop-application component with an id matching the product identifier".to_owned()
    };
    let source = std::fs::read_to_string(path).map_err(|_| invalid())?;
    let doc = roxmltree::Document::parse(&source).map_err(|_| invalid())?;
    let root = doc.root_element();
    if !root.has_tag_name("component") || root.attribute("type") != Some("desktop-application") {
        return Err(invalid());
    }
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut additions = String::new();
    for (tag, value) in [
        ("id", product.identifier.as_str()),
        ("name", product.name.as_str()),
        ("launchable", &format!("{}.desktop", product.identifier)),
    ] {
        let nodes: Vec<_> = root
            .children()
            .filter(|node| {
                node.has_tag_name(tag)
                    && (tag != "name"
                        || node
                            .attribute(("http://www.w3.org/XML/1998/namespace", "lang"))
                            .is_none())
                    && (tag != "launchable" || node.attribute("type") == Some("desktop-id"))
            })
            .collect();
        if nodes.len() > 1
            || (tag == "id" && nodes.first().is_some_and(|node| node.text() != Some(value)))
        {
            return Err(invalid());
        }
        let attributes = if tag == "launchable" {
            " type=\"desktop-id\""
        } else {
            ""
        };
        let element = format!("<{tag}{attributes}>{}</{tag}>", xml_escape(value));
        if let Some(node) = nodes.first() {
            if node.children().any(|child| child.is_element()) {
                return Err(invalid());
            }
            replace_content(&source, *node, &xml_escape(value), &mut edits);
        } else {
            additions.push_str(&format!("\n  {element}"));
        }
    }
    let releases: Vec<_> = root
        .children()
        .filter(|node| node.has_tag_name("releases"))
        .collect();
    if releases.len() > 1 {
        return Err(invalid());
    }
    let version = xml_escape(&product.version)
        .replace('"', "&quot;")
        .replace('\'', "&apos;");
    if let Some(releases) = releases.first() {
        if let Some(release) = releases
            .children()
            .find(|node| node.has_tag_name("release"))
        {
            if let Some(attribute) = release
                .attributes()
                .find(|attribute| attribute.name() == "version")
            {
                edits.push((attribute.range_value(), version));
            } else {
                let at = release.range().start + "<release".len();
                edits.push((at..at, format!(" version=\"{version}\"")));
            }
        } else {
            insert_child(
                &source,
                *releases,
                &format!("\n    <release version=\"{version}\"/>\n  "),
                &mut edits,
            );
        }
    } else {
        additions.push_str(&format!(
            "\n  <releases><release version=\"{version}\"/></releases>"
        ));
    }
    insert_child(&source, root, &additions, &mut edits);
    edits.sort_by_key(|(range, _)| range.start);
    let mut output = source.clone();
    for (range, replacement) in edits.into_iter().rev() {
        output.replace_range(range, &replacement);
    }
    // Product strings must also remain valid XML after substitution.
    roxmltree::Document::parse(&output).map_err(|_| invalid())?;
    Ok(Some(output))
}

// Parsed text nodes can merge several lexical text and CDATA segments while
// exposing only the first segment's source range. Replace the full interior,
// preserving the opening tag and its attributes.
fn replace_content(
    source: &str,
    node: roxmltree::Node<'_, '_>,
    text: &str,
    edits: &mut Vec<(Range<usize>, String)>,
) {
    let range = node.range();
    if source[..range.end].ends_with("/>") {
        insert_child(source, node, text, edits);
        return;
    }
    let mut quote = None;
    let opening_end = source[range.clone()]
        .char_indices()
        .find_map(|(index, character)| {
            match (quote, character) {
                (None, '\'' | '"') => quote = Some(character),
                (Some(delimiter), character) if delimiter == character => quote = None,
                (None, '>') => return Some(range.start + index + 1),
                _ => {}
            }
            None
        })
        .expect("parsed opening tag");
    let closing_start = range.start + source[range].rfind("</").expect("parsed closing tag");
    edits.push((opening_end..closing_start, text.to_owned()));
}

fn insert_child(
    source: &str,
    node: roxmltree::Node<'_, '_>,
    text: &str,
    edits: &mut Vec<(Range<usize>, String)>,
) {
    if text.is_empty() {
        return;
    }
    let range = node.range();
    if source[..range.end].ends_with("/>") {
        edits.push((
            range.end - 2..range.end,
            format!(">{text}</{}>", node.tag_name().name()),
        ));
    } else {
        let at = range.start
            + source[range.clone()]
                .rfind("</")
                .expect("parsed closing tag");
        edits.push((at..at, text.to_owned()));
    }
}
