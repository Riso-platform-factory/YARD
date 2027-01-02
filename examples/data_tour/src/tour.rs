use gpui::{
    App, AppContext, AsyncApp, Context, InteractiveElement, IntoElement, ParentElement, Render,
    Role, StatefulInteractiveElement, Styled, Window, div,
};
use tracing::Instrument;
use yard_shell::{DataError, Db, Extension, rusqlite};
use yard_ui::{
    ActionRow, Button, Card as TourCard, CardScroll, Headline, HeadlineSize, Label, SectionHeader,
    Space, StatusLine, v_flex,
};

const MIGRATIONS: &[&str] = &[
    r#"CREATE TABLE "data_tour.notes" (id INTEGER PRIMARY KEY, text TEXT NOT NULL)"#,
    r#"ALTER TABLE "data_tour.notes" ADD COLUMN done INTEGER NOT NULL DEFAULT 0"#,
];
const PEER_MIGRATIONS: &[&str] = &[r#"
    CREATE TABLE "data_peer.secrets" (text TEXT NOT NULL);
    INSERT INTO "data_peer.secrets" (text) VALUES ('Peer row');
"#];

#[derive(Clone, Copy)]
enum Mode {
    On,
    Old,
    Peek,
}

fn mode(case: &str) -> Option<Mode> {
    match Ok::<_, ()>(case) {
        Ok("on") => Some(Mode::On),
        Ok("old") => Some(Mode::Old),
        Ok("peek") => Some(Mode::Peek),
        _ => None,
    }
}

struct Peer(Extension);
impl gpui::Global for Peer {}

pub fn peer(cx: &mut App, ext: &Extension) {
    cx.set_global(Peer(ext.clone()));
}

pub fn init(cx: &mut App, ext: &Extension) {
    let owner = ext.clone();
    crate::tour_page::register(
        cx,
        ext,
        "data_tour",
        "Data store",
        "DATA_TOUR",
        &["on", "old", "peek"],
        move |selected_case, _window, cx| {
            let ext = &owner;
            let mut view = None;

            let Some(mode) = mode(selected_case) else {
                return view;
            };
            let _group = tracing::info_span!("data-tour-init").entered();
            let migrations = if matches!(mode, Mode::Old) {
                &MIGRATIONS[..1]
            } else {
                MIGRATIONS
            };
            if let Some(peer) = cx.try_global::<Peer>().map(|peer| peer.0.clone()) {
                peer.migrate_data(cx, PEER_MIGRATIONS);
            }
            ext.migrate_data(cx, migrations);
            tracing::debug!(steps = migrations.len(), "queued tour migrations");

            let tour = ext.clone();
            view = Some({
                let card = cx.new(|cx| {
                    let mut card = Card {
                        extension: tour.clone(),
                        notes: Vec::new(),
                        status: String::from("loading"),
                        pending: false,
                        peek_status: matches!(mode, Mode::Peek).then(|| "No requests yet".into()),
                    };
                    card.request(Action::Load, cx);
                    card
                });
                cx.new(|_| CardScroll::new(card).with_title(|_| "Data store".into()))
                    .into()
            });

            tracing::debug!("placed the data tour card");

            view
        },
    );
}

struct Note {
    id: i64,
    text: String,
    done: bool,
}

#[derive(Clone, Copy)]
enum Action {
    Load,
    Add,
    Done,
    Peek,
}

impl Action {
    fn span(self) -> tracing::Span {
        match self {
            Self::Load => tracing::info_span!("data-tour-load"),
            Self::Add => tracing::info_span!("data-tour-add"),
            Self::Done => tracing::info_span!("data-tour-done"),
            Self::Peek => tracing::info_span!("data-tour-peek"),
        }
    }

    async fn run(self, ext: &Extension, cx: &AsyncApp) -> Result<Option<Vec<Note>>, DataError> {
        match self {
            Self::Load => {}
            Self::Add => {
                tracing::debug!("requesting a note insert");
                cx.update(|cx| {
                    ext.write_data(cx, |db: &Db| {
                        db.execute(
                            r#"INSERT INTO "data_tour.notes" (text)
                               SELECT 'Note ' || (COUNT(*) + 1) FROM "data_tour.notes""#,
                            [],
                        )
                    })
                })
                .await?;
            }
            Self::Done => {
                tracing::debug!("requesting an update to the oldest unfinished note");
                let updated = cx
                    .update(|cx| {
                        ext.write_data(cx, |db: &Db| {
                            db.execute(
                                r#"UPDATE "data_tour.notes" SET done = 1
                                   WHERE id = (
                                       SELECT id FROM "data_tour.notes" WHERE done = 0
                                       ORDER BY id LIMIT 1
                                   )"#,
                                [],
                            )
                        })
                    })
                    .await?;
                if updated == 0 {
                    tracing::info!("no unfinished notes");
                }
            }
            Self::Peek => {
                tracing::debug!("requesting a read from the peer");
                cx.update(|cx| {
                    ext.read_data(cx, |db: &Db| {
                        db.query_row(r#"SELECT text FROM "data_peer.secrets""#, [], |row| {
                            row.get::<_, String>(0)
                        })
                    })
                })
                .await?;
                return Ok(None);
            }
        }

        tracing::debug!("requesting the note list");
        let notes = cx
            .update(|cx| {
                ext.read_data(cx, |db: &Db| {
                    let mut query =
                        db.prepare(r#"SELECT id, text, done FROM "data_tour.notes" ORDER BY id"#)?;
                    query
                        .query_map([], |row| {
                            Ok(Note {
                                id: row.get(0)?,
                                text: row.get(1)?,
                                done: row.get(2)?,
                            })
                        })?
                        .collect::<rusqlite::Result<Vec<_>>>()
                })
            })
            .await?;
        Ok(Some(notes))
    }
}

struct Card {
    extension: Extension,
    notes: Vec<Note>,
    status: String,
    pending: bool,
    peek_status: Option<String>,
}

impl Card {
    fn request(&mut self, action: Action, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        self.pending = true;
        cx.notify();

        let span = action.span();
        let ext = self.extension.clone();
        cx.spawn(async move |view, cx| {
            async {
                let result = action.run(&ext, cx).await;
                tracing::debug!(ok = result.is_ok(), "request finished");
                let _ = view.update(cx, |card, cx| {
                    card.pending = false;
                    let status = match result {
                        Ok(notes) => {
                            if let Some(notes) = notes {
                                card.notes = notes;
                            }
                            "ok".into()
                        }
                        Err(error) => error_status(error),
                    };
                    match action {
                        Action::Peek => card.peek_status = Some(status),
                        _ => card.status = status,
                    }
                    cx.notify();
                });
            }
            .instrument(span)
            .await;
        })
        .detach();
    }
}

fn error_status(error: DataError) -> String {
    match error {
        DataError::Unavailable => "unavailable".into(),
        DataError::Newer { .. } => "data is from a newer version".into(),
        DataError::Busy => "busy".into(),
        DataError::Sql(ref sql)
            if sql.sqlite_error_code()
                == Some(rusqlite::ErrorCode::AuthorizationForStatementDenied) =>
        {
            "refused".into()
        }
        error => error.to_string(),
    }
}

impl Render for Card {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tracing::trace!("rendering the data tour card");
        let button = |id: &'static str, label, action| {
            let view = cx.weak_entity();
            gpui::div()
                .flex()
                .self_start()
                .debug_selector(|| id.to_string())
                .child(
                    Button::new(id, label)
                        .disabled(self.pending)
                        .on_click(move |_, cx| {
                            let _ = view.update(cx, |card, cx| card.request(action, cx));
                        }),
                )
                .into_any_element()
        };
        TourCard::new()
            .debug_selector(|| "data-tour-card".into())
            .child(
                div()
                    .debug_selector(|| "data-tour-title".into())
                    .child(Headline::new("Data store").size(HeadlineSize::Small)),
            )
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "data-tour-group-0".into())
                    .gap(Space::S8.rems(cx))
                    .child(
                        SectionHeader::new("Database actions")
                            .debug_selector("data-tour-group-0-heading"),
                    )
                    .child(
                        ActionRow::new()
                            .child(CardScroll::focus_target(button(
                                "data-tour-add",
                                "Add note",
                                Action::Add,
                            )))
                            .child(CardScroll::focus_target(button(
                                "data-tour-done",
                                "Mark done",
                                Action::Done,
                            ))),
                    )
                    .child(
                        div()
                            .debug_selector(|| "data-tour-group-0-status".into())
                            .child(StatusLine::new(self.status.clone())),
                    ),
            ))
            .child(CardScroll::reveal_group(
                v_flex()
                    .debug_selector(|| "data-tour-group-1".into())
                    .gap(Space::S8.rems(cx))
                    .child(SectionHeader::new("Notes").debug_selector("data-tour-group-1-heading"))
                    .child(
                        v_flex()
                            .id("data-tour-notes")
                            .role(Role::Group)
                            .aria_label("Notes")
                            .gap(Space::S4.rems(cx))
                            .children(self.notes.iter().map(|note| {
                                let done = if note.done { "done" } else { "not done" };
                                Label::new(format!("{} ({done})", note.text))
                                    .id(("data-tour-note", note.id))
                            })),
                    ),
            ))
            .children(self.peek_status.as_ref().map(|status| {
                CardScroll::reveal_group(
                    v_flex()
                        .debug_selector(|| "data-tour-group-2".into())
                        .gap(Space::S8.rems(cx))
                        .child(
                            SectionHeader::new("Extension isolation")
                                .debug_selector("data-tour-group-2-heading"),
                        )
                        .child(ActionRow::new().child(CardScroll::focus_target(button(
                            "data-tour-peek",
                            "Peek",
                            Action::Peek,
                        ))))
                        .child(
                            div()
                                .debug_selector(|| "data-tour-group-2-status".into())
                                .child(StatusLine::new(status.clone())),
                        ),
                )
            }))
    }
}
