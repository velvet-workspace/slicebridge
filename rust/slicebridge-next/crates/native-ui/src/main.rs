//! Native project conversion workbench; all domain logic remains in the engine.
use gpui_kit::base::Disableable;
use gpui_kit::component::button::Button;
use gpui_kit::*;
use serde_json::Value;
use slicecraft_native_ui::{
    discover_installed_profiles, read_installed_catalog, read_machine_defaults,
    suggest_destination, Action, InstalledSelection, Selection, Workspace,
};
use std::path::{Path, PathBuf};

const BG: u32 = 0xf4f6f9;
const PANEL: u32 = 0xffffff;
const INK: u32 = 0x18232f;
const MUTED: u32 = 0x4f6174;
const STROKE: u32 = 0xd2dce7;
const ERROR: u32 = 0x9b2424;

#[derive(Clone, Copy, Default)]
enum Language {
    #[default]
    En,
    He,
}
impl Language {
    fn rtl(self) -> bool {
        matches!(self, Self::He)
    }
    fn t(self, en: &'static str, he: &'static str) -> &'static str {
        match self {
            Self::En => en,
            Self::He => he,
        }
    }
}

#[derive(Default)]
struct InspectWindow {
    workspace: Workspace,
    busy: bool,
    active: Option<Action>,
    dialog_error: Option<String>,
    open_notice: Option<(PathBuf, String)>,
    language: Language,
    installed: Option<Value>,
    catalog: Option<(PathBuf, Value)>,
    defaults: Option<Value>,
    catalog_page: usize,
    process_page: usize,
    process_choice: Option<String>,
    material_page: usize,
    material_choices: Vec<String>,
}

