//! Native read-only inspection window. Domain logic remains in the engine.
use gpui_kit::base::Disableable;
use gpui_kit::component::button::Button;
use gpui_kit::*;
use serde_json::{json, Value};
use slicebridge_next_engine::{call, CommandError, Context as EngineContext};
use std::path::PathBuf;

const BG: u32 = 0xf4f6f9;
const PANEL: u32 = 0xffffff;
const INK: u32 = 0x18232f;
const MUTED: u32 = 0x4f6174;
const STROKE: u32 = 0xd2dce7;
const ERROR: u32 = 0x9b2424;

#[derive(Default)]
enum State {
    #[default]
    Empty,
    Reading,
    Ready {
        source: PathBuf,
        data: Value,
    },
    Failed {
        source: Option<PathBuf>,
        error: String,
    },
}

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
    state: State,
    busy: bool,
    language: Language,
}

fn inspect(path: &PathBuf) -> Result<Value, CommandError> {
    call(
        &EngineContext::local(),
        "project_inspect",
        json!({"source": path}),
    )
}

impl InspectWindow {
    fn choose(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let title = self.language.t(
            "Choose an editable 3MF project",
            "\u{05d1}\u{05d7}\u{05e8}\u{05d5} \u{05e4}\u{05e8}\u{05d5}\u{05d9}\u{05e7}\u{05d8} 3MF",
        );
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(title.into()),
        });
        cx.notify();
        cx.spawn(async move |this, cx| {
            let selected = match picker.await {
                Ok(Ok(Some(paths))) => paths.into_iter().next(),
                Ok(Ok(None)) => None,
                Ok(Err(error)) => {
                    let _ = this.update(cx, |view, cx| {
                        view.state = State::Failed {
                            source: None,
                            error: error.to_string(),
                        };
                        view.busy = false;
                        cx.notify();
                    });
                    return;
                }
                Err(_) => None,
            };
            let Some(source) = selected else {
                let _ = this.update(cx, |view, cx| {
                    view.busy = false;
                    cx.notify();
                });
                return;
            };
            let _ = this.update(cx, |view, cx| {
                view.state = State::Reading;
                cx.notify();
            });
            let read_source = source.clone();
            let result = cx
                .background_executor()
                .spawn(async move { inspect(&read_source) })
                .await;
            let _ = this.update(cx, |view, cx| {
                view.state = match result {
                    Ok(data) => State::Ready { source, data },
                    Err(error) => State::Failed {
                        source: Some(source),
                        error: format!("{}: {}", error.code, error.message),
                    },
                };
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

fn fact(label: &'static str, value: String, lang: Language) -> Div {
    let row = div().flex().items_center().justify_between().gap_3();
    let row = if lang.rtl() {
        row.flex_row_reverse()
    } else {
        row.flex_row()
    };
    row.child(div().text_color(rgb(MUTED)).child(label))
        .child(div().text_color(rgb(INK)).child(value))
}

impl Render for InspectWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let l = self.language;
        let result = match &self.state {
            State::Empty => aligned(div().text_color(rgb(MUTED)).child(l.t("Select a 3MF file to inspect.", "\u{05d1}\u{05d7}\u{05e8}\u{05d5} \u{05e7}\u{05d5}\u{05d1}\u{05e5} 3MF \u{05dc}\u{05d1}\u{05d3}\u{05d9}\u{05e7}\u{05d4}.")), l),
            State::Reading => aligned(div().text_color(rgb(MUTED)).child(l.t("Reading project...", "\u{05e7}\u{05d5}\u{05e8}\u{05d0} \u{05e4}\u{05e8}\u{05d5}\u{05d9}\u{05e7}\u{05d8}...")), l),
            State::Failed { source, error } => aligned(div().flex().flex_col().gap_2()
                .child(div().text_color(rgb(ERROR)).child(l.t("Inspection failed", "\u{05d4}\u{05d1}\u{05d3}\u{05d9}\u{05e7}\u{05d4} \u{05e0}\u{05db}\u{05e9}\u{05dc}\u{05d4}")))
                .child(source.as_ref().map(|p| p.display().to_string()).unwrap_or_default())
                .child(error.clone()), l),
            State::Ready { source, data } => aligned(div().flex().flex_col().gap_3()
                .child(div().text_lg().child(l.t("Project details", "\u{05e4}\u{05e8}\u{05d8}\u{05d9} \u{05d4}\u{05e4}\u{05e8}\u{05d5}\u{05d9}\u{05e7}\u{05d8}")))
                .child(div().text_sm().text_color(rgb(MUTED)).child(source.display().to_string()))
                .child(fact(l.t("Printer model", "\u{05d3}\u{05d2}\u{05dd} \u{05de}\u{05d3}\u{05e4}\u{05e1}\u{05ea}"), data["printer_model"].as_str().filter(|s| !s.is_empty()).unwrap_or(l.t("Not declared", "\u{05dc}\u{05d0} \u{05e6}\u{05d5}\u{05d9}\u{05df}")).to_string(), l))
                .child(fact(l.t("Objects", "\u{05d0}\u{05d5}\u{05d1}\u{05d9}\u{05d9}\u{05e7}\u{05d8}\u{05d9}\u{05dd}"), data["objects"].to_string(), l))
                .child(fact(l.t("Vertices", "\u{05e7}\u{05d5}\u{05d3}\u{05e7}\u{05d5}\u{05d3}\u{05d9}\u{05dd}"), data["vertices"].to_string(), l))
                .child(fact(l.t("Triangles", "\u{05de}\u{05e9}\u{05d5}\u{05dc}\u{05e9}\u{05d9}\u{05dd}"), data["triangles"].to_string(), l))
                .child(fact(l.t("Instances", "\u{05de}\u{05d5}\u{05e4}\u{05e2}\u{05d9}\u{05dd}"), data["instances"].to_string(), l)), l),
        };
        let actions = div().flex().items_center().gap_2();
        let actions = if l.rtl() {
            actions.flex_row_reverse()
        } else {
            actions.flex_row()
        };
        div().size_full().bg(rgb(BG)).text_color(rgb(INK)).p_6().flex().flex_col().gap_4()
            .child(aligned(div().text_lg().child("SliceCraft"), l))
            .child(aligned(div().text_color(rgb(MUTED)).child(l.t("Editable project inspector", "\u{05d1}\u{05d5}\u{05d3}\u{05e7} \u{05e4}\u{05e8}\u{05d5}\u{05d9}\u{05e7}\u{05d8}\u{05d9}\u{05dd} \u{05e2}\u{05e8}\u{05d9}\u{05db}\u{05d9}\u{05dd}")), l))
            .child(actions
                .child(Button::new("choose-project").label(l.t("Choose 3MF", "\u{05d1}\u{05d7}\u{05d9}\u{05e8}\u{05ea} 3MF")).disabled(self.busy).on_click(cx.listener(|view, _, _, cx| view.choose(cx))))
                .child(Button::new("language").label(l.t("HE", "EN")).on_click(cx.listener(|view, _, _, cx| {
                    view.language = if view.language.rtl() { Language::En } else { Language::He };
                    cx.notify();
                }))))
            .child(div().rounded_lg().border_1().border_color(rgb(STROKE)).bg(rgb(PANEL)).p_4().child(result))
    }
}

fn main() {
    gpui_kit::application().run(|cx| {
        gpui_kit::init(cx);
        let bounds = Bounds::centered(None, size(px(720.), px(540.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(500.), px(420.))),
            ..Default::default()
        };
        if let Err(error) =
            gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| InspectWindow::default()))
        {
            eprintln!("SliceCraft native window failed: {error}");
        }
    });
}
