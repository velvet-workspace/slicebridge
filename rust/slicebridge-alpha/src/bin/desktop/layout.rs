//! Main GPUI shell follows main/native/frontend/dist/index.html + app.css.
//! Baseline: one conversion workspace, not the experimental Project Studio/Batch Dashboard.
use super::*;
use gpui_kit::base::Disableable;
use std::sync::{Arc, OnceLock};

// Embed the original production artwork in the native binary. No runtime WebView,
// JavaScript, developer workstation path, or external asset dependency.
fn brand_mark() -> Arc<Image> {
    static BRAND: OnceLock<Arc<Image>> = OnceLock::new();
    BRAND
        .get_or_init(|| {
            Arc::new(Image::from_bytes(
                ImageFormat::Png,
                include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../native/frontend/dist/brand-icon.png"
                ))
                .to_vec(),
            ))
        })
        .clone()
}

fn original_banner() -> Arc<Image> {
    static BANNER: OnceLock<Arc<Image>> = OnceLock::new();
    BANNER
        .get_or_init(|| {
            Arc::new(Image::from_bytes(
                ImageFormat::Png,
                include_bytes!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../native/frontend/dist/slicebridge-banner.png"
                ))
                .to_vec(),
            ))
        })
        .clone()
}

const BG: u32 = 0xF5FAF7;
const WHITE: u32 = 0xFFFFFF;
const PANEL_MUTED: u32 = 0xF3FAF6;
const STROKE: u32 = 0xD5E6DD;
const INK: u32 = 0x193F38;
const MUTED: u32 = 0x526B61;
const BRAND: u32 = 0x2F7F73;
const LIGHT_BRAND: u32 = 0xDFF6EE;
const RED: u32 = 0xB34940;

fn line(rtl: bool) -> Div {
    if rtl {
        div().flex().flex_row_reverse()
    } else {
        div().flex().flex_row()
    }
}

fn align_text(element: Div, rtl: bool) -> Div {
    if rtl {
        element.text_right()
    } else {
        element
    }
}

// One small caption line inside a result report, aligned for the current direction.
fn caption(text: String, color: u32, rtl: bool) -> Div {
    align_text(div().text_xs().text_color(rgb(color)).child(text), rtl)
}

// Click-only handoff: the Registry verifies the completed receipt for this target before launching the saved slicer.
fn open_slicer_button(
    id: String,
    locale: Locale,
    running: bool,
    source: String,
    target: String,
    cx: &mut Context<SliceBridgeWindow>,
) -> Button {
    Button::new(id)
        .disabled(running)
        .label(label(locale, "openSlicer"))
        .on_click(cx.listener(move |this, _, _, cx| {
            this.run(
                "slicer.open_batch_output",
                json!({"source":source.clone(),"target":target.clone()}),
                cx,
            );
        }))
}

fn panel() -> Div {
    div()
        .rounded_lg()
        .border_1()
        .border_color(rgb(STROKE))
        .bg(rgb(WHITE))
        .overflow_hidden()
}

fn heading(number: &str, title: String, rtl: bool) -> Div {
    line(rtl)
        .items_center()
        .gap_2()
        .child(
            div()
                .rounded_md()
                .bg(rgb(0xEAF6F1))
                .px_2()
                .py_1()
                .text_xs()
                .text_color(rgb(BRAND))
                .child(number.to_string()),
        )
        .child(div().text_sm().text_color(rgb(INK)).child(title))
}

fn label(locale: Locale, key: &str) -> String {
    locale.text(key)
}