impl InspectWindow {
    fn open_saved_in_target(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some((manifest, saved)) = self.workspace.saved_installed_target() else {
            return;
        };
        self.busy = true;
        self.dialog_error = None;
        self.open_notice = Some((
            saved.clone(),
            self.language
                .t("Opening target slicer...", "\u{05e4}\u{05d5}\u{05ea}\u{05d7} \u{05d0}\u{05ea} \u{05e1}\u{05dc}\u{05d9}\u{05d9}\u{05e1}\u{05e8} \u{05d4}\u{05d9}\u{05e2}\u{05d3}...")
                .to_owned(),
        ));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    slicebridge_next_engine::launch_from_local_selection(
                        &slicebridge_next_engine::Context::local(),
                        &manifest,
                        &saved,
                    )
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.busy = false;
                v.open_notice = None;
                match result {
                    Ok(receipt) => {
                        let message = format!(
                            "{}: {} (PID {}). {}",
                            v.language.t("Slicer process started", "\u{05d4}\u{05e1}\u{05dc}\u{05d9}\u{05d9}\u{05e1}\u{05e8} \u{05d4}\u{05d5}\u{05e4}\u{05e2}\u{05dc}"),
                            receipt.slicer_id,
                            receipt.process_id,
                            v.language.t("Confirm editable import in the slicer.", "\u{05d9}\u{05e9} \u{05dc}\u{05d5}\u{05d5}\u{05d3}\u{05d0} \u{05d9}\u{05d1}\u{05d5}\u{05d0} \u{05e2}\u{05e8}\u{05d9}\u{05da} \u{05d1}\u{05e1}\u{05dc}\u{05d9}\u{05d9}\u{05e1}\u{05e8}.")
                        );
                        v.open_notice = Some((receipt.project, message));
                    }
                    Err(e) => v.dialog_error = Some(format!("{}: {}", e.code, e.message)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn discover_profiles(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.dialog_error = None;
        self.workspace.clear_target();
        self.installed = None;
        self.catalog = None;
        self.defaults = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { discover_installed_profiles() })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.busy = false;
                match result {
                    Ok(data) => v.installed = Some(data),
                    Err(e) => v.dialog_error = Some(format!("{}: {}", e.code, e.message)),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn select_catalog(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.dialog_error = None;
        self.workspace.clear_target();
        self.catalog = None;
        self.defaults = None;
        self.catalog_page = 0;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let (path, result) = cx
                .background_executor()
                .spawn(async move {
                    let result = read_installed_catalog(&path);
                    (path, result)
                })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.busy = false;
                match result {
                    Ok(data) => v.catalog = Some((path, data)),
                    Err(e) => v.dialog_error = Some(format!("{}: {}", e.code, e.message)),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn select_machine(&mut self, name: String, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some((path, _)) = &self.catalog else {
            return;
        };
        let path = path.clone();
        self.workspace.clear_target();
        self.busy = true;
        self.dialog_error = None;
        self.defaults = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { read_machine_defaults(&path, &name) })
                .await;
            let _ = this.update(cx, |v, cx| {
                v.busy = false;
                match result {
                    Ok(data) => {
                        v.material_choices = InstalledSelection::from_defaults(&data)
                            .map(|s| s.material_names())
                            .unwrap_or_default();
                        v.process_choice = InstalledSelection::from_defaults(&data)
                            .map(|s| s.process_name().to_owned());
                        v.process_page = 0;
                        v.material_page = 0;
                        v.defaults = Some(data);
                    }
                    Err(e) => v.dialog_error = Some(format!("{}: {}", e.code, e.message)),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn complete_selection(&mut self, selection: Selection, path: PathBuf, cx: &mut Context<Self>) {
        self.busy = false;
        self.workspace.select(selection, path);
        self.dialog_error = None;
        if matches!(selection, Selection::Source) {
            self.run(Action::Inspect, cx);
        }
        cx.notify();
    }
    fn finish_dialog(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        self.busy = false;
        self.dialog_error = error;
        cx.notify();
    }
    fn choose(&mut self, selection: Selection, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let lang = self.language;
        let title = match selection {
            Selection::Source => lang.t("Choose an editable 3MF project", "בחירת פרויקט 3MF עריך"),
            Selection::Bundle => lang.t(
                "Choose a resolved OEM profile bundle (JSON)",
                "בחירת חבילת פרופילים פתורה (JSON)",
            ),
            Selection::Destination => return,
        };
        self.busy = true;
        self.dialog_error = None;
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(title.into()),
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let _ = match picker.await {
                Ok(Ok(Some(paths))) => this.update(cx, |view, cx| {
                    if let Some(path) = paths.into_iter().next() {
                        view.complete_selection(selection, path, cx);
                    } else {
                        view.finish_dialog(None, cx);
                    }
                }),
                Ok(Err(error)) => this.update(cx, |view, cx| {
                    view.finish_dialog(Some(error.to_string()), cx)
                }),
                Ok(Ok(None)) => this.update(cx, |view, cx| view.finish_dialog(None, cx)),
                Err(error) => this.update(cx, |view, cx| {
                    view.finish_dialog(Some(error.to_string()), cx)
                }),
            };
        })
        .detach();
    }
    fn suggest_output(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.workspace.request(Action::Plan).is_none() {
            return;
        }
        let Some(source) = self.workspace.source().cloned() else {
            return;
        };
        self.busy = true;
        self.dialog_error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { suggest_destination(&source) })
                .await;
            let _ = this.update(cx, |view, cx| match result {
                Ok(path) => view.complete_selection(Selection::Destination, path, cx),
                Err(e) => view.finish_dialog(Some(format!("{}: {}", e.code, e.message)), cx),
            });
        })
        .detach();
    }

    fn choose_destination(&mut self, cx: &mut Context<Self>) {
        if self.busy || self.workspace.request(Action::Plan).is_none() {
            return;
        }
        let directory = self
            .workspace
            .source()
            .and_then(|p| p.parent())
            .unwrap_or(Path::new("."))
            .to_owned();
        self.busy = true;
        self.dialog_error = None;
        let picker = cx.prompt_for_new_path(&directory, Some("converted.3mf"));
        cx.notify();
        cx.spawn(async move |this, cx| {
            let _ = match picker.await {
                Ok(Ok(Some(path))) => this.update(cx, |view, cx| {
                    view.complete_selection(Selection::Destination, path, cx)
                }),
                Ok(Err(error)) => this.update(cx, |view, cx| {
                    view.finish_dialog(Some(error.to_string()), cx)
                }),
                Ok(Ok(None)) => this.update(cx, |view, cx| view.finish_dialog(None, cx)),
                Err(error) => this.update(cx, |view, cx| {
                    view.finish_dialog(Some(error.to_string()), cx)
                }),
            };
        })
        .detach();
    }
    fn run(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(request) = self.workspace.request(action) else {
            return;
        };
        self.busy = true;
        self.active = Some(action);
        self.dialog_error = None;
        self.open_notice = None;
        self.workspace.begin(action);
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { request.execute() })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.workspace.finish(action, result);
                view.active = None;
                view.busy = false;
                cx.notify();
            });
        })
        .detach();
    }
}

