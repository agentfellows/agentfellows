//! The text form: the whole answer as Markdown, for logs, email, push
//! notifications, an application without the drawer, and the agent's own
//! history. Every block has a form, so nothing is ever blank.
//!
//! A port of agent-canvas's `renderer/text.js`. It reads A2UI messages (as
//! [`super::flatten`] makes them), because a page and a log must agree on
//! what an answer holds.

use serde_json::Value;

use super::js::{self, format_number, text_of, to_number, trim, truthy};
use super::markdown::{escape, one_line, to_inline_markdown, to_markdown};

/// A value to read when a property is missing.
static NULL: Value = Value::Null;

/// What one A2UI surface holds: its blocks by id, in the order they came.
/// A `Vec` keeps that order and a lookup by id is a scan: an answer has at
/// most a few hundred blocks.
struct Surface {
    id: String,
    components: Vec<(String, Value)>,
}

impl Surface {
    fn get(&self, id: &str) -> Option<&Value> {
        self.components
            .iter()
            .find(|(known, _)| known == id)
            .map(|(_, value)| value)
    }

    /// A block sent again replaces the earlier one where it stood, as A2UI says.
    fn set(&mut self, id: &str, component: Value) {
        match self.components.iter_mut().find(|(known, _)| known == id) {
            Some((_, slot)) => *slot = component,
            None => self.components.push((id.to_string(), component)),
        }
    }
}

/// The surfaces A2UI messages have made, in the order they were created.
fn apply(messages: &[Value]) -> Vec<Surface> {
    let mut surfaces: Vec<Surface> = Vec::new();
    for message in messages {
        if let Some(id) = message["createSurface"]["surfaceId"].as_str() {
            // A second create for the same surface starts it again, in its place.
            let fresh = Surface {
                id: id.to_string(),
                components: Vec::new(),
            };
            match surfaces.iter_mut().find(|s| s.id == id) {
                Some(old) => *old = fresh,
                None => surfaces.push(fresh),
            }
        } else if let (Some(id), Some(components)) = (
            message["updateComponents"]["surfaceId"].as_str(),
            message["updateComponents"]["components"].as_array(),
        ) {
            // An agent that skips `createSurface` is forgiven.
            let at = match surfaces.iter().position(|s| s.id == id) {
                Some(at) => at,
                None => {
                    surfaces.push(Surface {
                        id: id.to_string(),
                        components: Vec::new(),
                    });
                    surfaces.len() - 1
                }
            };
            for component in components {
                if let (Some(cid), Some(_)) =
                    (component["id"].as_str(), component["component"].as_str())
                {
                    surfaces[at].set(cid, component.clone());
                }
            }
        } else if let Some(id) = message["deleteSurface"]["surfaceId"].as_str() {
            surfaces.retain(|s| s.id != id);
        }
    }
    surfaces
}

/// The whole answer, as Markdown. `messages` are A2UI messages in the order
/// they were sent. Surfaces are told apart by a rule between them.
pub fn text_form(messages: &[Value]) -> String {
    apply(messages)
        .iter()
        .map(surface_text)
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n---\n\n")
}

