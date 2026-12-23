use super::validate::{MAX_WIDGET_NESTING_DEPTH, SizeBudget, budget_for_size};
use super::{WidgetItem, WidgetSize, WidgetSpec, validate_widget_spec};

const SPARK_BLOCKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

pub(super) fn truncate_str(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        return s.to_string();
    }
    if max_chars <= 1 {
        return "…".to_string();
    }
    let mut out: String = s.chars().take(max_chars - 1).collect();
    out.push('…');
    out
}

fn pad_box_line(content: &str, inner_width: usize) -> String {
    let clipped = truncate_str(content, inner_width);
    let len = clipped.chars().count();
    let pad = inner_width.saturating_sub(len);
    format!("│ {clipped}{} │", " ".repeat(pad))
}

fn pad_cell(content: &str, width: usize) -> String {
    let clipped = truncate_str(content, width);
    let len = clipped.chars().count();
    format!("{clipped}{}", " ".repeat(width.saturating_sub(len)))
}

fn render_progress_bar(value: f64, width: usize) -> String {
    let clamped = if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let filled = ((clamped * width as f64).round() as usize).min(width);
    let empty = width.saturating_sub(filled);
    format!("{}{}", "█".repeat(filled), "░".repeat(empty))
}

fn render_sparkline_bars(values: &[f64], max_width: usize) -> String {
    let finite: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if finite.is_empty() || max_width == 0 {
        return String::new();
    }
    let sampled: Vec<f64> = if finite.len() <= max_width {
        finite
    } else {
        (0..max_width)
            .map(|i| {
                let idx = (i * (finite.len() - 1)) / (max_width - 1).max(1);
                finite[idx]
            })
            .collect()
    };
    let min = sampled.iter().copied().fold(f64::INFINITY, f64::min);
    let max = sampled.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let span = (max - min).abs();
    sampled
        .iter()
        .map(|&v| {
            let norm = if span < f64::EPSILON {
                0.5
            } else {
                ((v - min) / span).clamp(0.0, 1.0)
            };
            let idx = ((norm * 7.0).round() as usize).min(7);
            SPARK_BLOCKS[idx]
        })
        .collect()
}