fn aligned(element: Div, lang: Language) -> Div {
    if lang.rtl() {
        element.text_right()
    } else {
        element
    }
}
fn direction(row: Div, lang: Language) -> Div {
    if lang.rtl() {
        row.flex_row_reverse()
    } else {
        row.flex_row()
    }
}
fn panel() -> Div {
    div()
        .rounded_lg()
        .border_1()
        .border_color(rgb(STROKE))
        .bg(rgb(PANEL))
        .p_4()
        .flex()
        .flex_col()
        .gap_2()
}
fn fact(label: &'static str, value: String, lang: Language) -> Div {
    direction(div().flex().items_center().justify_between().gap_3(), lang)
        .child(div().text_color(rgb(MUTED)).child(label))
        .child(div().text_color(rgb(INK)).child(value))
}
fn val(value: &Value, lang: Language) -> String {
    match value {
        Value::String(s) if !s.is_empty() => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => lang.t("Not declared", "לא צוין").to_owned(),
    }
}
fn geometry(data: &Value, l: Language) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(fact(
            l.t("Printer model", "דגם מדפסת"),
            val(&data["printer_model"], l),
            l,
        ))
        .child(fact(
            l.t("Objects", "אובייקטים"),
            val(&data["objects"], l),
            l,
        ))
        .child(fact(
            l.t("Vertices", "קודקודים"),
            val(&data["vertices"], l),
            l,
        ))
        .child(fact(
            l.t("Triangles", "משולשים"),
            val(&data["triangles"], l),
            l,
        ))
}
fn source_preview(data: &Value, l: Language) -> Div {
    let mut body = geometry(data, l);
    let details = &data["source_details"];
    if details.is_null() {
        if !data["source_details_error"].is_null() {
            body = body.child(aligned(
                div().text_sm().text_color(rgb(MUTED)).child(l.t(
                    "Source material details unavailable; geometry inspection succeeded.",
                    "פרטי חומרי המקור אינם זמינים; בדיקת הגאומטריה הצליחה.",
                )),
                l,
            ));
            let diagnostic = &data["source_details_error"];
            body = body.child(fact(
                l.t("Metadata diagnostic", "פרטי אבחון"),
                format!(
                    "{}: {}",
                    val(&diagnostic["code"], l),
                    val(&diagnostic["message"], l)
                ),
                l,
            ));
        }
        return body;
    }
    let metadata = &details["metadata"];
    let nozzle = &details["nozzle"];
    body = body
        .child(fact(
            l.t("Source plates", "משטחי הדפסה במקור"),
            if metadata["plates"].as_u64() == Some(0) {
                l.t("Not available", "לא זמין").to_owned()
            } else {
                val(&metadata["plates"], l)
            },
            l,
        ))
        .child(fact(
            l.t("Source nozzle", "נחיר במקור"),
            format!(
                "{}{}",
                val(&nozzle["source_nozzle"], l),
                if nozzle["source_nozzle_assumed"].as_bool() == Some(true) {
                    l.t(" (assumed)", " (משוער)")
                } else {
                    ""
                }
            ),
            l,
        ));
    if let Some(materials) = metadata["filaments"].as_array() {
        body = body.child(fact(
            l.t("Source material slots", "ערוצי חומר במקור"),
            materials.len().to_string(),
            l,
        ));
        for material in materials.iter().take(32) {
            body = body.child(aligned(
                div().text_sm().child(format!(
                    "#{} | {} | {}",
                    val(&material["id"], l),
                    val(&material["type"], l),
                    val(&material["color"], l)
                )),
                l,
            ));
        }
        if materials.len() > 32 {
            body = body.child(aligned(
                div().text_sm().child(format!(
                    "{} {}",
                    l.t("Additional slots:", "ערוצים נוספים:"),
                    materials.len() - 32
                )),
                l,
            ));
        }
    }
    body.child(aligned(
        div().text_sm().text_color(rgb(MUTED)).child(l.t(
            "Source metadata may include defaults. It does not establish target compatibility.",
            "נתוני המקור עשויים לכלול ערכי ברירת מחדל ואינם מעידים על תאימות ליעד.",
        )),
        l,
    ))
}
fn status_title(action: Action, l: Language) -> &'static str {
    match action {
        Action::Inspect => l.t("Inspect project", "בדיקת פרויקט"),
        Action::Plan => l.t("Validate conversion", "אימות המרה"),
        Action::Convert => l.t("Convert and save", "המרה ושמירה"),
    }
}
fn converted_materials(data: &Value, l: Language) -> Div {
    let rows = slicecraft_native_ui::converted_material_rows(data);
    let mut body = div().flex().flex_col().gap_1();
    if rows.is_empty() {
        return body;
    }
    body = body.child(aligned(div().text_sm().child(l.t(
        "Saved project material slots (not physical tools)",
        "\u{05e2}\u{05e8}\u{05d5}\u{05e6}\u{05d9} \u{05d7}\u{05d5}\u{05de}\u{05e8} \u{05d1}\u{05e7}\u{05d5}\u{05d1}\u{05e5} \u{05d4}\u{05e9}\u{05de}\u{05d5}\u{05e8} (\u{05dc}\u{05d0} \u{05db}\u{05dc}\u{05d9}\u{05dd} \u{05e4}\u{05d9}\u{05d6}\u{05d9}\u{05d9}\u{05dd})",
    )), l));
    for row in rows {
        body = body.child(aligned(div().text_sm().child(row), l));
    }
    body
}
fn feedback(view: &InspectWindow, l: Language) -> Div {
    if let Some(error) = &view.dialog_error {
        return aligned(div().text_color(rgb(ERROR)).child(error.clone()), l);
    }
    if let Some(action) = view.active {
        return aligned(
            div()
                .text_color(rgb(MUTED))
                .child(format!("{}…", status_title(action, l))),
            l,
        );
    }
    let Some((action, result)) = &view.workspace.feedback else {
        let hint = if view.workspace.source().is_none() {
            l.t("Select a project to begin.", "בחרו פרויקט כדי להתחיל.")
        } else if view.workspace.bundle().is_none() && view.workspace.installed().is_none() {
            l.t(
                "Choose installed profiles or an already resolved OEM bundle.",
                "בחרו פרופילים מותקנים או חבילת פרופילים שכבר נפתרה.",
            )
        } else {
            l.t(
                "Validate the selection, or choose a new output file and convert.",
                "אמתו את הבחירה, או בחרו קובץ פלט חדש ובצעו המרה.",
            )
        };
        return aligned(div().text_color(rgb(MUTED)).child(hint), l);
    };
    match result {
        Err(error) => aligned(
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .text_color(rgb(ERROR))
                        .child(l.t("Operation failed", "הפעולה נכשלה")),
                )
                .child(format!("{}: {}", error.code, error.message)),
            l,
        ),
        Ok(data) => match action {
            Action::Inspect => aligned(
                div().child(l.t("Source inspection complete", "בדיקת המקור הושלמה")),
                l,
            ),
            Action::Plan => div()
                .flex()
                .flex_col()
                .gap_2()
                .child(aligned(
                    div().child(l.t("Conversion validated by the engine", "ההמרה אומתה במנוע")),
                    l,
                ))
                .child(fact(
                    l.t("Target printer", "מדפסת יעד"),
                    val(&data["validation"]["printer"], l),
                    l,
                ))
                .child(fact(l.t("Nozzle", "נחיר"), val(&data["nozzle"], l), l))
                .child(fact(
                    l.t("Material slots", "מקומות לחומרים"),
                    val(&data["validation"]["slot_count"], l),
                    l,
                )),
            Action::Convert => div()
                .flex()
                .flex_col()
                .gap_2()
                .child(aligned(
                    div().child(l.t(
                        "New project saved and read back",
                        "פרויקט חדש נשמר ונקרא מחדש",
                    )),
                    l,
                ))
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(MUTED))
                        .child(val(&data["destination"], l)),
                )
                .child(geometry(&data["readback"], l))
                .child(converted_materials(data, l))
                .child(fact(
                    l.t("Slice caches", "נתוני חיתוך שמורים"),
                    val(&data["readback"]["slice_caches"], l),
                    l,
                ))
                .child(aligned(
                    div().text_sm().text_color(rgb(MUTED)).child(l.t(
                        "Import into the destination slicer has not been checked here.",
                        "פתיחה בסלייסר היעד לא אומתה כאן.",
                    )),
                    l,
                )),
        },
    }
}
fn selection_row(label: &'static str, path: Option<&PathBuf>, button: Button, l: Language) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            direction(div().flex().items_center().justify_between().gap_2(), l)
                .child(div().child(label))
                .child(button),
        )
        .child(aligned(
            div().text_sm().text_color(rgb(MUTED)).child(
                path.map(|p| p.display().to_string())
                    .unwrap_or_else(|| l.t("Not selected", "לא נבחר").to_owned()),
            ),
            l,
        ))
}

