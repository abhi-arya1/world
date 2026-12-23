use super::schema::budget_for_size;
use super::{WidgetItem, WidgetSize, WidgetSpec, validate_widget_spec};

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

fn render_progress_bar(value: f32, width: usize) -> String {
    let clamped = if value.is_finite() {
        value.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let filled = ((clamped * width as f32).round() as usize).min(width);
    let empty = width.saturating_sub(filled);
    format!("{}{}", "█".repeat(filled), "░".repeat(empty))
}

/// Render a crisp ASCII box preview of how a widget will appear on iOS (small/medium/large),
/// including any budget/validation warnings below the card.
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

    let top_label = format!(" {} ({}) ", spec.id, size_badge);
    let top_label_len = top_label.chars().count();
    let border_total = inner_width + 2;
    let top_line = if top_label_len < border_total {
        let rem = border_total - top_label_len;
        format!("╭{}{}╮", top_label, "─".repeat(rem))
    } else {
        format!("╭{}╮", "─".repeat(border_total))
    };
    lines.push(top_line);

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

    if spec.items.is_empty() {
        lines.push(pad_box_line("(no items)", inner_width));
    } else {
        for item in spec.items.iter().take(budget.max_items) {
            match item {
                WidgetItem::Stat {
                    label,
                    value,
                    delta,
                    ..
                } => {
                    let mut s = format!("{value}  {label}");
                    if let Some(d) = delta {
                        s.push_str(&format!(" ({d})"));
                    }
                    lines.push(pad_box_line(&s, inner_width));
                }
                WidgetItem::Row {
                    label,
                    value,
                    badge,
                    ..
                } => {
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
                    let line = if right.is_empty() {
                        label.clone()
                    } else {
                        let avail_label = inner_width.saturating_sub(right.chars().count() + 1);
                        let l = truncate_str(label, avail_label);
                        let gap = inner_width
                            .saturating_sub(l.chars().count() + right.chars().count())
                            .max(1);
                        format!("{l}{}{right}", " ".repeat(gap))
                    };
                    lines.push(pad_box_line(&line, inner_width));
                }
                WidgetItem::List { heading, items } => {
                    if let Some(h) = heading {
                        lines.push(pad_box_line(&h.to_ascii_uppercase(), inner_width));
                    }
                    for entry in items.iter().take(budget.max_list_items) {
                        lines.push(pad_box_line(&format!("• {entry}"), inner_width));
                    }
                    if items.len() > budget.max_list_items {
                        lines.push(pad_box_line(
                            &format!("… +{} more clipped", items.len() - budget.max_list_items),
                            inner_width,
                        ));
                    }
                }
                WidgetItem::Status {
                    label,
                    state,
                    detail,
                    ..
                } => {
                    let mut right = state.clone();
                    if let Some(d) = detail {
                        if preview_size != WidgetSize::Small {
                            right.push_str(&format!(" · {d}"));
                        }
                    }
                    let left = format!("● {label}");
                    let avail_left = inner_width.saturating_sub(right.chars().count() + 1);
                    let l = truncate_str(&left, avail_left);
                    let gap = inner_width
                        .saturating_sub(l.chars().count() + right.chars().count())
                        .max(1);
                    lines.push(pad_box_line(&format!("{l}{}{right}", " ".repeat(gap)), inner_width));
                }
                WidgetItem::Progress {
                    label,
                    value,
                    detail,
                } => {
                    let pct = detail
                        .clone()
                        .unwrap_or_else(|| format!("{}%", (value.clamp(0.0, 1.0) * 100.0).round() as u32));
                    let avail_l = inner_width.saturating_sub(pct.chars().count() + 1);
                    let l = truncate_str(label, avail_l);
                    let gap = inner_width
                        .saturating_sub(l.chars().count() + pct.chars().count())
                        .max(1);
                    lines.push(pad_box_line(&format!("{l}{}{pct}", " ".repeat(gap)), inner_width));
                    lines.push(pad_box_line(&render_progress_bar(*value, inner_width), inner_width));
                }
                WidgetItem::Text { text, .. } => {
                    lines.push(pad_box_line(text, inner_width));
                }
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

    lines.join("\n")
}

