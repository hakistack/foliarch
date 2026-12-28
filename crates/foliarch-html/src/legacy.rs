//! Attributes of old HTML that say how something looks, such as `bgcolor`. Templates for
//! mails still use them.

use crate::css::sheet::Declaration;
use crate::dom::{Document, NodeId};

/// What the attributes of an element mean in CSS.
pub(crate) fn declarations(document: &Document, id: NodeId) -> Vec<Declaration> {
    let mut out = Vec::new();
    let Some(name) = document.html_name(id) else {
        return out;
    };
    let mut add = |name: &str, value: String| {
        out.push(Declaration {
            name: name.to_owned(),
            value,
            important: false,
            is_checked: false,
        });
    };
    let get = |name: &str| document.attribute(id, name).map(str::trim);
    let name = &**name;
    if let Some(direction @ ("rtl" | "ltr")) = get("dir") {
        add("direction", direction.to_owned());
    }
    if get("hidden").is_some() {
        add("display", "none".to_owned());
    }
    if matches!(
        name,
        "img"
            | "table"
            | "td"
            | "th"
            | "col"
            | "hr"
            | "svg"
            | "canvas"
            | "video"
            | "iframe"
            | "object"
            | "embed"
    ) {
        for side in ["width", "height"] {
            if let Some(length) = get(side).and_then(length) {
                add(side, length);
            }
        }
    }
    let is_table_part = matches!(
        name,
        "table" | "thead" | "tbody" | "tfoot" | "tr" | "td" | "th"
    );
    if is_table_part || name == "body" {
        if let Some(color) = get("bgcolor").and_then(color) {
            add("background-color", color);
        }
        if let Some(align) = get("valign") {
            add("vertical-align", align.to_ascii_lowercase());
        }
    }
    if let Some(align) = get("align").map(str::to_ascii_lowercase) {
        match (name, &*align) {
            ("img" | "table", side @ ("left" | "right")) => add("float", side.to_owned()),
            ("table", "center") => {
                add("margin-left", "auto".to_owned());
                add("margin-right", "auto".to_owned());
            }
            ("img", side @ ("top" | "middle" | "bottom")) => {
                add("vertical-align", side.to_owned());
            }
            (_, side @ ("left" | "right" | "center")) if name != "img" => {
                add("text-align", format!("-webkit-{side}"));
            }
            (_, "justify") => add("text-align", "justify".to_owned()),
            _ => {}
        }
    }
    match name {
        "font" => {
            if let Some(color) = get("color").and_then(color) {
                add("color", color);
            }
            if let Some(face) = get("face") {
                add("font-family", face.to_owned());
            }
            if let Some(size) = get("size").and_then(font_size) {
                add("font-size", size.to_owned());
            }
        }
        "body" => {
            if let Some(color) = get("text").and_then(color) {
                add("color", color);
            }
        }
        "table" => {
            if let Some(space) = get("cellspacing").and_then(length) {
                add("border-spacing", space);
            }
            if let Some(width) = get("border").map(border_width)
                && width > 0
            {
                add("border", format!("{width}px outset gray"));
            }
        }
        "td" | "th" => {
            if get("nowrap").is_some() {
                add("white-space", "nowrap".to_owned());
            }
            // The table says how its cells are.
            let mut parent = document.nodes[id].parent;
            while let Some(own) = parent
                && document
                    .html_name(own)
                    .is_none_or(|name| &**name != "table")
            {
                parent = document.nodes[own].parent;
            }
            let of_table = |name: &str| document.attribute(parent?, name);
            if let Some(space) = of_table("cellpadding").and_then(length) {
                add("padding", space);
            }
            if of_table("border").map(border_width).is_some_and(|w| w > 0) {
                add("border", "1px inset gray".to_owned());
            }
        }
        "textarea" => {
            // The padding, the border and the room for a scroll bar are besides.
            if let Some(count) = get("cols").and_then(|count| count.parse::<u16>().ok()) {
                add("width", format!("calc({count} * 0.6em + 22px)"));
            }
            if let Some(count) = get("rows").and_then(|count| count.parse::<u16>().ok()) {
                add("height", format!("{}px", u32::from(count) * 15 + 6));
            }
        }
        "ol" | "li" | "ul" => {
            let style = match get("type") {
                Some("1") => "decimal",
                Some("a") => "lower-alpha",
                Some("A") => "upper-alpha",
                Some("i") => "lower-roman",
                Some("I") => "upper-roman",
                Some("disc") => "disc",
                Some("circle") => "circle",
                Some("square") => "square",
                _ => return out,
            };
            add("list-style-type", style.to_owned());
        }
        "hr" => {
            if let Some(color) = get("color").and_then(color) {
                add("border-color", color.clone());
                add("background-color", color);
            }
        }
        _ => {}
    }
    out
}

fn border_width(text: &str) -> u32 {
    // The attribute without a value is a line of one pixel.
    match text.trim() {
        "" => 1,
        text => text.parse().unwrap_or(1),
    }
}

/// A number of pixels, or a percentage.
fn length(text: &str) -> Option<String> {
    let text = text.trim();
    let end = text
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(text.len());
    let number: f32 = text[..end].parse().ok()?;
    let is_part = text[end..].trim_start().starts_with('%');
    Some(format!("{number}{}", if is_part { "%" } else { "px" }))
}

/// A name or six digits, whose sign is often missing.
fn color(text: &str) -> Option<String> {
    let text = text.trim();
    let is_digits = matches!(text.len(), 3 | 6) && text.chars().all(|c| c.is_ascii_hexdigit());
    match is_digits {
        true => Some(format!("#{text}")),
        false if text.is_empty() => None,
        false => Some(text.to_owned()),
    }
}

fn font_size(text: &str) -> Option<&'static str> {
    const SIZES: [&str; 7] = [
        "x-small",
        "small",
        "medium",
        "large",
        "x-large",
        "xx-large",
        "xxx-large",
    ];
    let number: i32 = text.trim_start_matches('+').parse().ok()?;
    let is_relative = text.starts_with(['+', '-']);
    let index = number + if is_relative { 2 } else { -1 };
    Some(SIZES[index.clamp(0, 6) as usize])
}