fn filename(path: &str) -> String {
    Path::new(path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

fn short_path(path: &str, max_chars: usize) -> String {
    let len = path.chars().count();
    if len <= max_chars {
        return path.into();
    }
    format!(
        "…{}",
        path.chars().skip(len - max_chars).collect::<String>()
    )
}

// Mirrors app.js resultLine: a receipt reads as `CODE: error`, keeping whichever parts exist.
pub(super) fn receipt_error(receipt: &Value) -> String {
    let error = receipt["error"]
        .as_str()
        .or_else(|| receipt["data"]["error"].as_str())
        .unwrap_or("");
    let code = receipt["code"].as_str().unwrap_or("");
    match (code.is_empty(), error.is_empty()) {
        (true, _) => error.to_string(),
        (false, true) => code.to_string(),
        (false, false) => format!("{code}: {error}"),
    }
}

// Mirrors app.js renderResults: successes out of all finished results for one source file.
pub(super) fn result_counts(item: &Value) -> (usize, usize) {
    let results = item["results"].as_array();
    let failures = item["failures"].as_array();
    if results.is_some() || failures.is_some() {
        let succeeded = results.map_or(0, Vec::len);
        let failed = failures.map_or(0, Vec::len);
        return (succeeded, succeeded + failed);
    }
    // Legacy single-target Registry batches do not have nested result arrays.
    // Do not render their successful outputs as "0 / 0".
    match item["phase"].as_str() {
        Some("completed") => (1, 1),
        Some("failed") => (0, 1),
        _ => (0, 0),
    }
}

// Mirrors app.js renderResults header: successes and failures summed over every source in the batch.
pub(super) fn batch_totals(items: &[Value]) -> (usize, usize) {
    items.iter().fold((0, 0), |(passed, failed), item| {
        let (succeeded, finished) = result_counts(item);
        (passed + succeeded, failed + finished - succeeded)
    })
}

// A ready printer's saved title, falling back to the raw target id when it is no longer ready.
pub(super) fn target_display_name(ready_rows: &[(&str, &str)], id: &str) -> String {
    if let Some((_, title)) = ready_rows.iter().find(|(row_id, _)| *row_id == id) {
        return (*title).to_string();
    }
    match id {
        "u1" => "Snapmaker U1".into(),
        "c5" => "Flashforge Creator 5".into(),
        "cc2" => "ELEGOO CC2".into(),
        "qidi" => "QIDI Plus5".into(),
        _ => id.to_string(),
    }
}

// Planned output paths exist before success, so a file name appears only once the phase is completed.
pub(super) fn completed_output_name(
    phase: &str,
    receipt: &Value,
    planned: &Value,
) -> Option<String> {
    if phase != "completed" {
        return None;
    }
    receipt["output"]
        .as_str()
        .or_else(|| planned.as_str())
        .map(filename)
}

// Source nozzle lives on the item for single-target batches and on the first target for multi-target ones.
pub(super) fn source_nozzle_facts(item: &Value) -> Option<(String, bool)> {
    let item_nozzle = item["source_nozzle"]
        .as_str()
        .filter(|value| !value.is_empty());
    let origin = if item_nozzle.is_some() {
        item
    } else {
        &item["targets"][0]
    };
    let nozzle = origin["source_nozzle"]
        .as_str()
        .filter(|value| !value.is_empty())?;
    Some((nozzle.to_owned(), origin["source_nozzle_assumed"] == true))
}

// Source metrics in Go's renderResults show the actual object count, not a
// guessed count from triangles. Zero objects display as '?' in the original UI.
pub(super) fn source_objects_text(locale: Locale, item: &Value) -> Option<String> {
    let objects = item["source_facts"]["objects"].as_u64()?;
    let count = if objects == 0 {
        "?".to_string()
    } else {
        objects.to_string()
    };
    Some(format!("{}: {count}", label(locale, "objects")))
}

// Stable Go results show unique material types in their first encountered order.
pub(super) fn source_materials_text(locale: Locale, item: &Value) -> Option<String> {
    let filaments = item["source_summary"]["filaments"].as_array()?;
    let mut materials = Vec::new();
    for filament in filaments {
        if let Some(material) = filament["type"].as_str() {
            if !materials.contains(&material) {
                materials.push(material);
            }
        }
    }
    Some(if materials.is_empty() {
        label(locale, "unknown")
    } else {
        materials.join(", ")
    })
}

// The stable result detail preserves every source filament slot (not just
// unique materials). Invalid colors retain their text and a neutral swatch.
pub(super) fn result_filament_colors(item: &Value) -> Vec<(String, Option<u32>)> {
    let Some(filaments) = item["source_summary"]["filaments"].as_array() else {
        return Vec::new();
    };
    filaments
        .iter()
        .filter_map(|filament| {
            let material = filament["type"].as_str()?;
            let color = filament["color"].as_str().unwrap_or("");
            let swatch = color
                .strip_prefix('#')
                .filter(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
                .and_then(|hex| u32::from_str_radix(hex, 16).ok());
            Some((format!("{material} · {color}"), swatch))
        })
        .collect()
}

fn result_filament_row(locale: Locale, item: &Value, rtl: bool) -> Option<Div> {
    let colors = result_filament_colors(item);
    if colors.is_empty() {
        return None;
    }
    let mut tokens = line(rtl).flex_wrap().gap_2();
    for (text, swatch) in colors {
        tokens = tokens.child(
            line(rtl)
                .items_center()
                .gap_1()
                .child(
                    div()
                        .w(px(10.))
                        .h(px(10.))
                        .rounded_full()
                        .border_1()
                        .border_color(rgb(STROKE))
                        .bg(rgb(swatch.unwrap_or(WHITE))),
                )
                .child(caption(text, INK, rtl)),
        );
    }
    Some(
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(caption(label(locale, "materials"), MUTED, rtl))
            .child(tokens),
    )
}

// Go uses source.plates || '?' in the result card, not a presumed single plate.
pub(super) fn source_plates_text(locale: Locale, item: &Value) -> Option<String> {
    let plates = item["source_summary"]["plates"].as_u64()?;
    let count = if plates == 0 {
        "?".to_string()
    } else {
        plates.to_string()
    };
    Some(format!("{}: {count}", label(locale, "plates")))
}

// Stable Go app.js renderResults places source metrics in one wrapping chip row,
// with "Source: {nozzle} mm" (not the longer conversion-detail label).
// A source that failed nozzle inspection does not show a fabricated metrics row.
pub(super) fn source_metric_labels(locale: Locale, item: &Value) -> Vec<String> {
    let Some((nozzle, _)) = source_nozzle_facts(item) else {
        return Vec::new();
    };
    let mut labels = vec![format!("{}: {nozzle} mm", label(locale, "source"))];
    if let Some(materials) = source_materials_text(locale, item) {
        labels.push(materials);
    }
    if let Some(objects) = source_objects_text(locale, item) {
        labels.push(objects);
    }
    if let Some(plates) = source_plates_text(locale, item) {
        labels.push(plates);
    }
    labels
}

// Completed conversions add target nozzle and output size, as the Go details grid does.
pub(super) fn completed_target_detail(receipt: &Value, nozzle_label: &str) -> Option<String> {
    let mut parts = Vec::new();
    if let Some(nozzle) = receipt["target_nozzle"].as_str() {
        parts.push(format!("{nozzle_label} {nozzle} mm"));
    }
    if let Some(bytes) = receipt["bytes"].as_u64() {
        parts.push(if bytes >= 1_048_576 {
            format!("{:.1} MB", bytes as f64 / 1_048_576.0)
        } else {
            format!("{:.0} KB", bytes as f64 / 1024.0)
        });
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

// The stable UI warns when a known source diameter was changed for the target.
pub(super) fn nozzle_was_adapted(phase: &str, receipt: &Value) -> bool {
    if phase != "completed" || receipt["source_nozzle_assumed"] == true {
        return false;
    }
    let diameter = |key: &str| {
        receipt[key]
            .as_str()
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|n| n.is_finite() && *n > 0.0)
    };
    match (diameter("source_nozzle"), diameter("target_nozzle")) {
        (Some(source), Some(target)) => (source - target).abs() > 1e-9,
        _ => false,
    }
}

// Use the real Rust conversion receipt, not source estimates or zero defaults.
pub(super) fn completed_target_metrics(locale: Locale, receipt: &Value) -> Vec<String> {
    let engine = &receipt["conversion"]["engine"];
    let mut metrics = Vec::new();
    // Source slots are captured by the conversion engine; the target palette
    // size is the validated OEM plan, not the number of source colors.
    if let (Some(source), Some(target)) = (
        engine["slots"].as_array(),
        receipt["validation"]["slot_count"].as_u64(),
    ) {
        metrics.push(format!(
            "{}: {} → {target}",
            label(locale, "materialSlots"),
            source.len()
        ));
    }
    let target_geometry = &receipt["target_geometry"];
    let source_geometry = &receipt["source_geometry"];
    if let Some(triangles) = target_geometry["triangles"].as_u64() {
        metrics.push(format!("{}: {triangles}", label(locale, "triangles")));
    }
    for key in ["objects", "instances"] {
        if let (Some(source), Some(target)) =
            (source_geometry[key].as_u64(), target_geometry[key].as_u64())
        {
            metrics.push(format!("{}: {source} → {target}", label(locale, key)));
        }
    }
    if let Some(removed) = engine["removed"].as_u64() {
        metrics.push(format!("{}: {removed}", label(locale, "cacheRemoved")));
    }
    if let Some(preserved) = engine["preserved"].as_array() {
        metrics.push(format!(
            "{}: {}",
            label(locale, "parameters"),
            preserved.len()
        ));
    }
    // Use the actual OEM profile provider selected at conversion time, not
    // the printer's default or the current settings.
    if let Some(slicer) = receipt["native_slicer"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
    {
        metrics.push(format!("{}: {slicer}", label(locale, "nativeProfile")));
    }
    if let Some(overrides) = receipt["native_filament_overrides"].as_object() {
        let presets = overrides
            .iter()
            .filter_map(|(material, preset)| {
                preset
                    .as_str()
                    .filter(|p| !p.is_empty())
                    .map(|p| format!("{material}: {p}"))
            })
            .collect::<Vec<_>>();
        let detail = if presets.is_empty() {
            label(locale, "none").to_owned()
        } else {
            presets.join(" · ")
        };
        metrics.push(format!("{}: {detail}", label(locale, "overridden")));
    }
    metrics
}

// Mirrors app.js renderTargets: the notice shows unless a ready printer is selected for conversion.
pub(super) fn empty_target_notice_visible(
    ready_rows: &[(&str, &str)],
    selected: &BTreeSet<String>,
) -> bool {
    !ready_rows.iter().any(|(id, _)| selected.contains(*id))
}

// Literal copy from app.js renderTargets (emptyTargetNotice), not a translations.json key.
pub(super) fn empty_target_notice_text(rtl: bool) -> &'static str {
    if rtl {
        "לא נבחרו מדפסות יעד. אפשר להוסיף דרך סמל המדפסת בראש החלון."
    } else {
        "No target printers selected. Use the printer icon at the top to add them."
    }
}

// Mirrors app.js renderActionBar work=files.length*selected: only selected ready printers count.
pub(super) fn selected_ready_count(
    ready_rows: &[(&str, &str)],
    selected: &BTreeSet<String>,
) -> usize {
    ready_rows
        .iter()
        .filter(|(id, _)| selected.contains(*id))
        .count()
}

// Mirrors app.js renderActionBar detail. A transient last_message still wins; only the
// idle placeholder is replaced by the Go "{files} × {printers}" ready summary.
pub(super) fn activity_detail_text(
    locale: Locale,
    last_message: &str,
    files: usize,
    printers: usize,
) -> String {
    if !last_message.starts_with("No UI action yet") {
        return short_path(last_message, 155);
    }
    if files > 0 && printers > 0 {
        label(locale, "readyHint")
            .replace("{files}", &files.to_string())
            .replace("{printers}", &printers.to_string())
    } else {
        label(locale, "idleHint")
    }
}

// Mirrors app.js renderActionBar busy detail (convertingFile, or "…" until progress is known).
// Uses only Registry batch fields: active_index (0-based), total and items[active].source.
pub(super) fn converting_detail_text(locale: Locale, batch: &Value) -> String {
    let total = batch["total"].as_u64().unwrap_or(0);
    let active = batch["active_index"].as_u64();
    let source = active
        .filter(|index| *index < total)
        .and_then(|index| batch["items"][index as usize]["source"].as_str());
    match (active, source) {
        (Some(index), Some(source)) if total > 0 => label(locale, "convertingFile")
            .replace("{index}", &(index + 1).to_string())
            .replace("{total}", &total.to_string())
            .replace("{name}", &filename(source)),
        _ => "…".into(),
    }
}

// A direct Registry job exposes no intermediate progress. Only completed is 100%.
fn single_conversion_status(phase: &str, batch_total: u64) -> Option<(&'static str, u64)> {
    if batch_total != 0 {
        return None;
    }
    match phase {
        "running" => Some(("converting", 0)),
        "completed" => Some(("finished", 100)),
        "failed" => Some(("failed", 0)),
        "cancelled" => Some(("conversionCancelled", 0)),
        _ => None,
    }
}

// Only the completed direct OEM receipt can expose the existing selected-slicer action.
fn single_conversion_can_open_slicer(status: &Value) -> bool {
    status["phase"] == "completed"
        && status["installed_oem"] == true
        && status["result"]["engine"]["ok"] == true
        && status["output"]
            .as_str()
            .is_some_and(|output| !output.is_empty() && status["result"]["file"] == output)
}

// Direct Registry receipts have engine data, but no inspected target geometry.
fn single_conversion_lines(locale: Locale, status: &Value) -> Vec<String> {
    let result = &status["result"];
    let phase = status["phase"].as_str().unwrap_or("idle");
    let mut lines = Vec::new();
    for (field, key) in [("printer", "target"), ("nozzle", "nozzle")] {
        if let Some(value) = status[field].as_str() {
            let unit = if field == "nozzle" { " mm" } else { "" };
            lines.push(format!("{}: {value}{unit}", label(locale, key)));
        }
    }
    if phase == "completed" {
        if let Some(output) = result["file"].as_str() {
            lines.push(filename(output));
        }
        lines.extend(completed_target_metrics(
            locale,
            &json!({"conversion":{"engine":result["engine"]}}),
        ));
    } else if phase == "failed" {
        if let Some(error) = result["error"]
            .as_str()
            .or_else(|| result["engine"]["error"].as_str())
            .or_else(|| result["stderr"].as_str().filter(|s| !s.trim().is_empty()))
        {
            lines.push(error.to_owned());
        }
        if let Some(code) = result["exit_code"].as_i64() {
            lines.push(format!("{}: {code}", label(locale, "commandError")));
        }
    }
    lines
}

#[cfg(test)]
mod single_conversion_tests {
    use super::{
        label, single_conversion_can_open_slicer, single_conversion_lines,
        single_conversion_status, Locale,
    };
    use serde_json::json;

    #[test]
    fn single_status_does_not_override_batch_or_invent_progress() {
        assert_eq!(
            single_conversion_status("running", 0),
            Some(("converting", 0))
        );
        assert_eq!(
            single_conversion_status("completed", 0),
            Some(("finished", 100))
        );
        assert_eq!(single_conversion_status("failed", 0), Some(("failed", 0)));
        assert_eq!(
            single_conversion_status("cancelled", 0),
            Some(("conversionCancelled", 0))
        );
        assert_eq!(single_conversion_status("completed", 1), None);
        assert_eq!(single_conversion_status("idle", 0), None);
    }

    #[test]
    fn direct_slicer_action_requires_completed_matching_installed_oem_receipt() {
        let valid = json!({
            "phase":"completed","installed_oem":true,"output":"/qa/converted.3mf",
            "result":{"file":"/qa/converted.3mf","engine":{"ok":true}}
        });
        assert!(single_conversion_can_open_slicer(&valid));
        for phase in ["idle", "running", "failed", "cancelled"] {
            let mut invalid = valid.clone();
            invalid["phase"] = json!(phase);
            assert!(!single_conversion_can_open_slicer(&invalid));
        }
        for (field, value) in [
            ("installed_oem", json!(false)),
            ("output", json!("/qa/other.3mf")),
            ("output", json!(null)),
            ("output", json!("")),
        ] {
            let mut invalid = valid.clone();
            invalid[field] = value;
            assert!(!single_conversion_can_open_slicer(&invalid));
        }
        let mut invalid = valid;
        invalid["result"]["engine"]["ok"] = json!(false);
        assert!(!single_conversion_can_open_slicer(&invalid));
    }

    #[test]
    fn direct_receipt_uses_real_engine_fields_without_fabricated_geometry() {
        let status = json!({
            "phase":"completed","printer":"X-Plus 5","nozzle":"0.4",
            "result":{"file":"/qa/converted.3mf","engine":{
                "ok":true,"removed":3,"preserved":["brim_width","layer_height","wall_loops"],
                "slots":[{"type":"PLA","color":"#FF0000"}]
            }}
        });
        for locale in [Locale::En, Locale::He] {
            let lines = single_conversion_lines(locale, &status);
            assert!(lines.iter().any(|s| s == "converted.3mf"));
            assert!(lines.iter().any(|s| s.contains("X-Plus 5")));
            assert!(lines.contains(&format!("{}: 3", label(locale, "cacheRemoved"))));
            assert!(lines.contains(&format!("{}: 3", label(locale, "parameters"))));
            assert!(!lines
                .iter()
                .any(|s| s.starts_with(&label(locale, "triangles"))));
        }
        let failed = json!({"phase":"failed","result":{"engine":{"error":"invalid input"},"file":"/qa/old.3mf","exit_code":1}});
        let lines = single_conversion_lines(Locale::En, &failed);
        assert!(lines.iter().any(|s| s == "invalid input"));
        assert!(!lines.iter().any(|s| s.contains("old.3mf")));
    }
}

// Stable runBatch distinguishes partial success from total failure and gives
// batch-level errors precedence over per-target counts.
fn batch_terminal_activity(locale: Locale, batch: &Value) -> Option<(&'static str, String)> {
    match batch["phase"].as_str()? {
        "completed" | "failed" => {}
        _ => return None,
    }
    if let Some(error) = batch["error"].as_str().filter(|s| !s.is_empty()) {
        return Some(("convertError", error.to_owned()));
    }
    if batch["phase"] != "completed" || batch["completed"].as_u64()? == 0 {
        return None;
    }
    let successes = batch["successes"].as_u64()?;
    let failures = batch["failures"].as_u64()?;
    if successes == 0 {
        return Some(("failed", label(locale, "failedHint")));
    }
    let key = if failures == 0 {
        "finished"
    } else {
        "partialFinished"
    };
    let detail = label(locale, "finishedHint")
        .replace("{success}", &successes.to_string())
        .replace("{failed}", &failures.to_string());
    Some((key, detail))
}

// Queue and target changes reset the activity message without necessarily
// clearing the retained Registry batch. Do not resurrect its old title.
fn visible_batch_terminal_activity(
    locale: Locale,
    batch: &Value,
    last_message: &str,
) -> Option<(&'static str, String)> {
    if last_message.starts_with("No UI action yet") {
        return None;
    }
    batch_terminal_activity(locale, batch)
}

#[cfg(test)]
mod batch_terminal_activity_tests {
    use super::{
        batch_terminal_activity, label, visible_batch_terminal_activity, Locale, IDLE_MESSAGE,
    };
    use serde_json::json;

    #[test]
    fn reset_message_hides_old_batch_activity_without_clearing_results() {
        for locale in [Locale::En, Locale::He] {
            let batch = json!({"phase":"completed","completed":1,
                "successes":2,"failures":1});
            assert_eq!(
                visible_batch_terminal_activity(locale, &batch, "batch.start: accepted")
                    .map(|(key, _)| key),
                Some("partialFinished")
            );
            assert!(visible_batch_terminal_activity(locale, &batch, IDLE_MESSAGE).is_none());
            assert_eq!(batch["successes"], 2);
        }
    }

    #[test]
    fn terminal_activity_matches_stable_bilingual_outcomes() {
        for locale in [Locale::En, Locale::He] {
            for (successes, failures, key) in [
                (3, 0, "finished"),
                (2, 1, "partialFinished"),
                (0, 3, "failed"),
            ] {
                let batch = json!({"phase":"completed","completed":1,
                    "successes":successes,"failures":failures});
                let (actual, detail) = batch_terminal_activity(locale, &batch).unwrap();
                assert_eq!(actual, key);
                let expected = if successes == 0 {
                    label(locale, "failedHint")
                } else {
                    label(locale, "finishedHint")
                        .replace("{success}", &successes.to_string())
                        .replace("{failed}", &failures.to_string())
                };
                assert_eq!(detail, expected);
            }
            let error = json!({"phase":"failed","completed":1,"successes":2,
                "failures":1,"error":"source changed"});
            assert_eq!(
                batch_terminal_activity(locale, &error),
                Some(("convertError", "source changed".to_owned()))
            );
            assert!(batch_terminal_activity(locale, &json!({"phase":"running"})).is_none());
            assert!(batch_terminal_activity(locale, &json!({"phase":"cancelled"})).is_none());
        }
    }
}

pub(super) fn render_window(
    view: &mut SliceBridgeWindow,
    _window: &mut Window,
    cx: &mut Context<SliceBridgeWindow>,
) -> impl IntoElement {
    let locale = view.locale;
    let rtl = locale.rtl();
    let status = view.commands.snapshot();
    let display_files = queue_display_paths(&status, view.suppressed_source.as_deref());
    // Both staged files and the lone directly selected 3MF are removable.
    // The Registry handles either without ever deleting a source file.
    let file_count = display_files.len();
    let phase = status["phase"].as_str().unwrap_or("idle");
    let result = status["result"].clone();
    let batch = status["batch"].clone();
    let batch_phase = batch["phase"].as_str().unwrap_or("idle");
    let batch_total = batch["total"].as_u64().unwrap_or(0);
    let batch_completed = batch["completed"].as_u64().unwrap_or(0);
    let batch_failures = batch["failures"].as_u64().unwrap_or(0);
    let single_status = single_conversion_status(phase, batch_total);
    let batch_percent = single_status.map_or_else(
        || batch["progress_percent"].as_u64().unwrap_or(0).min(100),
        |(_, percent)| percent,
    );
    let running = phase == "running" || batch_phase == "running";

    let brand = line(rtl)
        .items_center()
        .gap_3()
        .child(
            img(brand_mark())
                .w(px(35.))
                .h(px(35.))
                .object_fit(ObjectFit::Contain),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().text_sm().text_color(rgb(INK)).child("SliceBridge"))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child(label(locale, "brandTagline")),
                ),
        );

    // Locked like the stable app: enabled only while Registry developer mode is an explicit On.
    let integrations = Button::new("integrations")
        .disabled(!view.integrations_developer)
        .label(label(locale, "makerworldSetup"));
    let integrations = if view.integrations_developer {
        integrations
    } else {
        integrations.tooltip(label(locale, "makerworldLocked"))
    };
    let integrations =
        integrations.on_click(cx.listener(|this, _, _, cx| this.open_integrations(cx)));

    let topbar = line(rtl)
        .h(px(56.))
        .px_5()
        .items_center()
        .justify_between()
        .bg(rgb(WHITE))
        .border_b_1()
        .border_color(rgb(STROKE))
        .child(brand)
        .child(
            line(rtl)
                .items_center()
                .gap_2()
                .child(
                    Button::new("my-printers")
                        .disabled(running || view.printers_cards.is_empty())
                        .label(if rtl {
                            "המדפסות שלי"
                        } else {
                            "My printers"
                        })
                        .on_click(
                            cx.listener(|this, _, window, cx| this.open_printers(window, cx)),
                        ),
                )
                .child(
                    Button::new("settings")
                        .disabled(running)
                        .label(label(locale, "settings"))
                        .on_click(cx.listener(|this, _, _, cx| this.open_settings(cx))),
                )
                .child(integrations)
                .child(
                    Button::new("about")
                        .label(label(locale, "aboutOpen"))
                        .on_click(cx.listener(|this, _, _, cx| this.open_about(cx))),
                )
                .child(
                    line(false)
                        .gap_1()
                        .bg(rgb(0xEDF1F0))
                        .rounded_md()
                        .p_1()
                        .child({
                            let button =
                                Button::new("locale-he")
                                    .label("עברית")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.set_locale(Locale::He, window, cx)
                                    }));
                            if locale == Locale::He {
                                button.primary()
                            } else {
                                button
                            }
                        })
                        .child({
                            let button =
                                Button::new("locale-en").label("EN").on_click(cx.listener(
                                    |this, _, window, cx| this.set_locale(Locale::En, window, cx),
                                ));
                            if locale == Locale::En {
                                button.primary()
                            } else {
                                button
                            }
                        }),
                ),
        );

    let sectionbar = line(rtl)
        .h(px(81.))
        .px_5()
        .items_center()
        .justify_between()
        .child(
            align_text(div().flex().flex_col().gap_1(), rtl)
                .child(
                    div()
                        .text_xl()
                        .text_color(rgb(INK))
                        .child(label(locale, "workspaceTitle")),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(MUTED))
                        .child(label(locale, "workspaceSubtitle")),
                ),
        )
        .child(
            line(rtl)
                .gap_2()
                .items_center()
                .child(div().w(px(7.)).h(px(7.)).rounded_full().bg(rgb(0x2DA078)))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child(label(locale, "localOnly")),
                ),
        );

    let mut queue_items = div()
        .id("sb-source-queue-list")
        .flex_1()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .px_3();
    // main/native/frontend/dist/app.js renderQueue hides an empty fileList.
    // Keep the source list empty as well; only the drop zone and footnote remain.
    for path in display_files.iter() {
        let remove_path = path.clone();
        queue_items = queue_items.child(
            line(rtl)
                .items_center()
                .gap_3()
                .py_2()
                .border_b_1()
                .border_color(rgb(0xEDF1EF))
                .child({
                    // Mirrors app.js renderQueue: only an exact high-confidence MakerWorld origin reads as MW.
                    let verified = view.makerworld_verified(path);
                    div()
                        .w(px(34.))
                        .h(px(34.))
                        .rounded_md()
                        .bg(rgb(if verified { 0xDFF6EE } else { 0xEBF4EE }))
                        .border_1()
                        .border_color(rgb(if verified { 0xA9E5D0 } else { 0xEBF4EE }))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .text_color(rgb(if verified { INK } else { BRAND }))
                        .child(if verified { "MW" } else { "3MF" })
                })
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(INK))
                                .child(short_path(&filename(path), 48)),
                        )
                        .child(
                            div().text_xs().text_color(rgb(MUTED)).child(short_path(
                                &view
                                    .source_subtitles
                                    .get(path)
                                    .cloned()
                                    .unwrap_or_else(|| source_queue_subtitle(path, None)),
                                80,
                            )),
                        ),
                )
                // Go app.js renderQueue exposes just the remove control on each
                // source row. source.select remains available in the Registry for
                // internal inspection, never as an extra user-facing button.
                .child(
                    Button::new(file_button_id("source-remove", path))
                        .disabled(running)
                        .label("×")
                        .tooltip(if rtl {
                            "הסר מהתור"
                        } else {
                            "Remove from queue"
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if snapshot_running(&this.commands.snapshot()) {
                                return;
                            }
                            this.run("batch.remove", json!({"path":remove_path.clone()}), cx);
                        })),
                ),
        );
    }

    let queue_panel = panel()
        .flex_1()
        .flex()
        .flex_col()
        .child(
            line(rtl)
                .items_center()
                .justify_between()
                .h(px(51.))
                .px_4()
                .border_b_1()
                .border_color(rgb(0xEBEFED))
                .child(
                    line(rtl)
                        .items_center()
                        .gap_2()
                        .child(heading("01", label(locale, "queueTitle"), rtl))
                        .child(
                            div()
                                .rounded_full()
                                .bg(rgb(0xEEF1F0))
                                .px_2()
                                .text_xs()
                                .text_color(rgb(MUTED))
                                .child(file_count.to_string()),
                        ),
                )
                .child(
                    Button::new("clear-source-queue")
                        .disabled(running || file_count == 0)
                        .label(label(locale, "clear"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.run("batch.clear", json!({}), cx);
                        })),
                ),
        )
        .child(
            line(rtl)
                .p_3()
                .gap_2()
                .child(
                    Button::new("add-source-files")
                        .disabled(running)
                        .primary()
                        .label(format!("＋ {}", label(locale, "addFiles")))
                        .on_click(cx.listener(|this, _, _, cx| this.choose_batch_sources(cx))),
                )
                .child(
                    Button::new("add-source-folder")
                        .disabled(running)
                        .label(format!("▤ {}", label(locale, "addFolder")))
                        .on_click(cx.listener(|this, _, _, cx| this.choose_source_folder(cx))),
                ),
        )
        .child(
            div()
                .mx_3()
                .mb_3()
                .rounded_md()
                .border_1()
                .border_color(rgb(0xA7C7BC))
                .bg(rgb(0xF6FAF8))
                .p_3()
                .text_sm()
                .text_color(rgb(MUTED))
                .child(label(locale, "dropHint")),
        )
        .child(queue_items)
        .child(
            div()
                .px_4()
                .py_2()
                .bg(rgb(0xFCFDFC))
                .border_t_1()
                .border_color(rgb(0xF0F2F0))
                .text_xs()
                .text_color(rgb(MUTED))
                .child(label(locale, "queueFootnote")),
        );

    let mut targets = div().flex().flex_col().gap_2().px_3().py_2();
    // The stable app uses the "My printers" library and installed OEM resolver.
    // Until that is ported, these only select targets supported by this Rust Registry.
    let ready_rows = desktop_printer_picker::selected_ready_legacy_rows(
        &view.printers_saved,
        &view.ready_oem_targets,
    );
    for &(id, title) in &ready_rows {
        let selected = view.selected_batch_targets.contains(id);
        targets = targets.child(
            line(rtl)
                .items_center()
                .gap_3()
                .p_2()
                .rounded_md()
                .bg(rgb(if selected { LIGHT_BRAND } else { WHITE }))
                .child(
                    Button::new(format!("target-{id}"))
                        .disabled(running)
                        .label(if selected { "☑" } else { "☐" })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_batch_target(id, cx);
                        })),
                )
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_sm().text_color(rgb(INK)).child(title))
                        .child(div().text_xs().text_color(rgb(MUTED)).child(if selected {
                            let saved = view.settings_loaded["printers"][id]["nozzle"]
                                .as_str()
                                .unwrap_or("auto");
                            if saved == "auto" {
                                "OEM · auto".to_string()
                            } else {
                                format!("OEM · {saved} mm")
                            }
                        } else {
                            "—".to_string()
                        })),
                ),
        );
    }
    if empty_target_notice_visible(&ready_rows, &view.selected_batch_targets) {
        targets = targets.child(
            div()
                .p_3()
                .text_sm()
                .text_color(rgb(MUTED))
                .child(empty_target_notice_text(rtl)),
        );
    }
    let all_ready_checked = !ready_rows.is_empty()
        && ready_rows
            .iter()
            .all(|(id, _)| view.selected_batch_targets.contains(*id));
    let targets_panel = panel()
        .h(px(230.))
        .flex()
        .flex_col()
        .child(
            line(rtl)
                .items_center()
                .justify_between()
                .h(px(50.))
                .px_4()
                .border_b_1()
                .border_color(rgb(0xEBEFED))
                .child(heading("02", label(locale, "targetsTitle"), rtl))
                .child(
                    Button::new("select-all-printers")
                        .disabled(running || ready_rows.is_empty())
                        .label(label(
                            locale,
                            if all_ready_checked {
                                "deselectAll"
                            } else {
                                "selectAll"
                            },
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.select_all_batch_targets(cx);
                        })),
                ),
        )
        .child(targets);

    let status_result = if let Some((key, _)) = single_status {
        label(locale, key)
    } else if batch_total > 0 {
        if batch_failures > 0 {
            format!(
                "{batch_completed}/{batch_total} · {batch_phase} · {batch_failures} {}",
                label(locale, "summaryFailure")
            )
        } else {
            format!("{batch_completed}/{batch_total} · {batch_phase}")
        }
    } else if phase == "completed" {
        label(locale, "summarySuccess")
    } else if phase == "failed" {
        label(locale, "summaryFailure")
    } else {
        label(locale, "emptyTitle")
    };
    let mut results_title =
        line(rtl)
            .items_center()
            .gap_2()
            .child(heading("03", label(locale, "resultsTitle"), rtl));
    if let Some((passed, failed)) = batch["items"].as_array().map(|items| batch_totals(items)) {
        results_title = results_title
            .child(
                div()
                    .rounded_full()
                    .bg(rgb(0xEEF1F0))
                    .px_2()
                    .text_xs()
                    .text_color(rgb(BRAND))
                    .child(format!("✓ {passed}")),
            )
            .child(
                div()
                    .rounded_full()
                    .bg(rgb(0xEEF1F0))
                    .px_2()
                    .text_xs()
                    .text_color(rgb(RED))
                    .child(format!("× {failed}")),
            );
    }
    let target_nozzle_label = format!("{} {}", label(locale, "target"), label(locale, "nozzle"));
    let mut results_content = div()
        .id("sb-results-scroll")
        .flex_1()
        .overflow_y_scroll()
        .p_4()
        .flex()
        .flex_col()
        .gap_3();

    if let Some(items) = batch["items"].as_array().filter(|_| batch_total > 0) {
        for (idx, item) in items.iter().enumerate() {
            let name = item["source"]
                .as_str()
                .map(filename)
                .unwrap_or_else(|| format!("#{idx}"));
            let phase = item["phase"].as_str().unwrap_or("queued");
            let message = receipt_error(&item["receipt"]);
            let message = if message.is_empty() {
                item["error"].as_str().unwrap_or("").to_owned()
            } else {
                message
            };
            let (succeeded, finished) = result_counts(item);
            let mut name_row = line(rtl)
                .items_center()
                .justify_between()
                .gap_2()
                .child(div().text_sm().text_color(rgb(INK)).child(name));
            if finished != 0 {
                name_row = name_row.child(
                    div()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child(format!("{succeeded} / {finished}")),
                );
            }
            let mut file_report = div()
                .border_b_1()
                .border_color(rgb(STROKE))
                .pb_3()
                .flex()
                .flex_col()
                .gap_1()
                .child(name_row)
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child(phase.to_string()),
                );
            if let Some((_, assumed)) = source_nozzle_facts(item) {
                // Go .source-metrics: one flexible row of rounded, quiet chips
                // in source / materials / objects / plates order, HE/RTL-aware.
                let mut metrics = line(rtl)
                    .flex_wrap()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .bg(rgb(0xFCFDFC));
                for value in source_metric_labels(locale, item) {
                    metrics = metrics.child(align_text(
                        div()
                            .text_xs()
                            .text_color(rgb(0x62776E))
                            .bg(rgb(0xEEF2F0))
                            .rounded_md()
                            .px_2()
                            .py_1()
                            .child(value),
                        rtl,
                    ));
                }
                file_report = file_report.child(metrics);
                if assumed {
                    file_report =
                        file_report.child(caption(label(locale, "sourceAssumed"), INK, rtl));
                }
            }
            let item_source = item["source"].as_str().map(str::to_owned);
            if let Some(targets) = item["targets"].as_array() {
                for target in targets {
                    let id = target["target"].as_str().unwrap_or("unknown");
                    let state = target["phase"].as_str().unwrap_or("queued");
                    let receipt = &target["receipt"];
                    let (status_text, status_color) = match state {
                        "completed" => (label(locale, "summarySuccess"), BRAND),
                        "failed" => (label(locale, "summaryFailure"), RED),
                        other => (other.to_string(), MUTED),
                    };
                    let mut target_report = div().flex().flex_col().gap_1().child(
                        line(rtl)
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(INK))
                                    .child(target_display_name(&ready_rows, id)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(status_color))
                                    .child(status_text),
                            ),
                    );
                    if let Some(output) = completed_output_name(state, receipt, &target["output"]) {
                        target_report = target_report.child(caption(output, MUTED, rtl));
                    }
                    if let Some(detail) = completed_target_detail(receipt, &target_nozzle_label) {
                        target_report = target_report.child(caption(detail, MUTED, rtl));
                    }
                    for metric in completed_target_metrics(locale, receipt) {
                        target_report = target_report.child(caption(metric, MUTED, rtl));
                    }
                    let error = receipt_error(receipt);
                    if !error.is_empty() {
                        target_report = target_report.child(caption(error, RED, rtl));
                    }
                    if state == "completed" {
                        if nozzle_was_adapted(state, receipt) {
                            target_report = target_report.child(caption(
                                label(locale, "switchedNozzle"),
                                INK,
                                rtl,
                            ));
                        }
                        if let Some(colors) = result_filament_row(locale, item, rtl) {
                            target_report = target_report.child(colors);
                        }
                        if let (Some(source), Some(target_id)) =
                            (item_source.as_ref(), target["target"].as_str())
                        {
                            target_report = target_report.child(open_slicer_button(
                                format!("open-slicer-{idx}-{target_id}"),
                                locale,
                                running,
                                source.clone(),
                                target_id.to_owned(),
                                cx,
                            ));
                        }
                    }
                    file_report = file_report.child(target_report);
                }
            } else {
                // Single-target items keep their target and receipt on the batch itself.
                let receipt = &item["receipt"];
                if let Some(id) = batch["target"].as_str() {
                    let (status_text, status_color) = match phase {
                        "completed" => (label(locale, "summarySuccess"), BRAND),
                        "failed" => (label(locale, "summaryFailure"), RED),
                        other => (other.to_string(), MUTED),
                    };
                    file_report = file_report.child(
                        line(rtl)
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(rgb(INK))
                                    .child(target_display_name(&ready_rows, id)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(status_color))
                                    .child(status_text),
                            ),
                    );
                    if phase == "completed" {
                        if let Some(source) = item_source.as_ref() {
                            file_report = file_report.child(open_slicer_button(
                                format!("open-slicer-{idx}-{id}"),
                                locale,
                                running,
                                source.clone(),
                                id.to_owned(),
                                cx,
                            ));
                        }
                    }
                }
                if let Some(output) = completed_output_name(phase, receipt, &item["output"]) {
                    file_report = file_report.child(caption(output, MUTED, rtl));
                }
                if let Some(detail) = completed_target_detail(receipt, &target_nozzle_label) {
                    file_report = file_report.child(caption(detail, MUTED, rtl));
                }
                for metric in completed_target_metrics(locale, receipt) {
                    file_report = file_report.child(caption(metric, MUTED, rtl));
                }
                if phase == "completed" {
                    if nozzle_was_adapted(phase, receipt) {
                        file_report =
                            file_report.child(caption(label(locale, "switchedNozzle"), INK, rtl));
                    }
                    if let Some(colors) = result_filament_row(locale, item, rtl) {
                        file_report = file_report.child(colors);
                    }
                }
            }
            if !message.is_empty() {
                file_report =
                    file_report.child(div().text_xs().text_color(rgb(RED)).child(message));
            }
            results_content = results_content.child(file_report);
        }
    } else if single_status.is_none() {
        results_content = results_content.child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .child(div().text_xl().text_color(rgb(BRAND)).child("↗"))
                .child(
                    div()
                        .text_lg()
                        .text_color(rgb(INK))
                        .child(label(locale, "emptyTitle")),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(MUTED))
                        .child(label(locale, "emptyDescription")),
                ),
        );
    } else {
        let mut report = div()
            .rounded_md()
            .bg(rgb(PANEL_MUTED))
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .child(caption(
                label(locale, single_status.map_or("emptyTitle", |(key, _)| key)),
                if phase == "failed" { RED } else { INK },
                rtl,
            ));
        for detail in single_conversion_lines(locale, &status) {
            report = report.child(caption(detail, MUTED, rtl));
        }
        if phase == "completed" {
            let item = json!({"source_summary":{"filaments":result["engine"]["slots"]}});
            if let Some(colors) = result_filament_row(locale, &item, rtl) {
                report = report.child(colors);
            }
        }
        if single_conversion_can_open_slicer(&status) {
            report = report.child(
                Button::new("open-direct-result-slicer")
                    .disabled(running)
                    .label(label(locale, "openSlicer"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.run("slicer.open_selected", json!({}), cx);
                    })),
            );
        }
        results_content = results_content.child(report);
    }

    let result_panel = panel()
        .flex_1()
        .h_full()
        .flex()
        .flex_col()
        .child(
            line(rtl)
                .items_center()
                .justify_between()
                .h(px(51.))
                .px_4()
                .border_b_1()
                .border_color(rgb(0xEBEFED))
                .child(results_title)
                .child(
                    Button::new("clear-results")
                        .disabled(running || (result.is_null() && batch_total == 0))
                        .label(label(locale, "clearResults"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.run("results.clear", json!({}), cx);
                        })),
                ),
        )
        .child(results_content);

    let left_column = div()
        .w(px(370.))
        .h_full()
        .flex()
        .flex_col()
        .gap_3()
        .child(queue_panel)
        .child(targets_panel);

    let workspace = line(rtl)
        .id("sb-main-workspace")
        .flex_1()
        .min_h(px(0.))
        .px_5()
        .pb_4()
        .gap_3()
        .child(left_column)
        .child(result_panel);

    let terminal_activity = visible_batch_terminal_activity(locale, &batch, &view.last_message);
    let activity_text = if running {
        label(locale, "converting")
    } else if let Some((key, _)) = single_status {
        label(locale, key)
    } else if let Some((key, _)) = &terminal_activity {
        label(locale, key)
    } else if file_count > 0
        && ready_rows
            .iter()
            .any(|(id, _)| view.selected_batch_targets.contains(*id))
    {
        label(locale, "ready")
    } else {
        label(locale, "idle")
    };
    let selected_printers = selected_ready_count(&ready_rows, &view.selected_batch_targets);
    // While converting, Go shows the live file, not the last UI message; last_message would be
    // the raw batch.start reply, which is not a progress line.
    let activity_detail = if let Some((key, _)) = single_status {
        if phase == "completed" {
            label(locale, "finishedHint")
                .replace("{success}", "1")
                .replace("{failed}", "0")
        } else if phase == "failed" {
            label(locale, "failedHint")
        } else {
            label(locale, key)
        }
    } else if running {
        converting_detail_text(locale, &batch)
    } else if let Some((_, detail)) =
        terminal_activity.filter(|_| view.last_message.starts_with("batch.start: "))
    {
        // Replace only the obsolete start acknowledgement, not later errors
        // or an explicit reset of the activity line.
        detail
    } else {
        activity_detail_text(locale, &view.last_message, file_count, selected_printers)
    };

    let actionbar = line(rtl)
        .h(px(76.))
        .px_5()
        .justify_between()
        .items_center()
        .bg(rgb(WHITE))
        .border_t_1()
        .border_color(rgb(STROKE))
        .child(
            line(rtl)
                .items_center()
                .gap_3()
                .child(div().w(px(10.)).h(px(10.)).rounded_full().bg(rgb(BRAND)))
                .child(
                    align_text(div().flex().flex_col().gap_1(), rtl)
                        .child(div().text_sm().text_color(rgb(INK)).child(activity_text))
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(MUTED))
                                .child(activity_detail),
                        ),
                ),
        )
        .child(
            line(rtl)
                .gap_3()
                .items_center()
                .child(
                    Button::new("output-folder")
                        .disabled(output_folder(&status).is_none())
                        .label(label(locale, "openFolder"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.open_output_folder(cx);
                        })),
                )
                .child(
                    Button::new("convert-main")
                        .disabled(
                            running
                                || file_count == 0
                                || !ready_rows
                                    .iter()
                                    .any(|(id, _)| view.selected_batch_targets.contains(*id)),
                        )
                        .primary()
                        .label(label(locale, "convert"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.start_batch(cx);
                        })),
                ),
        );

    // Exact stable element order: actionbar, original 91px brand banner,
    // then a separate 49px conversion-progress row (not a status strip).
    let brand_banner = div()
        .id("sb-brand-banner")
        .relative()
        .w_full()
        .h(px(91.))
        .flex_none()
        .overflow_hidden()
        .bg(rgb(0x0E3D36))
        .border_t_1()
        .border_color(rgb(0x256C59))
        .child(
            div()
                .absolute()
                .right_0()
                .top_0()
                .h_full()
                .w(relative(0.78))
                .child(
                    img(original_banner())
                        .size_full()
                        .object_fit(ObjectFit::Cover),
                ),
        )
        .child(
            div()
                .relative()
                .flex()
                .flex_col()
                .justify_center()
                .h_full()
                .px_9()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(0xF2FFF9))
                        .child("DIFFERENT SLICERS."),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(0xF2FFF9))
                        .child("ONE SIMPLE WORKFLOW."),
                )
                .child(div().w(px(26.)).h(px(2.)).bg(rgb(0xA7F3D0)))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(0xDEEEE8))
                        .child("SliceBridge makes your 3D printing workflow more open, flexible, and connected."),
                ),
        );

    let progress = div()
        .id("sb-conversion-progress")
        .h(px(49.))
        .flex_none()
        .px_5()
        .py_2()
        .flex()
        .flex_col()
        .justify_center()
        .gap_2()
        .bg(rgb(0xF9FFFB))
        .border_t_1()
        .border_color(rgb(0xB9D9CA))
        .child(
            line(false)
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(0x426959))
                        .child(status_result),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(INK))
                        .child(format!("{batch_percent}%")),
                ),
        )
        .child(
            div()
                .w_full()
                .h(px(7.))
                .rounded_full()
                .bg(rgb(0xD9EEE5))
                .child(
                    div()
                        .w(relative(batch_percent as f32 / 100.0))
                        .h_full()
                        .rounded_full()
                        .bg(rgb(BRAND)),
                ),
        );

    let mut root = div()
        .id("slicebridge-workspace")
        .track_focus(&view.focus_handle)
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .bg(rgb(BG))
        .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
            if event.is_held {
                return;
            }
            let shortcut = original_workspace_shortcut(
                &event.keystroke,
                this.settings_open || this.settings_recovery_pending,
                snapshot_running(&this.commands.snapshot()),
            );
            match shortcut {
                Some(WorkspaceShortcut::AddFiles) => {
                    cx.stop_propagation();
                    this.choose_batch_sources(cx);
                }
                Some(WorkspaceShortcut::AddFolder) => {
                    cx.stop_propagation();
                    this.choose_source_folder(cx);
                }
                Some(WorkspaceShortcut::Settings) => {
                    cx.stop_propagation();
                    this.open_settings(cx);
                }
                None => {}
            }
        }))
        .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
            this.handle_dropped_paths(paths.paths().to_vec(), cx);
        }))
        .child(topbar)
        .child(sectionbar)
        .child(workspace)
        .child(actionbar)
        .child(brand_banner)
        .child(progress);
    if view.printers_open {
        root = root.child(view.render_printers(cx));
    }
    if view.settings_open {
        root = root.child(view.render_settings(cx));
    }
    if view.settings_recovery_pending {
        root = root.child(view.render_settings_recovery(cx));
    }
    if view.about_open {
        root = root.child(render_about(view, cx));
    }
    if view.integrations_open {
        root = root.child(render_integrations(view, cx));
    }
    root
}