fn installed_panel(view: &InspectWindow, l: Language, cx: &mut Context<InspectWindow>) -> Div {
    const PAGE: usize = 12;
    let busy = view.busy;
    let mut body = panel()
        .child(aligned(
            div().child(l.t("Installed OEM profiles", "פרופילי יצרן מותקנים")),
            l,
        ))
        .child(
            Button::new("discover-installed")
                .label(l.t("Discover installed slicers", "איתור סלייסרים מותקנים"))
                .disabled(busy)
                .on_click(cx.listener(|v, _, _, cx| v.discover_profiles(cx))),
        );
    if let Some(found) = &view.installed {
        let mut index = 0;
        for install in found["installations"].as_array().into_iter().flatten() {
            for manifest in install["manifests"].as_array().into_iter().flatten() {
                let Some(path) = manifest["path"].as_str() else {
                    continue;
                };
                let path = PathBuf::from(path);
                let label = format!(
                    "{} {}",
                    val(&manifest["vendor"], l),
                    val(&manifest["version"], l)
                );
                body = body.child(
                    Button::new(SharedString::from(format!("manifest-{index}")))
                        .label(SharedString::from(label))
                        .disabled(busy)
                        .on_click(
                            cx.listener(move |v, _, _, cx| v.select_catalog(path.clone(), cx)),
                        ),
                );
                index += 1;
            }
        }
        if index == 0 {
            body = body.child(l.t(
                "No installed OEM manifests found.",
                "לא נמצאו קטלוגים מותקנים.",
            ));
        }
    }
    if let Some((_, catalog)) = &view.catalog {
        let machines = catalog["machines"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let start = view.catalog_page.saturating_mul(PAGE).min(machines.len());
        let end = start.saturating_add(PAGE).min(machines.len());
        body = body
            .child(fact(l.t("Catalog", "קטלוג"), val(&catalog["vendor"], l), l))
            .child(fact(
                l.t("Process profiles", "פרופילי תהליך"),
                val(&catalog["counts"]["processes"], l),
                l,
            ))
            .child(fact(
                l.t("Material profiles", "פרופילי חומר"),
                val(&catalog["counts"]["materials"], l),
                l,
            ));
        for (index, machine) in machines.iter().enumerate().skip(start).take(PAGE) {
            let Some(name) = machine["name"].as_str() else {
                continue;
            };
            let name = name.to_owned();
            body = body.child(
                Button::new(SharedString::from(format!("machine-{index}")))
                    .label(SharedString::from(name.clone()))
                    .disabled(busy)
                    .on_click(cx.listener(move |v, _, _, cx| v.select_machine(name.clone(), cx))),
            );
        }
        body = body.child(
            direction(div().flex().items_center().gap_2(), l)
                .child(
                    Button::new("catalog-prev")
                        .label(l.t("Previous", "הקודם"))
                        .disabled(busy || start == 0)
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.catalog_page = v.catalog_page.saturating_sub(1);
                            cx.notify();
                        })),
                )
                .child(div().child(format!(
                    "{}-{} / {}",
                    if machines.is_empty() { 0 } else { start + 1 },
                    end,
                    machines.len()
                )))
                .child(
                    Button::new("catalog-next")
                        .label(l.t("Next", "הבא"))
                        .disabled(busy || end >= machines.len())
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.catalog_page += 1;
                            cx.notify();
                        })),
                ),
        );
    }
    if let Some(defaults) = &view.defaults {
        body = body
            .child(fact(
                l.t("Selected machine", "מדפסת שנבחרה"),
                val(&defaults["machine"], l),
                l,
            ))
            .child(fact(
                l.t("Default process", "תהליך ברירת מחדל"),
                format!(
                    "{} ({})",
                    val(&defaults["process"]["name"], l),
                    val(&defaults["process"]["status"], l)
                ),
                l,
            ));
        for slot in defaults["filaments"]["slots"]
            .as_array()
            .into_iter()
            .flatten()
        {
            body = body.child(fact(
                l.t("Default material", "חומר ברירת מחדל"),
                format!("{} ({})", val(&slot["name"], l), val(&slot["status"], l)),
                l,
            ));
        }
        if let (Some(initial), Some((_, catalog))) =
            (InstalledSelection::from_defaults(defaults), &view.catalog)
        {
            let processes = catalog["processes"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            let process_start = view.process_page.saturating_mul(PAGE).min(processes.len());
            let process_end = process_start.saturating_add(PAGE).min(processes.len());
            body = body
                .child(l.t("Select installed process", "בחירת פרופיל תהליך"))
                .child(
                    div()
                        .text_sm()
                        .child(view.process_choice.clone().unwrap_or_default()),
                );
            for (i, entry) in processes.iter().enumerate().skip(process_start).take(PAGE) {
                let Some(name) = entry["name"].as_str() else {
                    continue;
                };
                let name = name.to_owned();
                let chosen = view.process_choice.as_deref() == Some(name.as_str());
                body = body.child(
                    Button::new(SharedString::from(format!("process-{i}")))
                        .label(SharedString::from(format!(
                            "{} {}",
                            if chosen { "[x]" } else { "[ ]" },
                            name
                        )))
                        .disabled(busy)
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.process_choice = Some(name.clone());
                            v.workspace.clear_target();
                            cx.notify();
                        })),
                );
            }
            let default_process = initial.process_name().to_owned();
            body = body.child(
                direction(div().flex().items_center().gap_2(), l)
                    .child(
                        Button::new("process-prev")
                            .label(l.t("Previous", "הקודם"))
                            .disabled(busy || process_start == 0)
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.process_page = v.process_page.saturating_sub(1);
                                cx.notify();
                            })),
                    )
                    .child(div().child(format!(
                        "{}-{} / {}",
                        if processes.is_empty() {
                            0
                        } else {
                            process_start + 1
                        },
                        process_end,
                        processes.len()
                    )))
                    .child(
                        Button::new("process-next")
                            .label(l.t("Next", "הבא"))
                            .disabled(busy || process_end >= processes.len())
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.process_page += 1;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("reset-process")
                            .label(l.t("Restore default process", "שחזור תהליך ברירת מחדל"))
                            .disabled(busy)
                            .on_click(cx.listener(move |v, _, _, cx| {
                                v.process_choice = Some(default_process.clone());
                                v.workspace.clear_target();
                                cx.notify();
                            })),
                    ),
            );
            let materials = catalog["materials"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            let start = view.material_page.saturating_mul(PAGE).min(materials.len());
            let end = start.saturating_add(PAGE).min(materials.len());
            body = body
                .child(l.t("Select installed materials", "בחירת חומרים מותקנים"))
                .child(div().text_sm().child(view.material_choices.join(" / ")))
                .child(
                    Button::new("reset-materials")
                        .label(l.t("Restore defaults", "שחזור ברירות מחדל"))
                        .disabled(busy)
                        .on_click(cx.listener(move |v, _, _, cx| {
                            v.material_choices = initial.material_names();
                            v.workspace.clear_target();
                            cx.notify();
                        })),
                );
            for (i, entry) in materials.iter().enumerate().skip(start).take(PAGE) {
                let Some(name) = entry["name"].as_str() else {
                    continue;
                };
                let name = name.to_owned();
                let chosen = view.material_choices.contains(&name);
                let label = format!("{} {}", if chosen { "[x]" } else { "[ ]" }, name);
                body = body.child(
                    Button::new(SharedString::from(format!("material-{i}")))
                        .label(SharedString::from(label))
                        .disabled(busy || (!chosen && view.material_choices.len() >= 16))
                        .on_click(cx.listener(move |v, _, _, cx| {
                            if v.material_choices.contains(&name) {
                                v.material_choices.retain(|n| n != &name);
                            } else if v.material_choices.len() < 16 {
                                v.material_choices.push(name.clone());
                            }
                            v.workspace.clear_target();
                            cx.notify();
                        })),
                );
            }
            body = body.child(
                direction(div().flex().items_center().gap_2(), l)
                    .child(
                        Button::new("material-prev")
                            .label(l.t("Previous", "הקודם"))
                            .disabled(busy || start == 0)
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.material_page = v.material_page.saturating_sub(1);
                                cx.notify();
                            })),
                    )
                    .child(div().child(format!(
                        "{}-{} / {}",
                        if materials.is_empty() { 0 } else { start + 1 },
                        end,
                        materials.len()
                    )))
                    .child(
                        Button::new("material-next")
                            .label(l.t("Next", "הבא"))
                            .disabled(busy || end >= materials.len())
                            .on_click(cx.listener(|v, _, _, cx| {
                                v.material_page += 1;
                                cx.notify();
                            })),
                    ),
            );
            let selection = InstalledSelection::from_defaults(defaults)
                .and_then(|s| s.with_catalog_process(catalog, view.process_choice.as_deref()?))
                .and_then(|s| s.with_catalog_materials(catalog, &view.material_choices));
            body = body.child(
                Button::new("use-installed-defaults")
                    .label(l.t("Use selected profiles", "השתמש בפרופילים שנבחרו"))
                    .disabled(busy || selection.is_none())
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if let Some(s) = &selection {
                            v.workspace.select_installed(s.clone());
                            v.dialog_error = None;
                            cx.notify();
                        }
                    })),
            );
        }
        if let Some(selection) = view.workspace.installed() {
            body = body.child(fact(l.t("Active target", "יעד פעיל"), selection.label(), l));
        }
        body = body.child(aligned(
            div().text_sm().text_color(rgb(MUTED)).child(l.t(
                "Validate catalog choices with the engine. Selected process is a base profile; source settings may be retained.",
                "יש לאמת בחירה במנוע. פרופיל התהליך הנבחר הוא בסיס; הגדרות המקור עשויות להישמר.",
            )),
            l,
        ));
    }
    body
}

