//! Puts the parts of a page into their places that React sends later.
//!
//! A server with React, such as Next.js, sends the frame of a page first, with a `<template>` where a
//! part is still missing. The part follows at the end, in a hidden element, and a script of a few words
//! moves it. No script runs here, so without this the article stays hidden and the foot of the page
//! looks like the text.
//!
//! This does what those scripts do, and only where the page calls them:
//! - `$RC("place","part")` and `$RR("place","part",…)` replace what the page shows for the meantime.
//! - `$RS("part","place")` puts a piece of a part into its place.
//!
//! What no script moves stays hidden, and so does what is hidden inside a part.
//!
//! The scripts are searched and not run, so a call in a comment or under a condition moves its part too:
//! only a page made for it has such a call, and that page could show the text anyway.

use std::collections::HashMap;

use dom_smoothie::dom_query::{NodeData, NodeRef};

use super::choose::attribute_is;
use super::nesting::{MAX_TREE_DEPTH, check_tree};
use super::{Document, ExtractError, MAX_TAGS, NodeId};

/// How each call of a script begins.
pub(super) const CALL: &str = "$R";
/// How many parts are moved. The others stay hidden.
const MAX_PARTS: usize = 1_000;
/// How many nodes are moved in all. A page has fewer, but it can move the same ones many times.
const MAX_MOVED: usize = 2 * MAX_TAGS;
/// How many nodes may stand in a place for the meantime. Otherwise they stay.
const MAX_MEANTIME: usize = 1_000;

/// One call of a script.
struct Move<'a> {
    place: &'a str,
    part: &'a str,
    /// Whether what stands in the place for the meantime goes.
    replaces: bool,
}

pub(super) fn put_parts_in_place(page: &Document) -> Result<(), ExtractError> {
    let scripts = page.select("script:not([src])");
    let scripts = scripts.nodes().iter().filter(|script| runs(script));
    let scripts: Vec<_> = scripts.map(NodeRef::text).collect();
    let moves = scripts.iter().flat_map(|script| moves(script));
    let mut moves = moves.take(MAX_PARTS).peekable();
    if moves.peek().is_none() {
        return Ok(());
    }
    // The first one with an ID counts, as in a browser.
    let mut named: HashMap<String, NodeId> = HashMap::new();
    for node in page.root().descendants_it() {
        if let Some(id) = node.id_attr() {
            named.entry(id.to_string()).or_insert(node.id);
        }
    }
    let mut moved = 0;
    let find = |id: &str| page.tree.get(named.get(id)?);
    for Move {
        place,
        part,
        replaces,
    } in moves
    {
        let (Some(place), Some(part)) = (find(place), find(part)) else {
            continue;
        };
        if !place.has_name("template") || !may_move(page, &place, &part)? {
            continue;
        }
        let children = part.children();
        moved += children.len();
        if moved > MAX_MOVED {
            break;
        }
        if replaces {
            remove_meantime(&place);
        }
        for child in &children {
            place.insert_before(child);
        }
        place.remove_from_parent();
        part.remove_from_parent();
    }
    check_tree(page)
}

/// Whether a browser runs a script, by its type. Others are data, or wait for the script of an optimiser.
fn runs(script: &NodeRef) -> bool {
    !script.has_attr("type")
        || ["", "text/javascript", "module"]
            .iter()
            .any(|kind| attribute_is(script, "type", kind))
}

/// The calls in a script, in their order.
fn moves(script: &str) -> impl Iterator<Item = Move<'_>> {
    script.split(CALL).skip(1).filter_map(|call| {
        let (name, rest) = call.split_once("(\"")?;
        let (first, rest) = rest.split_once("\",\"")?;
        let (second, _) = rest.split_once('"')?;
        let (place, part, replaces) = match name {
            "C" | "R" => (first, second, true),
            "S" => (second, first, false),
            _ => return None,
        };
        Some(Move {
            place,
            part,
            replaces,
        })
    })
}

/// Whether both are still on the page, and the place is not inside the part.
fn may_move(page: &Document, place: &NodeRef, part: &NodeRef) -> Result<bool, ExtractError> {
    let root = page.root().id;
    let mut last = place.id;
    for (depth, parent) in place.ancestors_it(None).enumerate() {
        if depth > MAX_TREE_DEPTH {
            return Err(ExtractError::TooDeep);
        }
        if parent.id == part.id {
            return Ok(false);
        }
        last = parent.id;
    }
    Ok(last == root && part.parent().is_some())
}

/// Removes what follows a place until the comment that ends it.
fn remove_meantime(place: &NodeRef) {
    let mut meantime = vec![];
    let mut open = 0;
    let mut next = place.next_sibling();
    while let Some(node) = next.filter(|_| meantime.len() < MAX_MEANTIME) {
        match mark(&node) {
            Some(Mark::End) if open == 0 => {
                meantime.iter().for_each(NodeRef::remove_from_parent);
                return;
            }
            Some(Mark::End) => open -= 1,
            Some(Mark::Start) => open += 1,
            None => {}
        }
        next = node.next_sibling();
        meantime.push(node);
    }
}

/// A comment that stands around a place.
enum Mark {
    Start,
    End,
}

fn mark(node: &NodeRef) -> Option<Mark> {
    node.query(|node| match &node.data {
        NodeData::Comment { contents } => match &**contents {
            "$" | "$?" | "$~" | "$!" | "&" => Some(Mark::Start),
            "/$" | "/&" => Some(Mark::End),
            _ => None,
        },
        _ => None,
    })?
}