// Mirrors index.html #updateNotice and app.js renderUpdates: one status line, at most one link,
// and a dismiss control. Nothing shows until a deliberate check or a link attempt produces state.
fn render_update_notice(
    view: &SliceBridgeWindow,
    cx: &mut Context<SliceBridgeWindow>,
) -> Option<Div> {
    let locale = view.locale;
    let rtl = locale.rtl();
    let update = &view.update;
    let (text, failed, action) = if update.checking {
        (label(locale, "checkingUpdates"), false, None)
    } else if !update.error.is_empty() {
        (
            format!("{}: {}", label(locale, "updateError"), update.error),
            true,
            None,
        )
    } else if let Some(data) = &update.data {
        let notice = update_notice_for(data);
        (
            label(locale, notice.message_key).replace("{v}", &notice.version),
            false,
            notice.action,
        )
    } else {
        return None;
    };

    let mut row = line(rtl).items_center().gap_2().child(
        div()
            .flex_1()
            .text_xs()
            .text_color(if failed { rgb(RED) } else { rgb(INK) })
            .child(text),
    );
    if let Some(action) = action {
        row = row.child(
            Button::new("update-action")
                .label(label(locale, action.label_key()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_update_action(action.clone(), cx);
                })),
        );
    }
    Some(
        row.child(
            Button::new("dismiss-update")
                .label("×")
                .tooltip(label(locale, "dismiss"))
                .on_click(cx.listener(|this, _, _, cx| this.dismiss_update_notice(cx))),
        ),
    )
}