fn render_item_lines(
    item: &WidgetItem,
    width: usize,
    budget: SizeBudget,
    preview_size: WidgetSize,
    depth: usize,
) -> Vec<String> {
    if depth > MAX_WIDGET_NESTING_DEPTH {
        return vec!["… (max nesting depth)".to_string()];
    }
    let mut out = Vec::new();
    match item {
        WidgetItem::Stat { label, value, delta, .. } => {
            let mut s = format!("{value}  {label}");
            if let Some(d) = delta {
                s.push_str(&format!(" ({d})"));
            }
            out.push(s);
        }
        WidgetItem::Row { label, value, badge, .. } => {
            let mut right = String::new();
            if let Some(v) = value {
                right.push_str(v);
            }
            if let Some(b) = badge {
                if !right.is_empty() {
                    right.push(' ');
                }
                right.push_str(&format!("[{b}]"));
            }
            if right.is_empty() {
                out.push(label.clone());
            } else {
                let avail = width.saturating_sub(right.chars().count() + 1);
                let l = truncate_str(label, avail);
                let gap = width.saturating_sub(l.chars().count() + right.chars().count()).max(1);
                out.push(format!("{l}{}{right}", " ".repeat(gap)));
            }
        }
        WidgetItem::List { heading, items } => {
            if let Some(h) = heading {
                out.push(h.to_ascii_uppercase());
            }
            for entry in items.iter().take(budget.max_list_items) {
                out.push(format!("• {entry}"));
            }
            if items.len() > budget.max_list_items {
                out.push(format!("… +{} more clipped", items.len() - budget.max_list_items));
            }
        }
        WidgetItem::Status { label, state, detail, .. } => {
            let mut right = state.clone();
            if let Some(d) = detail {
                if preview_size != WidgetSize::Small {
                    right.push_str(&format!(" · {d}"));
                }
            }
            let left = format!("● {label}");
            let avail = width.saturating_sub(right.chars().count() + 1);
            let l = truncate_str(&left, avail);
            let gap = width.saturating_sub(l.chars().count() + right.chars().count()).max(1);
            out.push(format!("{l}{}{right}", " ".repeat(gap)));
        }
        WidgetItem::Progress { label, value, detail, .. } => {
            let pct = detail
                .clone()
                .unwrap_or_else(|| format!("{}%", (value.clamp(0.0, 1.0) * 100.0).round() as u32));
            let avail = width.saturating_sub(pct.chars().count() + 1);
            let l = truncate_str(label, avail);
            let gap = width.saturating_sub(l.chars().count() + pct.chars().count()).max(1);
            out.push(format!("{l}{}{pct}", " ".repeat(gap)));
            out.push(render_progress_bar(*value as f64, width));
        }
        WidgetItem::Text { text, .. } => {
            out.push(text.clone());
        }
        WidgetItem::Columns { columns, children, .. } => {
            if !columns.is_empty() {
                let n = columns.len().max(1);
                let col_w = width.saturating_sub(3 * (n - 1)) / n;
                let labels: Vec<String> = columns.iter().map(|c| pad_cell(&c.label, col_w)).collect();
                let vals: Vec<String> = columns
                    .iter()
                    .map(|c| {
                        let txt = match &c.delta {
                            Some(d) => format!("{} {d}", c.value),
                            None => c.value.clone(),
                        };
                        pad_cell(&txt, col_w)
                    })
                    .collect();
                out.push(labels.join(" │ "));
                out.push(vals.join(" │ "));
                if columns.iter().any(|c| c.progress.is_some()) {
                    let bars: Vec<String> = columns
                        .iter()
                        .map(|c| match c.progress {
                            Some(p) => pad_cell(&render_progress_bar(p, col_w), col_w),
                            None => " ".repeat(col_w),
                        })
                        .collect();
                    out.push(bars.join(" │ "));
                }
            }
            if !children.is_empty() {
                let n = children.len().max(1);
                let col_w = width.saturating_sub(3 * (n - 1)) / n;
                let rendered: Vec<Vec<String>> = children
                    .iter()
                    .map(|c| render_item_lines(c, col_w.max(6), budget, preview_size, depth + 1))
                    .collect();
                let max_h = rendered.iter().map(|v| v.len()).max().unwrap_or(0);
                for row_i in 0..max_h {
                    let row: Vec<String> = rendered
                        .iter()
                        .map(|col_lines| {
                            let s = col_lines.get(row_i).map(String::as_str).unwrap_or("");
                            pad_cell(s, col_w)
                        })
                        .collect();
                    out.push(row.join(" │ "));
                }
            }
        }
        WidgetItem::VStack { children, .. } => {
            for child in children {
                out.extend(render_item_lines(child, width, budget, preview_size, depth + 1));
            }
        }
        WidgetItem::Card { title, children, .. } => {
            let inner_w = width.saturating_sub(4).max(4);
            let top_lbl = match title {
                Some(t) if !t.trim().is_empty() => format!(" {} ", truncate_str(t, inner_w)),
                _ => String::new(),
            };
            let rem = (inner_w + 2).saturating_sub(top_lbl.chars().count());
            out.push(format!("┌{}{}┐", top_lbl, "─".repeat(rem)));
            for child in children {
                for l in render_item_lines(child, inner_w, budget, preview_size, depth + 1) {
                    out.push(format!("│ {} │", pad_cell(&l, inner_w)));
                }
            }
            out.push(format!("└{}┘", "─".repeat(inner_w + 2)));
        }
        WidgetItem::Divider {} => {
            out.push("─".repeat(width));
        }
        WidgetItem::Spacer { .. } => {
            out.push(String::new());
        }
        WidgetItem::Pills { items } => {
            let line = items
                .iter()
                .map(|p| format!("[{}]", p.label))
                .collect::<Vec<_>>()
                .join(" ");
            out.push(line);
        }
        WidgetItem::Sparkline { label, values, value, delta, .. } => {
            let mut header_right = String::new();
            if let Some(v) = value {
                header_right.push_str(v);
            }
            if let Some(d) = delta {
                if !header_right.is_empty() {
                    header_right.push(' ');
                }
                header_right.push_str(d);
            }
            if label.is_some() || !header_right.is_empty() {
                let left = label.as_deref().unwrap_or("");
                let avail = width.saturating_sub(header_right.chars().count() + 1);
                let l = truncate_str(left, avail);
                let gap = width.saturating_sub(l.chars().count() + header_right.chars().count()).max(1);
                out.push(format!("{l}{}{header_right}", " ".repeat(gap)));
            }
            out.push(render_sparkline_bars(values, width));
        }
        WidgetItem::Gauge { label, value, display, subtitle, .. } => {
            let clamped = if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.0 };
            let pct_txt = display
                .clone()
                .unwrap_or_else(|| format!("{}%", (clamped * 100.0).round() as u32));
            let ring = match (clamped * 4.0).round() as u8 {
                0 => "○",
                1 => "◔",
                2 => "◑",
                3 => "◕",
                _ => "●",
            };
            let mut line = format!("{ring} {pct_txt}  {label}");
            if let Some(sub) = subtitle {
                line.push_str(&format!(" · {sub}"));
            }
            out.push(line);
        }
        WidgetItem::Image { display_id, data_url, url, caption, .. } => {
            let src = if let Some(d) = display_id {
                format!("live:{d}")
            } else if data_url.is_some() {
                "inline image".to_string()
            } else if let Some(u) = url {
                truncate_str(u, width.saturating_sub(10).max(8))
            } else {
                "empty".to_string()
            };
            let lbl = match caption {
                Some(c) if !c.trim().is_empty() => format!("🖼 {c} ({src})"),
                _ => format!("🖼 {src}"),
            };
            out.push(format!("[ {lbl} ]"));
        }
    }
    out
}

