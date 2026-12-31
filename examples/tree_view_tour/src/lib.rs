//! In-memory review cases for the tree view.
#![cfg(feature = "dev")]

use gpui::{
    AnyElement, App, AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement,
    ParentElement, Rems, Render, Styled, Subscription, Window, div,
};
use std::{cell::Cell, collections::HashSet, rc::Rc, time::Duration};
use yard_shell::Extension;
use yard_ui::{
    ActionRow, Button, Card, CardScroll, Headline, HeadlineSize, Reveal, SectionHeader, Space,
    StatusLine, TreeChildren, TreeEdit, TreeLoader, TreeNode, TreeSelectionMode, TreeView,
    TreeViewError, TreeViewEvent, v_flex,
};

const VARIABLE: &str = "TREE_VIEW_TOUR";
const DEEP_NODE: usize = 81_903;
const DEEP_NODE_ANCESTORS: [usize; 3] = [80_000, 81_901, 81_902];

type Tree = TreeView<usize>;
type Node = TreeNode<usize>;

pub fn init(cx: &mut App, extension: &Extension) {
    let owner = extension.clone();
    crate::tour_page::register(
        cx,
        extension,
        "tree_view_tour",
        "Tree view",
        "TREE_VIEW_TOUR",
        &["large", "lazy", "selection", "empty", "edit"],
        move |_selected_case, _window, cx| {
            let _extension = &owner;

            let case = std::ffi::OsString::from(_selected_case);
            let create = match case.to_str() {
                Some("large") => Tour::large,
                Some("lazy") => Tour::lazy,
                Some("selection") => Tour::selection,
                Some("empty") => Tour::empty,
                Some("edit") => Tour::edit,
                _ => {
                    log::warn!("Unknown {VARIABLE} case {case:?}");
                    tracing::warn!(variable = VARIABLE, "unknown tree view tour case");
                    return None;
                }
            };
            let _span = tracing::info_span!("tree-view-tour-init").entered();
            let view: gpui::AnyView = {
                let tour = cx.new(create);
                cx.new(|_| CardScroll::new(tour).with_title(|_| "Tree view".into()))
                    .into()
            };

            tracing::debug!("placed the tree view tour card");
            Some(view)
        },
    );
}

fn node(id: usize, label: impl Into<gpui::SharedString>, children: TreeChildren<usize>) -> Node {
    Node {
        id,
        label: label.into(),
        data: (),
        children,
    }
}

fn large_nodes() -> Vec<Node> {
    // Each root accounts for 10,000 nodes. IDs follow preorder so the jump target
    // has a known position after expanding all the branches.
    (0..10)
        .map(|root| {
            let root_id = root * 10_000;
            let children = (0..100)
                .map(|branch| {
                    let branch_id = root_id + 1 + branch * 100;
                    let end = (branch_id + 100).min(root_id + 10_000);
                    let subfolder_id = branch_id + 1;
                    let nested_folder_id = branch_id + 2;
                    let files = (nested_folder_id + 1..end)
                        .map(|id| node(id, format!("File {id}"), TreeChildren::Leaf))
                        .collect();
                    let nested_folder = node(
                        nested_folder_id,
                        format!("Nested folder {}", branch + 1),
                        TreeChildren::Loaded(files),
                    );
                    let subfolder = node(
                        subfolder_id,
                        format!("Subfolder {}", branch + 1),
                        TreeChildren::Loaded(vec![nested_folder]),
                    );
                    node(
                        branch_id,
                        format!("Folder {}", branch + 1),
                        TreeChildren::Loaded(vec![subfolder]),
                    )
                })
                .collect();
            node(
                root_id,
                format!("Workspace {}", root + 1),
                TreeChildren::Loaded(children),
            )
        })
        .collect()
}

const LAZY_FOLDER_LABELS: [&str; 4] = ["Projects", "Empty folder", "Slow folder", "Failing folder"];
const PROJECT_LABELS: [&str; 4] = ["Design", "Engineering", "Research", "Shared"];

fn lazy_nodes() -> Vec<Node> {
    LAZY_FOLDER_LABELS
        .into_iter()
        .enumerate()
        .map(|(id, label)| node(id, label, TreeChildren::Lazy))
        .collect()
}