// Mirrors index.html #aboutDialog and about.js: same copy, sections and order. Developer mode
// toggles natively, and the source/releases links open the pinned GitHub URLs on click.
fn render_about(view: &SliceBridgeWindow, cx: &mut Context<SliceBridgeWindow>) -> impl IntoElement {
    let locale = view.locale;
    let rtl = locale.rtl();
    let shown = view.about_document;
    let version = format!("v{ABOUT_INSTALLED_VERSION}");
    let developer_state = label(
        locale,
        if view.about_developer_mode {
            "aboutDevOn"
        } else {
            "aboutDevOff"
        },
    );

    let header = line(rtl)
        .items_center()
        .justify_between()
        .px_5()
        .py_4()
        .border_b_1()
        .border_color(rgb(0xEBEFED))
        .child(
            align_text(div().flex().flex_col().gap_1(), rtl)
                .child(
                    div()
                        .text_lg()
                        .text_color(rgb(INK))
                        .child(label(locale, "aboutTitle")),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child(label(locale, "aboutSubtitle")),
                ),
        )
        .child(
            Button::new("close-about-x")
                .label("×")
                .on_click(cx.listener(|this, _, _, cx| this.close_about(cx))),
        );

    let identity = line(rtl)
        .items_center()
        .gap_3()
        .child(
            img(brand_mark())
                .w(px(50.))
                .h(px(50.))
                .object_fit(ObjectFit::Contain),
        )
        .child(div().text_sm().text_color(rgb(INK)).child("SliceBridge"));

    // Same placement as index.html: the check button sits in the version row, and its notice below.
    let check_button = Button::new("check-updates")
        .disabled(view.update.checking)
        .label(label(locale, "checkUpdates"))
        .on_click(cx.listener(|this, _, _, cx| this.check_for_updates(cx)));
    let version_row = line(rtl)
        .items_center()
        .justify_between()
        .gap_3()
        .child(
            align_text(div().flex().flex_col().gap_1(), rtl)
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(INK))
                        .child(label(locale, "aboutVersion")),
                )
                .child(div().text_sm().text_color(rgb(MUTED)).child(version)),
        )
        .child(check_button);
    let mut version_card = panel().p_4().flex().flex_col().gap_2().child(version_row);
    if let Some(notice) = render_update_notice(view, cx) {
        version_card = version_card.child(notice);
    }
    if view.update.link_error {
        version_card = version_card.child(
            div()
                .text_xs()
                .text_color(rgb(RED))
                .child(label(locale, "aboutLinkError")),
        );
    }

    let mut developer_card = panel().p_4().flex().flex_col().gap_2().child(
        line(rtl)
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                align_text(div().flex().flex_col().gap_1(), rtl)
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(INK))
                            .child(label(locale, "aboutDevTitle")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child(label(locale, "aboutDevWarning")),
                    ),
            )
            .child(
                Button::new("about-developer-toggle")
                    .label(format!(
                        "{} · {}",
                        label(locale, "aboutDevButton"),
                        developer_state
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_about_developer_mode(cx);
                    })),
            ),
    );
    if view.about_developer_error {
        developer_card = developer_card.child(
            div()
                .text_xs()
                .text_color(rgb(RED))
                .child(label(locale, "aboutDevError")),
        );
    }

    let mut license_card = panel()
        .p_4()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .text_sm()
                .text_color(rgb(INK))
                .child(label(locale, "aboutLicense")),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(MUTED))
                .child(label(locale, "aboutLicenseSummary")),
        )
        .child(
            div()
                .text_sm()
                .text_color(rgb(INK))
                .child(label(locale, "aboutCredits")),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(MUTED))
                .child(label(locale, "aboutCreditBl")),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(MUTED))
                .child(label(locale, "aboutCreditWails")),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(MUTED))
                .child(label(locale, "aboutCreditVendor")),
        )
        .child(
            line(rtl)
                .gap_2()
                .child(
                    Button::new("about-license-document")
                        .label(label(
                            locale,
                            if shown == Some(AboutDocument::License) {
                                "aboutHideDocument"
                            } else {
                                "aboutFullLicense"
                            },
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_about_document(AboutDocument::License, cx);
                        })),
                )
                .child(
                    Button::new("about-credits-document")
                        .label(label(
                            locale,
                            if shown == Some(AboutDocument::Credits) {
                                "aboutHideDocument"
                            } else {
                                "aboutFullCredits"
                            },
                        ))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.toggle_about_document(AboutDocument::Credits, cx);
                        })),
                ),
        );
    if let Some(document) = shown {
        let mut text = div()
            .id("about-legal-document")
            .max_h(px(260.))
            .overflow_y_scroll()
            .p_3()
            .rounded_md()
            .bg(rgb(PANEL_MUTED))
            .flex()
            .flex_col();
        for text_line in document.text().lines() {
            let text_line = if text_line.is_empty() { " " } else { text_line };
            text = text.child(
                div()
                    .text_xs()
                    .text_color(rgb(INK))
                    .child(text_line.to_string()),
            );
        }
        license_card = license_card.child(text);
    }

    let links = line(rtl)
        .gap_2()
        .child(
            Button::new("about-source")
                .label(label(locale, "aboutSource"))
                .on_click(cx.listener(|this, _, _, cx| this.open_about_link("source", cx))),
        )
        .child(
            Button::new("about-releases")
                .label(label(locale, "aboutReleases"))
                .on_click(cx.listener(|this, _, _, cx| this.open_about_link("releases", cx))),
        );

    let mut body = div()
        .id("about-scroll")
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scroll()
        .p_5()
        .flex()
        .flex_col()
        .gap_3()
        .child(identity)
        .child(version_card)
        .child(developer_card)
        .child(license_card)
        .child(links);
    if view.about_link_error {
        body = body.child(
            div()
                .text_xs()
                .text_color(rgb(RED))
                .child(label(locale, "aboutLinkError")),
        );
    }
    let body = body.child(
        div()
            .text_xs()
            .text_color(rgb(MUTED))
            .child(label(locale, "aboutOffline")),
    );

    let footer = line(rtl)
        .justify_end()
        .px_5()
        .py_3()
        .border_t_1()
        .border_color(rgb(STROKE))
        .child(
            Button::new("close-about")
                .primary()
                .label(label(locale, "aboutClose"))
                .on_click(cx.listener(|this, _, _, cx| this.close_about(cx))),
        );

    div()
        .id("aboutDialog")
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba(0x193F387F))
        .child(
            div()
                .id("aboutFrame")
                .w(px(760.))
                .max_w(relative(0.94))
                .h(relative(0.86))
                .bg(rgb(WHITE))
                .rounded_lg()
                .border_1()
                .border_color(rgb(STROKE))
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(header)
                .child(body)
                .child(footer),
        )
}

