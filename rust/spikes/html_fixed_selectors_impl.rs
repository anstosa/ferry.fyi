//! The fixed ticket and tide queries over an already constructed HTML tree.

use std::ops::ControlFlow;

use super::storage::{NodeId, Tree, TreeError};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Selector {
    TicketLookup,
    Span,
    VesselLegend,
    Cell,
    DirectSpanDiv,
    TimeMarker,
    MonthBox,
    MonthHeading,
    CancellationRow,
}

// visit matching elements in tree order without collecting candidates
pub fn visit_matches(
    tree: &Tree,
    scope: NodeId,
    selector: Selector,
    mut visit: impl FnMut(NodeId) -> ControlFlow<()>,
) -> Result<(), TreeError> {
    // the tidal scope query examines exactly two element levels
    if selector == Selector::DirectSpanDiv {
        return direct_span_div(tree, scope, visit);
    }
    let fold_ascii_class = !tree.document_has_doctype();
    walk(tree, scope, |node| {
        // non-elements do not participate in CSS matching
        if tree.is_element(node)? && matches_element(tree, node, selector, fold_ascii_class)? {
            return Ok(visit(node));
        }
        Ok(ControlFlow::Continue(()))
    })
}

// stop traversal at the first result instead of collecting all matches
pub fn first_match(
    tree: &Tree,
    scope: NodeId,
    selector: Selector,
) -> Result<Option<NodeId>, TreeError> {
    let mut first = None;
    visit_matches(tree, scope, selector, |id| {
        first = Some(id);
        ControlFlow::Break(())
    })?;
    Ok(first)
}

// look for the nearest row including the starting element
pub fn closest_row(tree: &Tree, element: NodeId) -> Result<Option<NodeId>, TreeError> {
    tree.element_name(element)?;
    let mut at = Some(element);
    // never cross the real parent chain into a template owner
    while let Some(node) = at {
        // the document or fragment is not a possible row
        if tree.is_element(node)? && tree.element_name(node)?.local == "tr" {
            return Ok(Some(node));
        }
        at = tree.parent(node)?;
    }
    Ok(None)
}

// match the exact class token used by the tide period check
pub fn has_html_class(tree: &Tree, element: NodeId, name: &str) -> Result<bool, TreeError> {
    tree.element_name(element)?;
    Ok(raw_attribute(tree, element, "class")?
        .is_some_and(|value| class_tokens(value).any(|token| token == name)))
}

// project element textContent with a caller-provided bound on the owned result
pub fn text_content(tree: &Tree, element: NodeId, limit: usize) -> Result<String, TreeError> {
    tree.element_name(element)?;
    let mut text = String::new();
    walk(tree, element, |node| {
        // opaque leaves and detached fragments do not supply descendant text
        if let Some(part) = tree.text(node)? {
            // enforce the limit before changing the private output
            if part.len() > limit - text.len() {
                return Err(TreeError::TextLimit);
            }
            text.try_reserve(part.len())
                .map_err(|_| TreeError::Allocation)?;
            text.push_str(part);
        }
        Ok(ControlFlow::Continue(()))
    })?;
    Ok(text)
}

// read only the unqualified attribute used by the fixed queries
fn raw_attribute<'a>(
    tree: &'a Tree,
    node: NodeId,
    local: &str,
) -> Result<Option<&'a str>, TreeError> {
    tree.attribute(node, "", local)
}

// split on HTML ASCII whitespace without treating NBSP as a separator
fn class_tokens(value: &str) -> impl Iterator<Item = &str> {
    value
        .split(['\t', '\n', '\u{000c}', '\r', ' '])
        .filter(|token| !token.is_empty())
}

// reproduce the pinned JSDOM HTML doctype-presence compatibility rule
fn class_matches(fold_ascii: bool, token: &str, expected: &str) -> bool {
    // only a document without a doctype folds class selectors
    if fold_ascii {
        token.eq_ignore_ascii_case(expected)
    } else {
        token == expected
    }
}