fn lazy_loader() -> TreeLoader<usize, ()> {
    let fail_once = Rc::new(Cell::new(true));
    Rc::new(move |&id, cx| {
        let delay = if id == 2 {
            Duration::from_secs(8)
        } else {
            Duration::from_millis(800)
        };
        let fail_once = fail_once.clone();
        let timer = cx.background_executor().timer(delay);
        cx.spawn(async move |_| {
            timer.await;
            match id {
                0 => Ok(PROJECT_LABELS
                    .into_iter()
                    .enumerate()
                    .map(|(id, label)| node(10 + id, label, TreeChildren::Leaf))
                    .collect()),
                1 => Ok(Vec::new()),
                2 => Ok(vec![node(20, "Archive", TreeChildren::Leaf)]),
                3 if fail_once.replace(false) => Err("Folder unavailable".into()),
                3 => Ok(vec![node(30, "Recovered files", TreeChildren::Leaf)]),
                _ => unreachable!("only fixture folders load children"),
            }
        })
    })
}

const SELECTION_LABELS: [&str; 12] = [
    "Projects",
    "Archive",
    "Library",
    "Notes",
    "Alpha",
    "Alpine",
    "Design",
    "Artwork",
    "Budget",
    "Draft",
    "Reference",
    "Templates",
];

fn selection_nodes() -> Vec<Node> {
    [(0, 4..7), (1, 7..9), (2, 9..12), (3, 0..0)]
        .into_iter()
        .map(|(id, children)| {
            let children = if children.is_empty() {
                TreeChildren::Leaf
            } else {
                TreeChildren::Loaded(
                    children
                        .map(|id| node(id, SELECTION_LABELS[id], TreeChildren::Leaf))
                        .collect(),
                )
            };
            node(id, SELECTION_LABELS[id], children)
        })
        .collect()
}

struct Example {
    id: &'static str,
    tree: Entity<Tree>,
    _changes: Subscription,
}

impl Example {
    fn new(
        id: &'static str,
        label: impl Into<gpui::SharedString>,
        nodes: Vec<Node>,
        configure: impl FnOnce(Tree) -> Tree,
        cx: &mut Context<Tour>,
    ) -> Self {
        let tree = cx.new(|cx| {
            configure(
                Tree::new(id, nodes, cx)
                    .expect("tour fixtures have unique IDs")
                    .with_aria_label(label),
            )
        });
        Self {
            id,
            _changes: cx.observe(&tree, |_, _, cx| cx.notify()),
            tree,
        }
    }

    fn viewport(&self, height: Rems) -> gpui::Div {
        let id = self.id;
        div()
            .debug_selector(move || id.into())
            .w_full()
            .h(height)
            .child(self.tree.clone())
    }
}

struct SelectionExample {
    mode: &'static str,
    example: Example,
    last_event: Rc<Cell<&'static str>>,
    _events: Subscription,
}

impl SelectionExample {
    fn new(
        id: &'static str,
        mode: &'static str,
        selection: TreeSelectionMode,
        cx: &mut Context<Tour>,
    ) -> Self {
        let example = Example::new(
            id,
            format!("Tree view · {mode}"),
            selection_nodes(),
            |tree| tree.with_selection_mode(selection),
            cx,
        );
        let last_event = Rc::new(Cell::new("none"));
        let event_text = last_event.clone();
        let events = cx.subscribe(&example.tree, move |_, _, event, cx| {
            event_text.set(match event {
                TreeViewEvent::ActiveChanged { .. } => "active changed",
                TreeViewEvent::SelectionChanged { .. } => "selection changed",
                TreeViewEvent::ExpandedChanged { expanded: true, .. } => "expanded",
                TreeViewEvent::ExpandedChanged {
                    expanded: false, ..
                } => "collapsed",
                TreeViewEvent::Activated { .. } => "activated",
                TreeViewEvent::ChildrenLoaded { .. } => "children loaded",
                TreeViewEvent::LoadFailed { .. } => "load failed",
            });
            cx.notify();
        });
        Self {
            mode,
            example,
            last_event,
            _events: events,
        }
    }

    fn group(&self, index: usize, cx: &App) -> AnyElement {
        let tree = self.example.tree.read(cx);
        let active = tree.active_id().map_or("none", |&id| SELECTION_LABELS[id]);
        let selected = tree.selected_ids();
        let names: Vec<_> = SELECTION_LABELS
            .into_iter()
            .enumerate()
            .filter_map(|(id, label)| selected.contains(&id).then_some(label))
            .take(2)
            .collect();
        let selection = if names.is_empty() {
            "none".into()
        } else if selected.len() > names.len() {
            format!("{} +{}", names.join(", "), selected.len() - names.len())
        } else {
            names.join(", ")
        };
        group(
            index,
            self.mode,
            self.example.viewport(Space::S48.rems(cx) * 3.),
            None,
            format!(
                "{} · selected: {selection} · active: {active} · event: {}",
                self.mode,
                self.last_event.get(),
            ),
            cx,
        )
    }
}