/// Render a crisp ASCII box preview of how a widget will appear on iOS (small/medium/large),
/// including any soft density hints / validation warnings below the card.
pub fn render_widget_ascii_preview(spec: &WidgetSpec) -> String {
    let preview_size = spec
        .sizes
        .first()
        .copied()
        .unwrap_or(WidgetSize::Medium);
    let budget = budget_for_size(preview_size);
    let inner_width: usize = match preview_size {
        WidgetSize::Small => 26,
        WidgetSize::Medium => 46,
        WidgetSize::Large => 46,
    };

    let mut lines: Vec<String> = Vec::new();
    let size_badge = match preview_size {
        WidgetSize::Small => "SMALL 2×2",
        WidgetSize::Medium => "MEDIUM 4×2",
        WidgetSize::Large => "LARGE 4×4",
    };

    let surface_tag = spec
        .surface
        .as_deref()
        .filter(|s| !s.is_empty() && *s != "default")
        .map(|s| format!(" · {s}"))
        .unwrap_or_default();
    let top_label = format!(" {} ({size_badge}{surface_tag}) ", spec.id);
    let top_label_len = top_label.chars().count();
    let border_total = inner_width + 2;
    let top_line = if top_label_len < border_total {
        let rem = border_total - top_label_len;
        format!("╭{}{}╮", top_label, "─".repeat(rem))
    } else {
        format!("╭{}╮", "─".repeat(border_total))
    };
    lines.push(top_line);

    if !spec.hide_header.unwrap_or(false) && !spec.title.trim().is_empty() {
        let mut header = String::new();
        if let Some(ref icon) = spec.icon {
            header.push_str(&format!("[{}] ", truncate_str(icon, 8)));
        }
        header.push_str(&spec.title);
        if let Some(ref sub) = spec.subtitle {
            header.push_str(&format!(" · {sub}"));
        }
        lines.push(pad_box_line(&header, inner_width));
        lines.push(format!("├{}┤", "─".repeat(border_total)));
    }

    if spec.items.is_empty() {
        lines.push(pad_box_line("(no items)", inner_width));
    } else {
        for item in spec.items.iter().take(budget.max_items) {
            for l in render_item_lines(item, inner_width, budget, preview_size, 1) {
                lines.push(pad_box_line(&l, inner_width));
            }
        }
        if spec.items.len() > budget.max_items {
            lines.push(pad_box_line(
                &format!("… +{} clipped ({})", spec.items.len() - budget.max_items, budget.name),
                inner_width,
            ));
        }
    }

    if !spec.actions.is_empty() {
        lines.push(format!("├{}┤", "─".repeat(border_total)));
        let bar: String = spec
            .actions
            .iter()
            .take(budget.max_actions)
            .map(|a| format!("[ {} ]", a.label))
            .collect::<Vec<_>>()
            .join(" ");
        lines.push(pad_box_line(&bar, inner_width));
    }

    lines.push(format!("╰{}╯", "─".repeat(border_total)));

    let warnings = validate_widget_spec(spec);
    if !warnings.is_empty() {
        lines.push(format!("Warnings ({}):", warnings.len()));
        for w in warnings {
            lines.push(format!("  ! {w}"));
        }
    }

    lines.join("
")
}