// One setup card, as index.html's .integration-step: number, title, hint. The active card gets the brand border.
fn setup_step(number: &str, title: String, hint: String, active: bool, rtl: bool) -> Div {
    panel()
        .p_4()
        .flex()
        .flex_col()
        .gap_3()
        .border_color(rgb(if active { BRAND } else { STROKE }))
        .child(heading(number, title, rtl))
        .child(align_text(
            div().text_xs().text_color(rgb(MUTED)).child(hint),
            rtl,
        ))
}

fn feedback_line(feedback: &Feedback, rtl: bool) -> Option<Div> {
    (!feedback.text.is_empty()).then(|| {
        align_text(
            div()
                .text_xs()
                .text_color(rgb(if feedback.error { RED } else { INK }))
                .child(feedback.text.clone()),
            rtl,
        )
    })
}

// Mirrors index.html #integrationsDialog and integrations.js: the same three steps, copy and order.
// Every browser action runs from an explicit click, and the topbar entry stays locked until developer
// mode is On. Step 1 reports link status only; no enable control exists until registration is ported.
fn render_integrations(
    view: &SliceBridgeWindow,
    cx: &mut Context<SliceBridgeWindow>,
) -> impl IntoElement {
    let locale = view.locale;
    let rtl = locale.rtl();
    let busy = view.integrations_busy;
    let browser = view.integrations_browser;
    let firefox = browser == BrowserChoice::Firefox;
    let active = active_setup_step(view.integrations_link, view.integrations_install_opened);
    let page = view.integrations_page.unwrap_or("");

    let header = line(rtl)
        .items_center()
        .justify_between()
        .px_5()
        .py_4()
        .border_b_1()
        .border_color(rgb(0xEBEFED))
        .child(
            align_text(div().flex().flex_col().gap_1(), rtl)
                .child(
                    div()
                        .text_lg()
                        .text_color(rgb(INK))
                        .child(label(locale, "integrationTitle")),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child(label(locale, "integrationHint")),
                ),
        )
        .child(
            Button::new("close-integrations-x")
                .label("×")
                .on_click(cx.listener(|this, _, _, cx| this.close_integrations(cx))),
        );

    let link = view.integrations_link;
    let step_one = setup_step(
        "01",
        label(locale, "stepOneTitle"),
        label(locale, "stepOneHint"),
        active == 1,
        rtl,
    )
    .child(align_text(
        div()
            .text_xs()
            .text_color(rgb(if link == LinkState::Error { RED } else { INK }))
            .child(label(locale, link.message_key())),
        rtl,
    ));

    let mut browser_row = line(rtl).gap_2();
    for choice in BrowserChoice::ALL {
        let button = Button::new(format!("integrations-browser-{}", choice.key()))
            .disabled(busy)
            .label(choice.display_name())
            .on_click(cx.listener(move |this, _, _, cx| {
                this.select_integrations_browser(choice, cx);
            }));
        browser_row = browser_row.child(if choice == browser {
            button.primary()
        } else {
            button
        });
    }

    let actions = line(rtl)
        .gap_2()
        .child(
            Button::new("integrations-prepare")
                .disabled(busy)
                .label(label(locale, "prepareExtension"))
                .on_click(cx.listener(|this, _, _, cx| this.prepare_integrations_extension(cx))),
        )
        .child(
            Button::new("integrations-open-manager")
                .disabled(busy)
                .label(label(locale, "openExtensionsPage"))
                .on_click(cx.listener(|this, _, _, cx| this.open_integrations_manager(cx))),
        );

    let (two, three) = if firefox {
        (
            "installInstructionTwoFirefox",
            "installInstructionThreeFirefox",
        )
    } else {
        ("installInstructionTwo", "installInstructionThree")
    };
    let instructions = div()
        .flex()
        .flex_col()
        .gap_1()
        .child(align_text(
            div().text_xs().text_color(rgb(INK)).child(format!(
                "1. {} {page}",
                label(locale, "installInstructionOne")
            )),
            rtl,
        ))
        .child(align_text(
            div()
                .text_xs()
                .text_color(rgb(INK))
                .child(format!("2. {}", label(locale, two))),
            rtl,
        ))
        .child(align_text(
            div()
                .text_xs()
                .text_color(rgb(INK))
                .child(format!("3. {}", label(locale, three))),
            rtl,
        ));

    let mut step_two = setup_step(
        "02",
        label(locale, "stepTwoTitle"),
        label(locale, "stepTwoHint"),
        active == 2,
        rtl,
    )
    .child(align_text(
        div()
            .text_xs()
            .text_color(rgb(MUTED))
            .child(label(locale, "browserLabel")),
        rtl,
    ))
    .child(browser_row)
    .child(actions)
    .child(instructions)
    .child(align_text(
        div()
            .text_xs()
            .text_color(rgb(MUTED))
            .child(label(locale, "storeNotPublished")),
        rtl,
    ))
    .child(align_text(
        div()
            .text_xs()
            .text_color(rgb(MUTED))
            .child(label(locale, "betaInstallInfo")),
        rtl,
    ));
    if firefox {
        step_two = step_two.child(align_text(
            div()
                .text_xs()
                .text_color(rgb(RED))
                .child(label(locale, "firefoxInstallWarning")),
            rtl,
        ));
    }
    if let Some(folder) = &view.integrations_folder {
        step_two = step_two.child(align_text(
            div()
                .text_xs()
                .text_color(rgb(INK))
                .child(format!("{} {folder}", label(locale, "folderPrepared"))),
            rtl,
        ));
    }
    if let Some(feedback) = feedback_line(&view.integrations_install, rtl) {
        step_two = step_two.child(feedback);
    }

    let mut modes = div().flex().flex_col().gap_2();
    for mode in LinkMode::ALL {
        let button = Button::new(format!("integrations-mode-{}", mode.key()))
            .disabled(busy)
            .label(label(locale, mode.title_key()))
            .on_click(cx.listener(move |this, _, _, cx| this.select_integrations_mode(mode, cx)));
        let button = if view.integrations_mode == Some(mode) {
            button.primary()
        } else {
            button
        };
        modes = modes.child(
            line(rtl)
                .items_center()
                .gap_3()
                .child(button)
                .child(align_text(
                    div()
                        .flex_1()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child(label(locale, mode.detail_key())),
                    rtl,
                )),
        );
    }

    let confirm = Button::new("integrations-confirm-mode")
        .primary()
        .disabled(busy || view.integrations_mode.is_none())
        .label(label(locale, "confirmInBrowser"))
        .on_click(cx.listener(|this, _, _, cx| this.open_integrations_mode(cx)));
    let mut step_three = setup_step(
        "03",
        label(locale, "stepThreeTitle"),
        label(locale, "stepThreeHint"),
        active == 3,
        rtl,
    )
    .child(modes)
    .child(confirm);
    if let Some(feedback) = feedback_line(&view.integrations_mode_feedback, rtl) {
        step_three = step_three.child(feedback);
    }

    let body = div()
        .id("integrations-scroll")
        .flex_1()
        .min_h(px(0.))
        .overflow_y_scroll()
        .p_5()
        .flex()
        .flex_col()
        .gap_3()
        .child(step_one)
        .child(step_two)
        .child(step_three)
        .child(align_text(
            div()
                .text_xs()
                .text_color(rgb(MUTED))
                .child(label(locale, "modeScopeNote")),
            rtl,
        ));

    let footer = line(rtl)
        .justify_end()
        .px_5()
        .py_3()
        .border_t_1()
        .border_color(rgb(STROKE))
        .child(
            Button::new("close-integrations")
                .primary()
                .label(label(locale, "done"))
                .on_click(cx.listener(|this, _, _, cx| this.close_integrations(cx))),
        );

    div()
        .id("integrationsDialog")
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgba(0x193F387F))
        .child(
            div()
                .id("integrationsFrame")
                .w(px(760.))
                .max_w(relative(0.94))
                .h(relative(0.86))
                .bg(rgb(WHITE))
                .rounded_lg()
                .border_1()
                .border_color(rgb(STROKE))
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(header)
                .child(body)
                .child(footer),
        )
}