fn projects() -> Vec<Node> {
    vec![node(0, LAZY_FOLDER_LABELS[0], TreeChildren::Lazy)]
}

#[derive(Clone, Copy)]
enum EditAction {
    Add(usize),
    Rename,
    MoveUp,
    Remove,
    Refresh,
}

impl EditAction {
    fn apply(
        self,
        tree: &mut Tree,
        selected: Option<&HashSet<usize>>,
        next: &mut usize,
        cx: &mut Context<Tree>,
    ) -> Result<&'static str, TreeViewError> {
        match self {
            Self::Refresh => {
                tree.set_roots(projects(), cx)?;
                return Ok("Roots refreshed");
            }
            Self::Add(count) => {
                let end = *next + count;
                tree.edit(
                    (*next..end).map(|id| TreeEdit::Insert {
                        parent: Some(0),
                        index: usize::MAX,
                        node: node(id, format!("Project {id}"), TreeChildren::Leaf),
                    }),
                    cx,
                )?;
                *next = end;
                tree.expand(&0, cx);
                tree.set_active(&(end - 1), Reveal::Nearest, cx);
                return Ok(if count == 1 {
                    "Project added"
                } else {
                    "Five projects added"
                });
            }
            _ => {}
        }
        let active = tree
            .active_id()
            .or_else(|| tree.visible_id_at(tree.visible_count() - 1));
        let mut edits = Vec::new();
        // Work in display order so moving adjacent projects preserves their order.
        for row in 1..tree.visible_count() {
            let Some(&id) = tree.visible_id_at(row) else {
                continue;
            };
            if !selected.map_or(active == Some(&id), |rows| rows.contains(&id)) {
                continue;
            }
            edits.push(match self {
                Self::Rename => {
                    let label = format!("Renamed project {}", *next);
                    *next += 1;
                    TreeEdit::Rename {
                        id,
                        label: label.into(),
                    }
                }
                Self::MoveUp if row == 1 => return Ok("Already first"),
                Self::MoveUp => TreeEdit::Move {
                    id,
                    parent: Some(0),
                    index: row - 2,
                },
                Self::Remove => TreeEdit::Remove { id },
                Self::Add(_) | Self::Refresh => unreachable!(),
            });
        }
        if edits.is_empty() {
            return Ok("Open Projects and choose a project");
        }
        tree.edit(edits, cx)?;
        Ok("Applied")
    }
}

struct EditExample {
    example: Example,
    next: usize,
    status: String,
}

enum Tour {
    Large { example: Example, guides: bool },
    Lazy(Example),
    Selection([SelectionExample; 3]),
    Empty { empty: Example, one: Example },
    Edit(EditExample),
}

impl Tour {
    fn edit(cx: &mut Context<Self>) -> Self {
        let tour = cx.weak_entity();
        let example = Example::new(
            "tree-view-tour-edit",
            "Editable projects",
            projects(),
            |tree| {
                tree.with_loader(lazy_loader())
                    .with_selection_mode(TreeSelectionMode::Multiple)
                    .with_row_menu(move |mut menu, target, _, _| {
                        if target.row == 0 {
                            return menu;
                        }
                        for (label, action) in [
                            ("Rename", EditAction::Rename),
                            ("Move up", EditAction::MoveUp),
                            ("Remove", EditAction::Remove),
                        ] {
                            let rows = target.rows.clone();
                            let tour = tour.clone();
                            menu = menu.entry(label, move |_, cx| {
                                if let Some(tour) = tour.upgrade() {
                                    tour.update(cx, |tour, cx| {
                                        tour.run_edit(label, action, Some(&rows), cx)
                                    });
                                }
                            });
                        }
                        menu
                    })
            },
            cx,
        );
        example.tree.update(cx, |tree, cx| tree.expand(&0, cx));
        Self::Edit(EditExample {
            example,
            next: 10 + PROJECT_LABELS.len(),
            status: "Right-click a project or press Shift-F10 to edit the selection".into(),
        })
    }

    fn run_edit(
        &mut self,
        label: &str,
        action: EditAction,
        rows: Option<&HashSet<usize>>,
        cx: &mut Context<Self>,
    ) {
        if let Self::Edit(edit) = self {
            let result = edit
                .example
                .tree
                .update(cx, |tree, cx| action.apply(tree, rows, &mut edit.next, cx));
            edit.status = match result {
                Ok(message) => format!("{label} · {message}"),
                Err(error) => format!("{label} · {error}"),
            };
            cx.notify();
        }
    }