impl Render for InspectWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = self.language;
        let busy = self.busy;
        let can_plan = self.workspace.request(Action::Plan).is_some();
        let can_convert = self.workspace.request(Action::Convert).is_some();
        let header = direction(div().flex().items_center().justify_between(), l)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(aligned(div().text_lg().child("SliceCraft"), l))
                    .child(aligned(
                        div()
                            .text_sm()
                            .text_color(rgb(MUTED))
                            .child(l.t("Editable 3MF conversion", "המרת פרויקטים עריכים")),
                        l,
                    )),
            )
            .child(
                Button::new("language")
                    .label(l.t("עברית", "English"))
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.language = if view.language.rtl() {
                            Language::En
                        } else {
                            Language::He
                        };
                        cx.notify();
                    })),
            );
        let mut inputs = panel()
            .child(selection_row(
                l.t("Source project", "פרויקט מקור"),
                self.workspace.source(),
                Button::new("choose-project")
                    .label(l.t("Choose 3MF", "בחירת 3MF"))
                    .disabled(busy)
                    .on_click(cx.listener(|v, _, _, cx| v.choose(Selection::Source, cx))),
                l,
            ))
            .child(selection_row(
                l.t("Resolved OEM bundle (JSON)", "חבילת פרופילים פתורה (JSON)"),
                self.workspace.bundle(),
                Button::new("choose-bundle")
                    .label(l.t("Choose bundle", "בחירת חבילה"))
                    .disabled(busy)
                    .on_click(cx.listener(|v, _, _, cx| v.choose(Selection::Bundle, cx))),
                l,
            ))
            .child(selection_row(
                l.t("New output file", "קובץ פלט חדש"),
                self.workspace.destination(),
                Button::new("choose-output")
                    .label(l.t("Choose destination", "בחירת יעד"))
                    .disabled(busy || !can_plan)
                    .on_click(cx.listener(|v, _, _, cx| v.choose_destination(cx))),
                l,
            ))
            .child(
                Button::new("suggest-output")
                    .label(l.t("Suggest free name beside source", "הצעת שם פנוי ליד המקור"))
                    .disabled(busy || !can_plan)
                    .on_click(cx.listener(|v, _, _, cx| v.suggest_output(cx))),
            )
            .child(aligned(div().text_sm().text_color(rgb(MUTED)).child(l.t(
                "Suggested names are previews, not reservations. Conversion refuses existing files.",
                "שמות מוצעים אינם שמורים. ההמרה לא תדרוס קבצים קיימים.",
            )), l));
        if let Some(data) = self.workspace.source_inspection() {
            inputs = inputs.child(source_preview(data, l));
        }
        let actions = direction(div().flex().items_center().gap_2(), l)
            .child(
                Button::new("plan")
                    .label(status_title(Action::Plan, l))
                    .disabled(busy || !can_plan)
                    .on_click(cx.listener(|v, _, _, cx| v.run(Action::Plan, cx))),
            )
            .child(
                Button::new("convert")
                    .label(status_title(Action::Convert, l))
                    .disabled(busy || !can_convert)
                    .on_click(cx.listener(|v, _, _, cx| v.run(Action::Convert, cx))),
            );
        let mut result_panel = panel().child(feedback(self, l));
        if let Some(saved) = self.workspace.saved_project() {
            if self.workspace.saved_installed_target().is_some() {
                result_panel = result_panel.child(
                    Button::new("open-target-slicer")
                        .label(l.t("Open in target slicer", "\u{05e4}\u{05ea}\u{05d7} \u{05d1}\u{05e1}\u{05dc}\u{05d9}\u{05d9}\u{05e1}\u{05e8} \u{05d4}\u{05d9}\u{05e2}\u{05d3}"))
                        .disabled(busy)
                        .on_click(cx.listener(|v, _, _, cx| v.open_saved_in_target(cx))),
                );
                if let Some((path, notice)) = &self.open_notice {
                    if path == &saved {
                        result_panel = result_panel.child(aligned(
                            div().text_sm().text_color(rgb(MUTED)).child(notice.clone()),
                            l,
                        ));
                    }
                }
            }
            result_panel = result_panel.child(
                Button::new("reopen-saved-project")
                    .label(l.t("Use saved project as source", "\u{05e4}\u{05ea}\u{05d7}\u{05d5} \u{05d0}\u{05ea} \u{05d4}\u{05e4}\u{05e8}\u{05d5}\u{05d9}\u{05e7}\u{05d8} \u{05d4}\u{05e9}\u{05de}\u{05d5}\u{05e8} \u{05db}\u{05de}\u{05e7}\u{05d5}\u{05e8}"))
                    .disabled(busy)
                    .on_click(cx.listener(move |v, _, _, cx| {
                        if !v.busy && v.workspace.saved_project().as_ref() == Some(&saved) {
                            v.complete_selection(Selection::Source, saved.clone(), cx);
                        }
                    })),
            );
        }
        div()
            .id("workbench-scroll")
            .size_full()
            .overflow_y_scroll()
            .bg(rgb(BG))
            .text_color(rgb(INK))
            .p_6()
            .flex()
            .flex_col()
            .gap_4()
            .child(header)
            .child(inputs)
            .child(installed_panel(self, l, cx))
            .child(actions)
            .child(result_panel)
    }
}

fn main() {
    gpui_kit::application().run(|cx| {
        gpui_kit::init(cx);
        let bounds = Bounds::centered(None, size(px(820.), px(700.)), cx);
        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some("SliceCraft".into()),
                ..Default::default()
            }),
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(560.), px(480.))),
            ..Default::default()
        };
        if let Err(error) =
            gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| InspectWindow::default()))
        {
            eprintln!("SliceCraft native window failed: {error}");
        }
    });
}
