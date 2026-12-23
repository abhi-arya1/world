use anyhow::{Result, bail, ensure};

use super::preview::truncate_str;
use super::spec::default_sizes;
use super::{WidgetItem, WidgetSize, WidgetSpec, validate_widget_id};

pub const MAX_WIDGET_NESTING_DEPTH: usize = 4;
pub const MAX_WIDGET_PAYLOAD_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy)]
pub(super) struct SizeBudget {
    pub(super) name: &'static str,
    pub(super) max_items: usize,
    pub(super) max_actions: usize,
    pub(super) max_list_items: usize,
    max_title: usize,
    max_label: usize,
    max_value: usize,
    max_text: usize,
}

pub(super) fn budget_for_size(size: WidgetSize) -> SizeBudget {
    match size {
        WidgetSize::Small => SizeBudget {
            name: "small",
            max_items: 3,
            max_actions: 2,
            max_list_items: 3,
            max_title: 24,
            max_label: 22,
            max_value: 16,
            max_text: 80,
        },
        WidgetSize::Medium => SizeBudget {
            name: "medium",
            max_items: 6,
            max_actions: 4,
            max_list_items: 4,
            max_title: 36,
            max_label: 36,
            max_value: 24,
            max_text: 160,
        },
        WidgetSize::Large => SizeBudget {
            name: "large",
            max_items: 8,
            max_actions: 4,
            max_list_items: 6,
            max_title: 40,
            max_label: 44,
            max_value: 28,
            max_text: 280,
        },
    }
}