fn surface_text(surface: &Surface) -> String {
    // Blocks already written, so none is written twice or loops.
    let mut placed: Vec<String> = Vec::new();
    if let Some(root) = surface.get("root") {
        return block_text(root, surface, 0, &mut placed);
    }
    // No `root` (an answer cut short, or sent badly): give every block there is.
    surface
        .components
        .iter()
        .map(|(_, component)| block_text(component, surface, 0, &mut placed))
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The items of a property that should be a list: none when it is not one.
fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// A block's text, with the blocks inside it for a section. `depth` is how
/// many sections it sits in.
fn block_text(c: &Value, surface: &Surface, depth: usize, placed: &mut Vec<String>) -> String {
    let id = text_of(&c["id"]);
    if placed.contains(&id) {
        return String::new();
    }
    placed.push(id);
    let component = text_of(&c["component"]);
    match component.as_str() {
        "Section" => {
            let title = trim(&text_of(&c["title"])).to_string();
            let heading = if title.is_empty() {
                String::new()
            } else {
                format!(
                    "{} {}",
                    "#".repeat((2 + depth).min(6)),
                    to_inline_markdown(&title)
                )
            };
            let inside = list(&c["children"])
                .iter()
                .filter_map(Value::as_str)
                .filter_map(|child| surface.get(child))
                .map(|child| block_text(child, surface, depth + 1, placed));
            std::iter::once(heading)
                .chain(inside)
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join("\n\n")
        }
        "Text" => to_markdown(&text_of(&c["text"])),
        "Callout" => {
            let word = match tone_word(&text_of(&c["tone"])) {
                "" => "Note",
                word => word,
            };
            let title = trim(&text_of(&c["title"])).to_string();
            let colon = if title.is_empty() {
                String::new()
            } else {
                format!(": {}", to_inline_markdown(&title))
            };
            quote(&[
                format!("**{word}{colon}**"),
                String::new(),
                to_markdown(&text_of(&c["text"])),
            ])
        }
        "Tags" => {
            let tags: Vec<String> = list(&c["items"])
                .iter()
                .map(|tag| {
                    let tone = &tag["tone"];
                    let shown = if truthy(tone) && tone.as_str() != Some("neutral") {
                        format!(" ({})", text_of(tone))
                    } else {
                        String::new()
                    };
                    format!("{}{shown}", to_inline_markdown(&text_of(&tag["label"])))
                })
                .collect();
            format!("Tags: {}", tags.join(", "))
        }
        "Highlight" => {
            let note = trim(&text_of(&c["note"])).to_string();
            let passage = escape(&text_of(&c["text"])).replace('\n', "  \n");
            let mut parts = vec![passage];
            if !note.is_empty() {
                parts.push(String::new());
                parts.push(format!("*{}*", to_inline_markdown(&note)));
            }
            quote(&parts)
        }
        "KeyFacts" => list(&c["items"])
            .iter()
            .map(|fact| {
                let hint = text_of(&fact["hint"]);
                let hint = if hint.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", to_inline_markdown(&hint))
                };
                format!(
                    "- **{}:** {}{hint}",
                    to_inline_markdown(&text_of(&fact["label"])),
                    to_inline_markdown(&text_of(&fact["value"]))
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
        "Table" => table_text(c),
        "Chart" => chart_text(c),
        "Steps" => list(&c["items"])
            .iter()
            .enumerate()
            .map(|(i, step)| {
                let status = status_word(&text_of(&step["status"]));
                let owner = text_of(&step["owner"]);
                let owner = if owner.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", to_inline_markdown(&owner))
                };
                let detail = text_of(&step["detail"]);
                let detail = if detail.is_empty() {
                    String::new()
                } else {
                    format!("\n   {}", to_inline_markdown(&detail))
                };
                format!(
                    "{}. [{status}] {}{owner}{detail}",
                    i + 1,
                    to_inline_markdown(&text_of(&step["title"]))
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
        "Timeline" => list(&c["events"])
            .iter()
            .map(|event| {
                let tone = tone_word(&text_of(&event["tone"]));
                let tone = if tone.is_empty() {
                    String::new()
                } else {
                    format!(" [{tone}]")
                };
                let detail = text_of(&event["detail"]);
                let detail = if detail.is_empty() {
                    String::new()
                } else {
                    format!("\n  {}", to_inline_markdown(&detail))
                };
                format!(
                    "- **{}** {}{tone}{detail}",
                    to_inline_markdown(&text_of(&event["when"])),
                    to_inline_markdown(&text_of(&event["title"]))
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
        "Milestones" => list(&c["items"])
            .iter()
            .enumerate()
            .map(|(i, milestone)| {
                let status = status_word(&text_of(&milestone["status"])).to_lowercase();
                let due = text_of(&milestone["due"]);
                let mut facts = Vec::new();
                if !due.is_empty() {
                    facts.push(format!("due {}", to_inline_markdown(&due)));
                }
                facts.push(status);
                let deliverables: String = list(&milestone["deliverables"])
                    .iter()
                    .map(|d| format!("\n   - {}", to_inline_markdown(&text_of(d))))
                    .collect();
                format!(
                    "{}. **{}** ({}){deliverables}",
                    i + 1,
                    to_inline_markdown(&text_of(&milestone["title"])),
                    facts.join(", ")
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
        "Progress" => {
            let value = match to_number(&c["value"]) {
                v if v.is_nan() || v == 0.0 => 0.0,
                v => v,
            };
            let max = match to_number(&c["max"]) {
                m if m > 0.0 => m,
                _ => 100.0,
            };
            let percent = ((value.max(0.0) / max) * 100.0 + 0.5).floor();
            let shown = if max == 100.0 {
                format!("{}%", format_number(value))
            } else {
                format!(
                    "{} of {} ({}%)",
                    format_number(value),
                    format_number(max),
                    js::number_to_string(percent)
                )
            };
            format!("**{}:** {shown}", to_inline_markdown(&text_of(&c["label"])))
        }
        "Decision" => decision_text(c),
        "Confirm" => {
            let recommended = text_of(&c["recommended"]);
            let mut lines = vec![format!(
                "**{}**",
                to_inline_markdown(&text_of(&c["question"]))
            )];
            let consequence = text_of(&c["consequence"]);
            if !consequence.is_empty() {
                lines.push(to_markdown(&consequence));
            }
            let advice = if recommended == "proceed" || recommended == "stop" {
                format!(" Recommended: {recommended}.")
            } else {
                String::new()
            };
            lines.push(format!(
                "Choose: proceed or stop.{advice} A short note may go with the answer."
            ));
            lines.join("\n\n")
        }
        other => format!(
            "(a {} block, which this version cannot show)",
            escape(other)
        ),
    }
}

/// The word a screen reader hears, and the text form prints, for a tone.
/// Neutral and unknown tones have none.
fn tone_word(tone: &str) -> &'static str {
    match tone {
        "info" => "Info",
        "success" => "Success",
        "warning" => "Warning",
        "danger" => "Danger",
        _ => "",
    }
}

/// A step's or milestone's status in words; a missing or unknown one is "To do".
fn status_word(status: &str) -> &'static str {
    match status {
        "doing" => "In progress",
        "done" => "Done",
        "blocked" => "Blocked",
        _ => "To do",
    }
}

/// Puts the Markdown quote mark in front of each line.
fn quote(parts: &[String]) -> String {
    parts
        .join("\n")
        .split('\n')
        .map(|line| {
            if line.is_empty() {
                ">".to_string()
            } else {
                format!("> {line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A table cell as its column's `format` asks. Text stays as written.
fn format_cell(value: &Value, format: &str) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(b) => if *b { "Yes" } else { "No" }.to_string(),
        Value::Number(n) => {
            let x = n.as_f64().unwrap_or(f64::NAN);
            match format {
                "percent" => format!("{}%", format_number(x)),
                // Currency has no symbol: the catalog gives no currency code, so
                // the agent writes the unit in the column label.
                "currency" | "number" => format_number(x),
                _ => js::number_to_string(x),
            }
        }
        other => js::to_js_string(other),
    }
}

/// One table cell on one line, with the pipe escaped.
fn cell(value: &Value, format: &str) -> String {
    one_line(&escape(&format_cell(value, format)))
}

/// A GitHub-style table from a header and rows of cells already written.
/// `aligns` says "center" or "end" for a column, anything else is the start.
fn markdown_table(header: &[String], rows: &[Vec<String>], aligns: &[String]) -> String {
    let rule: Vec<String> = (0..header.len())
        .map(|i| match aligns.get(i).map(String::as_str) {
            Some("end") => "---:",
            Some("center") => ":---:",
            _ => "---",
        })
        .map(str::to_string)
        .collect();
    std::iter::once(header)
        .chain(std::iter::once(rule.as_slice()))
        .chain(rows.iter().map(Vec::as_slice))
        .map(|row| format!("| {} |", row.join(" | ")))
        .collect::<Vec<_>>()
        .join("\n")
}

fn table_text(c: &Value) -> String {
    let columns: Vec<&Value> = list(&c["columns"])
        .iter()
        .filter(|col| col.is_object())
        .collect();
    if columns.is_empty() {
        return String::new();
    }
    let rows: Vec<Vec<String>> = list(&c["rows"])
        .iter()
        .map(|row| {
            columns
                .iter()
                .map(|col| {
                    cell(
                        row.get(text_of(&col["key"])).unwrap_or(&NULL),
                        &text_of(&col["format"]),
                    )
                })
                .collect()
        })
        .collect();
    let header: Vec<String> = columns.iter().map(|col| cell(&col["label"], "")).collect();
    let aligns: Vec<String> = columns.iter().map(|col| text_of(&col["align"])).collect();
    let table = markdown_table(&header, &rows, &aligns);
    let caption = trim(&text_of(&c["caption"])).to_string();
    if caption.is_empty() {
        table
    } else {
        format!("**{}**\n\n{table}", to_inline_markdown(&caption))
    }
}

/// A chart's numbers, read safely: the points' labels in order of first
/// appearance, and for each series one value per label (none where a series
/// has no point there).
struct ChartData {
    kind: String,
    unit: String,
    caption: String,
    labels: Vec<String>,
    series: Vec<(String, Vec<Option<f64>>)>,
}

fn chart_data(c: &Value) -> ChartData {
    let kind = match text_of(&c["kind"]).as_str() {
        kind @ ("bar" | "line" | "area" | "donut") => kind.to_string(),
        _ => "bar".to_string(),
    };
    // Each series with its points that are numbers, and only those with any.
    let mut used: Vec<(String, Vec<(String, f64)>)> = list(&c["series"])
        .iter()
        .filter(|s| s.is_object())
        .map(|s| {
            let points = list(&s["points"])
                .iter()
                .map(|p| (text_of(&p["label"]), to_number(&p["value"])))
                .filter(|(_, value)| value.is_finite())
                .collect();
            (text_of(&s["name"]), points)
        })
        .filter(|(_, points): &(String, Vec<(String, f64)>)| !points.is_empty())
        .collect();
    // A donut shows one series: the parts of one whole.
    if kind == "donut" {
        used.truncate(1);
    }
    let mut labels: Vec<String> = Vec::new();
    for (_, points) in &used {
        for (label, _) in points {
            if !labels.contains(label) {
                labels.push(label.clone());
            }
        }
    }
    let series = used
        .into_iter()
        .map(|(name, points)| {
            let values = labels
                .iter()
                .map(|label| points.iter().find(|(l, _)| l == label).map(|(_, v)| *v))
                .collect();
            (name, values)
        })
        .collect();
    ChartData {
        kind,
        unit: text_of(&c["unit"]),
        caption: text_of(&c["caption"]),
        labels,
        series,
    }
}

fn chart_text(c: &Value) -> String {
    let d = chart_data(c);
    if d.series.is_empty() {
        return if d.caption.is_empty() {
            String::new()
        } else {
            format!("**{}**", to_inline_markdown(&d.caption))
        };
    }
    let unit = if d.unit.is_empty() {
        String::new()
    } else {
        format!(" ({})", d.unit)
    };
    let kind_name = match d.kind.as_str() {
        "line" => "Line chart",
        "area" => "Area chart",
        "donut" => "Donut chart",
        _ => "Bar chart",
    };
    let heading = if d.caption.is_empty() {
        format!("**{kind_name}**")
    } else {
        format!(
            "**{}** ({})",
            to_inline_markdown(&d.caption),
            kind_name.to_lowercase()
        )
    };
    let donut = d.kind == "donut";
    // The whole a donut's slices are parts of: its values that are not below zero.
    let total: f64 = d.series[0]
        .1
        .iter()
        .map(|v| v.unwrap_or(0.0).max(0.0))
        .sum();
    let shares = donut && total > 0.0;
    let mut header = vec!["Label".to_string()];
    header.extend(d.series.iter().map(|(name, _)| {
        format!(
            "{}{}",
            cell(&Value::String(name.clone()), ""),
            escape(&unit)
        )
    }));
    if shares {
        header.push("Share".to_string());
    }
    let rows: Vec<Vec<String>> = d
        .labels
        .iter()
        .enumerate()
        .map(|(i, label)| {
            let mut row = vec![cell(&Value::String(label.clone()), "")];
            row.extend(
                d.series
                    .iter()
                    .map(|(_, values)| values[i].map_or(String::new(), format_number)),
            );
            if shares {
                let value = d.series[0].1[i].unwrap_or(0.0).max(0.0);
                // Math.round(x * 1000) / 10: a share to one decimal.
                let share = ((value / total) * 1000.0 + 0.5).floor() / 10.0;
                row.push(format!("{}%", format_number(share)));
            }
            row
        })
        .collect();
    let aligns: Vec<String> = (0..header.len())
        .map(|i| if i == 0 { "start" } else { "end" }.to_string())
        .collect();
    format!("{heading}\n\n{}", markdown_table(&header, &rows, &aligns))
}

fn decision_text(c: &Value) -> String {
    let recommended = text_of(&c["recommended"]);
    let options: Vec<&Value> = list(&c["options"])
        .iter()
        .filter(|o| o["id"].is_string())
        .collect();
    let mut lines = vec![
        format!("**{}**", to_inline_markdown(&text_of(&c["question"]))),
        String::new(),
    ];
    // An option's title, or its id when it has none.
    let name = |option: &Value| {
        let title = text_of(&option["title"]);
        to_inline_markdown(if title.is_empty() {
            option["id"].as_str().unwrap_or("")
        } else {
            &title
        })
    };
    for option in &options {
        let mark = if option["id"].as_str() == Some(recommended.as_str()) {
            " (recommended)"
        } else {
            ""
        };
        let summary = text_of(&option["summary"]);
        let summary = if summary.is_empty() {
            String::new()
        } else {
            format!(": {}", to_inline_markdown(&summary))
        };
        lines.push(format!("- **{}**{mark}{summary}", name(option)));
        for (label, key) in [("Pros", "pros"), ("Cons", "cons")] {
            let items: Vec<String> = list(&option[key])
                .iter()
                .map(|p| to_inline_markdown(&text_of(p)))
                .collect();
            if !items.is_empty() {
                lines.push(format!("  - {label}: {}", items.join("; ")));
            }
        }
    }
    let pick = options
        .iter()
        .find(|o| o["id"].as_str() == Some(recommended.as_str()));
    let why = text_of(&c["why"]);
    let why = if why.is_empty() {
        String::new()
    } else {
        to_inline_markdown(&why)
    };
    lines.push(String::new());
    if let Some(pick) = pick {
        let space = if why.is_empty() { "" } else { " " };
        lines.push(format!("Recommended: **{}**.{space}{why}", name(pick)));
    } else if !why.is_empty() {
        lines.push(why);
    }
    // The canvas adds a way out to every decision, so the text form says so too.
    lines.push(String::new());
    lines.push(
        "Choose one option, or none of these. A short note may go with the answer.".to_string(),
    );
    collapse_blank_lines(&lines.join("\n"))
}

/// Three or more line breaks in a row become two (`replace(/\n{3,}/g, ...)`).
fn collapse_blank_lines(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut breaks = 0;
    for c in text.chars() {
        if c == '\n' {
            breaks += 1;
            if breaks <= 2 {
                out.push(c);
            }
        } else {
            breaks = 0;
            out.push(c);
        }
    }
    out
}