// handle exact literals instead of interpreting arbitrary CSS
fn matches_element(
    tree: &Tree,
    node: NodeId,
    selector: Selector,
    fold_ascii_class: bool,
) -> Result<bool, TreeError> {
    let local = tree.element_name(node)?.local;
    // each predicate is one current ticket or tidal query
    Ok(match selector {
        Selector::TicketLookup => raw_attribute(tree, node, "id")? == Some("TicketLookup"),
        Selector::Span => local == "span",
        Selector::VesselLegend => {
            local == "a"
                && raw_attribute(tree, node, "href")?
                    .is_some_and(|href| href.contains("vessel_id="))
                && raw_attribute(tree, node, "id")?.is_some_and(|id| id.contains("hylVessel"))
        }
        Selector::Cell => local == "td",
        Selector::TimeMarker => raw_attribute(tree, node, "class")?.is_some_and(|value| {
            class_tokens(value).any(|token| {
                class_matches(fold_ascii_class, token, "am")
                    || class_matches(fold_ascii_class, token, "pm")
            })
        }),
        Selector::MonthBox => raw_attribute(tree, node, "class")?.is_some_and(|value| {
            class_tokens(value).any(|token| class_matches(fold_ascii_class, token, "leftnavbox"))
        }),
        Selector::MonthHeading => local == "h4",
        Selector::CancellationRow => {
            local == "tr"
                && raw_attribute(tree, node, "class")?.is_some_and(|value| {
                    class_tokens(value).any(|token| {
                        class_matches(fold_ascii_class, token, "addcancelcontent")
                            || class_matches(fold_ascii_class, token, "addcancelcontentseparator")
                    })
                })
        }
        Selector::DirectSpanDiv => unreachable!("scope query is handled before tree traversal"),
    })
}

// walk ordinary descendants without recursion, a work stack, or template-owner edges
fn walk(
    tree: &Tree,
    scope: NodeId,
    mut visit: impl FnMut(NodeId) -> Result<ControlFlow<()>, TreeError>,
) -> Result<(), TreeError> {
    let mut next = tree.first_child(scope)?;
    // visit a node before its children, then find the next sibling up to the scope
    while let Some(mut node) = next {
        // allow callers to stop immediately on a successful match
        if visit(node)?.is_break() {
            return Ok(());
        }
        // descend first whenever the current node has a child
        if let Some(child) = tree.first_child(node)? {
            next = Some(child);
            continue;
        }
        // climb only until an unvisited sibling or the original scope is reached
        loop {
            next = tree.next_sibling(node)?;
            // consume the sibling before walking higher
            if next.is_some() {
                break;
            }
            let parent = tree.parent(node)?.ok_or(TreeError::InvalidParent)?;
            // never examine the sibling of the scope itself
            if parent == scope {
                return Ok(());
            }
            node = parent;
        }
    }
    Ok(())
}

// evaluate the literal child combinators without scanning unrelated grandchildren
fn direct_span_div(
    tree: &Tree,
    scope: NodeId,
    mut visit: impl FnMut(NodeId) -> ControlFlow<()>,
) -> Result<(), TreeError> {
    let mut child = tree.first_child(scope)?;
    // examine immediate children only
    while let Some(span) = child {
        // climb no deeper than the two specified child links
        if tree.is_element(span)? && tree.element_name(span)?.local == "span" {
            let mut grandchild = tree.first_child(span)?;
            // each qualifying div appears in its span's own order
            while let Some(div) = grandchild {
                // ignore other element kinds and any child below a div
                if tree.is_element(div)?
                    && tree.element_name(div)?.local == "div"
                    && visit(div).is_break()
                {
                    return Ok(());
                }
                grandchild = tree.next_sibling(div)?;
            }
        }
        child = tree.next_sibling(span)?;
    }
    Ok(())
}