    fn edit_group(edit: &EditExample, cx: &mut Context<Self>) -> AnyElement {
        let mut actions = ActionRow::new();
        for (id, label, action) in [
            ("tree-view-tour-add", "Add", EditAction::Add(1)),
            ("tree-view-tour-rename", "Rename", EditAction::Rename),
            ("tree-view-tour-move-up", "Move up", EditAction::MoveUp),
            ("tree-view-tour-remove", "Remove", EditAction::Remove),
            ("tree-view-tour-five", "Five edits", EditAction::Add(5)),
            ("tree-view-tour-refresh", "Refresh", EditAction::Refresh),
        ] {
            let click = cx.listener(move |tour, _: &(), _, cx| {
                tour.run_edit(label, action, None, cx);
            });
            actions = actions.child(button(id, label, move |window, cx| click(&(), window, cx)));
        }
        group(
            0,
            "Edit projects",
            edit.example.viewport(Space::S48.rems(cx) * 5.),
            Some(actions),
            format!(
                "{} · {} visible rows",
                edit.status,
                edit.example.tree.read(cx).visible_count()
            ),
            cx,
        )
    }

    fn large(cx: &mut Context<Self>) -> Self {
        Self::Large {
            example: Example::new(
                "tree-view-tour-large",
                "Tree view",
                large_nodes(),
                |tree| tree,
                cx,
            ),
            guides: true,
        }
    }

    fn lazy(cx: &mut Context<Self>) -> Self {
        Self::Lazy(Example::new(
            "tree-view-tour-lazy",
            "Lazy folders",
            lazy_nodes(),
            |tree| tree.with_loader(lazy_loader()),
            cx,
        ))
    }

    fn selection(cx: &mut Context<Self>) -> Self {
        Self::Selection([
            SelectionExample::new(
                "tree-view-tour-single",
                "Single",
                TreeSelectionMode::Single,
                cx,
            ),
            SelectionExample::new(
                "tree-view-tour-multiple",
                "Multiple",
                TreeSelectionMode::Multiple,
                cx,
            ),
            SelectionExample::new("tree-view-tour-none", "None", TreeSelectionMode::None, cx),
        ])
    }

    fn empty(cx: &mut Context<Self>) -> Self {
        Self::Empty {
            empty: Example::new(
                "tree-view-tour-empty",
                "Empty tree",
                vec![],
                |tree| tree,
                cx,
            ),
            one: Example::new(
                "tree-view-tour-one",
                "One node",
                vec![node(0, "The only node", TreeChildren::Leaf)],
                |tree| tree,
                cx,
            ),
        }
    }

    fn large_group(example: &Example, guides: bool, cx: &mut Context<Self>) -> AnyElement {
        let expand = example.tree.clone();
        let collapse = example.tree.clone();
        let jump = example.tree.clone();
        let actions = ActionRow::new()
            .child(button(
                "tree-view-tour-expand-all",
                "Expand all",
                move |_, cx| {
                    expand.update(cx, Tree::expand_all);
                },
            ))
            .child(button(
                "tree-view-tour-collapse-all",
                "Collapse all",
                move |_, cx| {
                    collapse.update(cx, Tree::collapse_all);
                },
            ))
            .child(button(
                "tree-view-tour-jump-deep",
                "Jump to deep node",
                move |window, cx| {
                    jump.update(cx, |tree, cx| {
                        for ancestor in DEEP_NODE_ANCESTORS {
                            tree.expand(&ancestor, cx);
                        }
                        tree.focus_handle(cx).focus(window, cx);
                        tree.set_active(&DEEP_NODE, Reveal::Nearest, cx);
                    });
                },
            ))
            .child(button("tree-view-tour-indent-guides", "Indent guides", {
                let toggle = cx.listener(|tour, _: &(), _, cx| {
                    if let Self::Large { example, guides } = tour {
                        *guides = !*guides;
                        example
                            .tree
                            .update(cx, |tree, cx| tree.set_show_indent_guides(*guides, cx));
                    }
                });
                move |window, cx| toggle(&(), window, cx)
            }));
        let tree = example.tree.read(cx);
        let built = tree.built_range();
        let status = format!(
            "Visible {} · Active depth {} · Built {}..{}",
            tree.visible_count(),
            tree.active_depth().unwrap_or(0),
            built.start,
            built.end,
        );
        let tour = cx.entity_id();
        let measured = example.tree.clone();
        let viewport = example
            .viewport(Space::S48.rems(cx) * 5.)
            .on_children_prepainted(move |_, _, cx| {
                if measured.read(cx).built_range() != built {
                    cx.defer(move |cx| cx.notify(tour));
                }
            });
        group(
            0,
            if guides {
                "Large tree · Guides on"
            } else {
                "Large tree · Guides off"
            },
            viewport,
            Some(actions),
            status,
            cx,
        )
    }