pub(super) fn is_valid_hex_color(s: &str) -> bool {
    let a = s.trim();
    (a.len() == 7 || a.len() == 9)
        && a.starts_with('#')
        && a[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_valid_surface(surface: &str) -> bool {
    matches!(
        surface.trim().to_ascii_lowercase().as_str(),
        "default" | "tinted" | "gradient" | "terminal" | "minimal"
    )
}

pub(super) fn is_valid_color_token(token: &str) -> bool {
    let a = token.trim();
    if is_valid_hex_color(a) {
        return true;
    }
    matches!(
        a.to_ascii_lowercase().as_str(),
        "ok" | "good"
            | "green"
            | "success"
            | "warn"
            | "warning"
            | "pending"
            | "orange"
            | "amber"
            | "err"
            | "error"
            | "bad"
            | "red"
            | "danger"
            | "info"
            | "blue"
            | "purple"
            | "violet"
            | "neutral"
            | "muted"
            | "accent"
    )
}

fn is_valid_text_size(s: &str) -> bool {
    matches!(
        s.trim().to_ascii_lowercase().as_str(),
        "xs" | "sm" | "md" | "lg" | "xl" | "hero"
    )
}

fn is_valid_align(s: &str) -> bool {
    matches!(
        s.trim().to_ascii_lowercase().as_str(),
        "leading" | "center" | "trailing"
    )
}

fn is_valid_image_url(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    u.starts_with("https://") || u.starts_with("http://")
}

/// Compute the maximum container nesting depth of a widget's item tree (top-level items = depth 1).
pub fn max_item_depth(items: &[WidgetItem]) -> usize {
    fn item_depth(item: &WidgetItem, current: usize) -> usize {
        match item {
            WidgetItem::Columns { children, .. } => children
                .iter()
                .map(|c| item_depth(c, current + 1))
                .max()
                .unwrap_or(current),
            WidgetItem::VStack { children, .. } | WidgetItem::Card { children, .. } => children
                .iter()
                .map(|c| item_depth(c, current + 1))
                .max()
                .unwrap_or(current),
            _ => current,
        }
    }
    items.iter().map(|i| item_depth(i, 1)).max().unwrap_or(0)
}

/// Hard sanity bounds enforced on save (`upsert_widget`): safe ID, bounded recursion depth,
/// safe image URL schemes, and bounded JSON payload size. Never rejects creative item counts.
pub fn enforce_widget_sanity(spec: &WidgetSpec, serialized_bytes: usize) -> Result<()> {
    validate_widget_id(&spec.id)?;
    let hide_header = spec.hide_header.unwrap_or(false);
    ensure!(
        hide_header || !spec.title.trim().is_empty(),
        "widget title must not be empty (or set hide_header: true)"
    );
    let depth = max_item_depth(&spec.items);
    ensure!(
        depth <= MAX_WIDGET_NESTING_DEPTH,
        "widget item nesting depth {depth} exceeds maximum of {MAX_WIDGET_NESTING_DEPTH}"
    );
    ensure!(
        serialized_bytes <= MAX_WIDGET_PAYLOAD_BYTES,
        "widget JSON payload is {serialized_bytes} bytes, exceeding {}KB ({MAX_WIDGET_PAYLOAD_BYTES} bytes) AppGroup cap",
        MAX_WIDGET_PAYLOAD_BYTES / 1024
    );
    check_image_schemes(&spec.items)?;
    Ok(())
}

fn check_image_schemes(items: &[WidgetItem]) -> Result<()> {
    for item in items {
        match item {
            WidgetItem::Image { data_url, url, .. } => {
                if let Some(d) = data_url {
                    let t = d.trim();
                    if !t.is_empty() && !t.starts_with("data:image/") {
                        bail!("image data_url must start with 'data:image/'");
                    }
                }
                if let Some(u) = url {
                    let t = u.trim();
                    if !t.is_empty() && !is_valid_image_url(t) {
                        bail!("image url must use http:// or https://");
                    }
                }
            }
            WidgetItem::Columns { children, .. }
            | WidgetItem::VStack { children, .. }
            | WidgetItem::Card { children, .. } => {
                check_image_schemes(children)?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// Soft layout & design-system guidance for a WidgetSpec.
/// Returns non-blocking hints/warnings (empty Vec means clean).
pub fn validate_widget_spec(spec: &WidgetSpec) -> Vec<String> {
    let mut warnings = Vec::new();
    let hide_header = spec.hide_header.unwrap_or(false);

    if let Err(e) = validate_widget_id(&spec.id) {
        warnings.push(format!("invalid widget id: {e}"));
    }
    if !hide_header && spec.title.trim().is_empty() {
        warnings.push("title is empty (set a title or hide_header: true)".to_string());
    }
    if spec.sizes.is_empty() {
        warnings.push("sizes is empty; iOS defaults to [small, medium]".to_string());
    }
    if let Some(ref surface) = spec.surface {
        if !is_valid_surface(surface) {
            warnings.push(format!(
                "surface '{surface}' is not a standard token (default|tinted|gradient|terminal|minimal)"
            ));
        }
    }
    if let Some(ref accent) = spec.accent {
        if !is_valid_color_token(accent) {
            warnings.push(format!(
                "accent '{accent}' is not a standard token (blue|green|orange|red|purple|neutral|#RRGGBB|#RRGGBBAA)"
            ));
        }
    }
    for (field, val) in [("bg", &spec.bg), ("bg_end", &spec.bg_end)] {
        if let Some(c) = val {
            if !is_valid_color_token(c) {
                warnings.push(format!(
                    "{field} '{c}' is not a standard color token or #RRGGBB/#RRGGBBAA hex"
                ));
            }
        }
    }
    if let Some(secs) = spec.refresh_secs {
        if secs < 15 {
            warnings.push(format!(
                "refresh_secs={secs} is below 15s; iOS WidgetKit throttles rapid reloads"
            ));
        }
    }
    if spec.items.is_empty() && spec.actions.is_empty() {
        warnings.push("widget has no items and no actions; card will render empty".to_string());
    }

    let depth = max_item_depth(&spec.items);
    if depth > MAX_WIDGET_NESTING_DEPTH {
        warnings.push(format!(
            "item nesting depth {depth} exceeds max supported depth of {MAX_WIDGET_NESTING_DEPTH}"
        ));
    }

    if let Ok(raw) = serde_json::to_string(spec) {
        if raw.len() > MAX_WIDGET_PAYLOAD_BYTES {
            warnings.push(format!(
                "serialized widget is {} bytes, exceeding {}KB AppGroup cap",
                raw.len(),
                MAX_WIDGET_PAYLOAD_BYTES / 1024
            ));
        }
    }

    let sizes = if spec.sizes.is_empty() {
        default_sizes()
    } else {
        spec.sizes.clone()
    };
    let tightest = if sizes.contains(&WidgetSize::Small) {
        WidgetSize::Small
    } else if sizes.contains(&WidgetSize::Medium) {
        WidgetSize::Medium
    } else {
        WidgetSize::Large
    };
    let budget = budget_for_size(tightest);

    if !hide_header {
        let title_len = spec.title.chars().count();
        if title_len > budget.max_title {
            warnings.push(format!(
                "title is {title_len} chars (recommended <= {} for {} widgets; may truncate)",
                budget.max_title, budget.name
            ));
        }
    }
    if spec.items.len() > budget.max_items {
        warnings.push(format!(
            "widget has {} items, exceeding {} density hint of {} (may clip on smaller widgets)",
            spec.items.len(),
            budget.name,
            budget.max_items
        ));
    }
    if spec.actions.len() > budget.max_actions {
        warnings.push(format!(
            "widget has {} actions, exceeding {} density hint of {} (extra actions may clip)",
            spec.actions.len(),
            budget.name,
            budget.max_actions
        ));
    }

    for (idx, item) in spec.items.iter().enumerate() {
        validate_widget_item(&format!("items[{idx}]"), item, budget, 1, &mut warnings);
    }

    let mut seen_action_ids = std::collections::HashSet::new();
    for (idx, act) in spec.actions.iter().enumerate() {
        let aid = act.id.trim();
        if aid.is_empty() {
            warnings.push(format!("actions[{idx}]: id must not be empty"));
        } else if !seen_action_ids.insert(aid.to_string()) {
            warnings.push(format!("actions[{idx}]: duplicate action id '{aid}'"));
        }
        if act.label.trim().is_empty() {
            warnings.push(format!("actions[{idx}] ('{aid}'): label must not be empty"));
        } else if act.label.chars().count() > 24 {
            warnings.push(format!(
                "actions[{idx}] ('{aid}'): label is {} chars (recommended <= 24)",
                act.label.chars().count()
            ));
        }
        if let Some(ref style) = act.style {
            if !matches!(
                style.trim().to_ascii_lowercase().as_str(),
                "primary" | "secondary" | "destructive"
            ) {
                warnings.push(format!(
                    "actions[{idx}] ('{aid}'): unknown style '{style}' (expected primary|secondary|destructive)"
                ));
            }
        }
        if act.ask.is_none() && act.open.is_none() && act.run.is_none() && act.payload.is_none() {
            warnings.push(format!(
                "actions[{idx}] ('{aid}'): has no ask/open/run/payload handler"
            ));
        }
    }

    warnings
}

fn check_opt_color(path: &str, field: &str, value: &Option<String>, warnings: &mut Vec<String>) {
    if let Some(c) = value {
        if !is_valid_color_token(c) {
            warnings.push(format!("{path}: invalid {field} '{c}' (expected tone or #RRGGBB/#RRGGBBAA)"));
        }
    }
}

fn check_opt_typo(
    path: &str,
    size: &Option<String>,
    align: &Option<String>,
    color: &Option<String>,
    warnings: &mut Vec<String>,
) {
    if let Some(s) = size {
        if !is_valid_text_size(s) {
            warnings.push(format!("{path}: unknown size '{s}' (expected xs|sm|md|lg|xl|hero)"));
        }
    }
    if let Some(a) = align {
        if !is_valid_align(a) {
            warnings.push(format!("{path}: unknown align '{a}' (expected leading|center|trailing)"));
        }
    }
    check_opt_color(path, "color", color, warnings);
}

fn validate_widget_item(
    path: &str,
    item: &WidgetItem,
    budget: SizeBudget,
    depth: usize,
    warnings: &mut Vec<String>,
) {
    match item {
        WidgetItem::Stat {
            label,
            value,
            tone,
            color,
            size,
            align,
            ..
        } => {
            if label.trim().is_empty() {
                warnings.push(format!("{path} (stat): label is empty"));
            } else if label.chars().count() > budget.max_label {
                warnings.push(format!(
                    "{path} (stat): label '{}' is {} chars (recommended <= {} for {})",
                    truncate_str(label, 20),
                    label.chars().count(),
                    budget.max_label,
                    budget.name
                ));
            }
            if value.trim().is_empty() {
                warnings.push(format!("{path} (stat): value is empty"));
            } else if value.chars().count() > budget.max_value {
                warnings.push(format!(
                    "{path} (stat): value '{}' is {} chars (recommended <= {} for {})",
                    truncate_str(value, 16),
                    value.chars().count(),
                    budget.max_value,
                    budget.name
                ));
            }
            check_opt_color(path, "tone", tone, warnings);
            check_opt_typo(path, size, align, color, warnings);
        }
        WidgetItem::Row { label, value, tone, .. } => {
            if label.trim().is_empty() {
                warnings.push(format!("{path} (row): label is empty"));
            } else if label.chars().count() > budget.max_label {
                warnings.push(format!(
                    "{path} (row): label '{}' is {} chars (recommended <= {} for {})",
                    truncate_str(label, 20),
                    label.chars().count(),
                    budget.max_label,
                    budget.name
                ));
            }
            if let Some(v) = value {
                if v.chars().count() > budget.max_value {
                    warnings.push(format!(
                        "{path} (row): value '{}' is {} chars (recommended <= {} for {})",
                        truncate_str(v, 16),
                        v.chars().count(),
                        budget.max_value,
                        budget.name
                    ));
                }
            }
            check_opt_color(path, "tone", tone, warnings);
        }
        WidgetItem::List { items, .. } => {
            if items.is_empty() {
                warnings.push(format!("{path} (list): items array is empty"));
            } else if items.len() > budget.max_list_items {
                warnings.push(format!(
                    "{path} (list): has {} entries, exceeding {} density hint of {} (rest may clip)",
                    items.len(),
                    budget.name,
                    budget.max_list_items
                ));
            }
        }
        WidgetItem::Status { label, state, tone, .. } => {
            if label.trim().is_empty() {
                warnings.push(format!("{path} (status): label is empty"));
            } else if label.chars().count() > budget.max_label {
                warnings.push(format!(
                    "{path} (status): label '{}' is {} chars (recommended <= {} for {})",
                    truncate_str(label, 20),
                    label.chars().count(),
                    budget.max_label,
                    budget.name
                ));
            }
            if state.trim().is_empty() {
                warnings.push(format!("{path} (status): state is empty"));
            }
            check_opt_color(path, "tone", tone, warnings);
        }
        WidgetItem::Progress { label, value, tone, color, .. } => {
            if label.trim().is_empty() {
                warnings.push(format!("{path} (progress): label is empty"));
            }
            if !value.is_finite() || *value < 0.0 || *value > 1.0 {
                warnings.push(format!(
                    "{path} (progress): value {value} is outside 0.0..=1.0 (will be clamped)"
                ));
            }
            check_opt_color(path, "tone", tone, warnings);
            check_opt_color(path, "color", color, warnings);
        }
        WidgetItem::Text { text, size, align, color, .. } => {
            if text.trim().is_empty() {
                warnings.push(format!("{path} (text): text is empty"));
            } else if text.chars().count() > budget.max_text {
                warnings.push(format!(
                    "{path} (text): text is {} chars (recommended <= {} for {})",
                    text.chars().count(),
                    budget.max_text,
                    budget.name
                ));
            }
            check_opt_typo(path, size, align, color, warnings);
        }
        WidgetItem::Columns { columns, children, .. } => {
            if columns.is_empty() && children.is_empty() {
                warnings.push(format!("{path} (columns): provide 'columns' tiles or 'children' items"));
            }
            for (c_idx, col) in columns.iter().enumerate() {
                let cpath = format!("{path}.columns[{c_idx}]");
                if col.label.trim().is_empty() {
                    warnings.push(format!("{cpath}: label is empty"));
                }
                if col.value.trim().is_empty() {
                    warnings.push(format!("{cpath}: value is empty"));
                }
                if let Some(p) = col.progress {
                    if !p.is_finite() || !(0.0..=1.0).contains(&p) {
                        warnings.push(format!("{cpath}: progress {p} is outside 0.0..=1.0 (will be clamped)"));
                    }
                }
                check_opt_color(&cpath, "tone", &col.tone, warnings);
                check_opt_color(&cpath, "color", &col.color, warnings);
            }
            if depth < MAX_WIDGET_NESTING_DEPTH {
                for (c_idx, child) in children.iter().enumerate() {
                    validate_widget_item(&format!("{path}.children[{c_idx}]"), child, budget, depth + 1, warnings);
                }
            }
        }
        WidgetItem::VStack { children, align, .. } => {
            if children.is_empty() {
                warnings.push(format!("{path} (vstack): children array is empty"));
            }
            if let Some(a) = align {
                if !is_valid_align(a) {
                    warnings.push(format!("{path} (vstack): unknown align '{a}' (expected leading|center|trailing)"));
                }
            }
            if depth < MAX_WIDGET_NESTING_DEPTH {
                for (c_idx, child) in children.iter().enumerate() {
                    validate_widget_item(&format!("{path}.children[{c_idx}]"), child, budget, depth + 1, warnings);
                }
            }
        }
        WidgetItem::Card { children, bg, border, .. } => {
            if children.is_empty() {
                warnings.push(format!("{path} (card): children array is empty"));
            }
            check_opt_color(path, "bg", bg, warnings);
            check_opt_color(path, "border", border, warnings);
            if depth < MAX_WIDGET_NESTING_DEPTH {
                for (c_idx, child) in children.iter().enumerate() {
                    validate_widget_item(&format!("{path}.children[{c_idx}]"), child, budget, depth + 1, warnings);
                }
            }
        }
        WidgetItem::Divider {} | WidgetItem::Spacer { .. } => {}
        WidgetItem::Pills { items } => {
            if items.is_empty() {
                warnings.push(format!("{path} (pills): items array is empty"));
            }
            for (p_idx, pill) in items.iter().enumerate() {
                let ppath = format!("{path}.items[{p_idx}]");
                if pill.label.trim().is_empty() {
                    warnings.push(format!("{ppath}: label is empty"));
                }
                check_opt_color(&ppath, "tone", &pill.tone, warnings);
                check_opt_color(&ppath, "color", &pill.color, warnings);
            }
        }
        WidgetItem::Sparkline { values, style, tone, color, .. } => {
            if values.len() < 2 {
                warnings.push(format!("{path} (sparkline): needs at least 2 values"));
            } else if values.len() > 64 {
                warnings.push(format!("{path} (sparkline): has {} values (recommended <= 32 for crisp iOS rendering)", values.len()));
            }
            if values.iter().any(|v| !v.is_finite()) {
                warnings.push(format!("{path} (sparkline): values must all be finite numbers"));
            }
            if let Some(st) = style {
                if !matches!(st.trim().to_ascii_lowercase().as_str(), "line" | "bars") {
                    warnings.push(format!("{path} (sparkline): unknown style '{st}' (expected line|bars)"));
                }
            }
            check_opt_color(path, "tone", tone, warnings);
            check_opt_color(path, "color", color, warnings);
        }
        WidgetItem::Gauge { label, value, tone, color, .. } => {
            if label.trim().is_empty() {
                warnings.push(format!("{path} (gauge): label is empty"));
            }
            if !value.is_finite() || !(0.0..=1.0).contains(value) {
                warnings.push(format!("{path} (gauge): value {value} is outside 0.0..=1.0 (will be clamped)"));
            }
            check_opt_color(path, "tone", tone, warnings);
            check_opt_color(path, "color", color, warnings);
        }
        WidgetItem::Image { display_id, data_url, url, height, .. } => {
            let has_display = display_id.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false);
            let has_data = data_url.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false);
            let has_url = url.as_deref().map(|s| !s.trim().is_empty()).unwrap_or(false);
            if !has_display && !has_data && !has_url {
                warnings.push(format!(
                    "{path} (image): provide 'data_url', 'url', or 'display_id'"
                ));
            }
            if let Some(d) = data_url {
                let t = d.trim();
                if !t.is_empty() && !t.starts_with("data:image/") {
                    warnings.push(format!("{path} (image): data_url must start with 'data:image/'"));
                }
            }
            if let Some(u) = url {
                let t = u.trim();
                if !t.is_empty() && !is_valid_image_url(t) {
                    warnings.push(format!("{path} (image): url must start with http:// or https://"));
                }
            }
            if let Some(h) = height {
                if *h < 24 || *h > 280 {
                    warnings.push(format!("{path} (image): height {h} is outside recommended 24..=280 pt range"));
                }
            }
        }
    }
}