    fn lazy_group(example: &Example, cx: &App) -> AnyElement {
        let reload = example.tree.clone();
        let tree = reload.read(cx);
        let target = tree
            .active_id()
            .copied()
            .filter(|&id| id < LAZY_FOLDER_LABELS.len());
        let label = target.map_or_else(
            || "Reload".into(),
            |id| format!("Reload {}", LAZY_FOLDER_LABELS[id]),
        );
        let id = "tree-view-tour-reload";
        let button = Button::new(id, label)
            .disabled(target.is_none())
            .on_click(move |_, cx| {
                if let Some(id) = target {
                    reload.update(cx, |tree, cx| tree.reload_children(&id, cx));
                }
            });
        let actions = ActionRow::new().child(button_control(id, button));
        group(
            0,
            "Lazy folders",
            example.viewport(Space::S48.rems(cx) * 5.),
            Some(actions),
            format!("{} visible rows", example.tree.read(cx).visible_count()),
            cx,
        )
    }
}

fn button(
    id: &'static str,
    title: &'static str,
    click: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    button_control(id, Button::new(id, title).on_click(click))
}

fn button_control(id: &'static str, button: Button) -> impl IntoElement {
    CardScroll::focus_target(div().debug_selector(move || id.into()).child(button))
}

fn group(
    index: usize,
    title: &'static str,
    content: impl IntoElement,
    actions: Option<ActionRow>,
    status: String,
    cx: &App,
) -> AnyElement {
    let id = format!("tree-view-tour-group-{index}");
    let status_id = format!("{id}-status");
    let heading_id = [
        "tree-view-tour-group-0-heading",
        "tree-view-tour-group-1-heading",
        "tree-view-tour-group-2-heading",
    ][index];
    CardScroll::reveal_group(
        v_flex()
            .debug_selector(move || id)
            .gap(Space::S8.rems(cx))
            .child(SectionHeader::new(title).debug_selector(heading_id))
            .child(CardScroll::focus_target(content))
            .children(actions)
            .child(
                div()
                    .debug_selector(move || status_id)
                    .child(StatusLine::new(status).id(("tree-view-status", index))),
            ),
    )
    .into_any_element()
}

impl Render for Tour {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let groups = match self {
            Self::Large { example, guides } => vec![Self::large_group(example, *guides, cx)],
            Self::Lazy(example) => vec![Self::lazy_group(example, cx)],
            Self::Edit(edit) => vec![Self::edit_group(edit, cx)],
            Self::Selection(examples) => examples
                .iter()
                .enumerate()
                .map(|(index, example)| example.group(index, cx))
                .collect(),
            Self::Empty { empty, one } => {
                let tree = one.tree.clone();
                let actions = ActionRow::new().child(button(
                    "tree-view-tour-remove-active",
                    "Remove active",
                    move |window, cx| {
                        tree.update(cx, |tree, cx| {
                            if tree.active_id().is_some() {
                                tree.set_roots(Vec::new(), cx)
                                    .expect("empty roots have no duplicates");
                            }
                            tree.focus_handle(cx).focus(window, cx);
                        });
                    },
                ));
                let height = Space::S32.rems(cx);
                vec![
                    group(
                        0,
                        "Empty tree",
                        empty.viewport(height),
                        None,
                        "0 nodes".into(),
                        cx,
                    ),
                    group(
                        1,
                        "One node",
                        one.viewport(height),
                        Some(actions),
                        format!("{} nodes", one.tree.read(cx).visible_count()),
                        cx,
                    ),
                ]
            }
        };
        Card::new()
            .id("tree-view-tour-card")
            .debug_selector(|| "tree-view-tour-card".into())
            .flex_none()
            .child(
                div()
                    .debug_selector(|| "tree-view-tour-title".into())
                    .child(Headline::new("Tree view").size(HeadlineSize::Small)),
            )
            .children(groups)
    }
}

#[path = "../../tour_page.rs"]
mod tour_page;
