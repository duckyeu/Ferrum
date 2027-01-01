//! The accessibility tree. It is derived from the same elements that are drawn, so
//! assistive technology and automated tests see what the user sees.
use crate::Id;
use crate::editor::Editor;
use crate::element::{Content, Region, Stop, Ui};
use crate::geom::Rect;
use crate::layout::{NONE, X};
use accesskit::{
    Action, AutoComplete, Live, Node, NodeId, TextPosition, TextSelection, TreeId, TreeInfo,
    TreeUpdate,
};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use unicode_segmentation::UnicodeSegmentation;

pub use accesskit::Role;

pub(crate) const ROOT: NodeId = NodeId(1);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Numeric {
    pub value: f64,
    pub min: f64,
    pub max: f64,
    pub step: f64,
}

/// What an element is and means. Everything not set is derived from its content.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Access {
    pub role: Role,
    pub label: Option<Rc<str>>,
    pub value: Option<Rc<str>>,
    pub placeholder: Option<Rc<str>>,
    pub description: Option<Rc<str>>,
    pub shortcut: Option<&'static str>,
    /// Stable name for automated tests.
    pub automation: Option<&'static str>,
    pub selected: Option<bool>,
    pub toggled: Option<bool>,
    pub expanded: Option<bool>,
    pub disabled: bool,
    pub vertical: bool,
    /// Index of an item in its set, and the size of a set on its container.
    pub index: Option<usize>,
    pub count: Option<usize>,
    pub number: Option<Numeric>,
    pub level: Option<usize>,
    /// Changes are announced.
    pub live: bool,
    pub controls: Option<Id>,
    /// The option that arrow keys would activate while the focus stays in a field.
    pub active: Option<Id>,
    /// Selection of a field as character positions: anchor and caret.
    text: Option<(usize, usize)>,
}

impl Access {
    pub(crate) fn field(editor: &Editor) -> Self {
        let hidden = editor.is_hidden().then(|| editor.shown().0);
        let text = hidden.as_deref().unwrap_or(editor.text());
        let count = |to: usize| text[..to.min(text.len())].graphemes(true).count();
        Self {
            role: if editor.is_hidden() {
                Role::PasswordInput
            } else {
                Role::TextInput
            },
            value: Some(text.into()),
            text: Some((count(editor.anchor()), count(editor.caret()))),
            ..Default::default()
        }
    }
}

/// Text inside these belongs to their name.
fn named_by_content(role: Role) -> bool {
    matches!(
        role,
        Role::Button
            | Role::Tab
            | Role::Link
            | Role::MenuItem
            | Role::MenuItemCheckBox
            | Role::MenuItemRadio
            | Role::ListBoxOption
            | Role::ListItem
            | Role::CheckBox
            | Role::RadioButton
            | Role::Switch
            | Role::Heading
            | Role::Label
            | Role::Tooltip
            | Role::Status
    )
}

struct Builder<'a, M> {
    ui: &'a Ui<M>,
    nodes: Vec<(NodeId, Node)>,
    used: HashSet<NodeId>,
    /// Elements without a meaning of their own, and the only thing they contain.
    stand_ins: HashMap<Id, NodeId>,
    links: Vec<Link>,
}

/// A reference to another element. It may only be known after the whole tree is.
struct Link {
    from: usize,
    to: Id,
    active: bool,
}

pub(crate) fn tree<M: Clone + 'static>(ui: &Ui<M>, title: &str) -> TreeUpdate {
    let mut b = Builder {
        ui,
        nodes: Vec::new(),
        used: HashSet::from([ROOT]),
        stand_ins: HashMap::new(),
        links: Vec::new(),
    };
    let mut root = Node::new(Role::Window);
    root.set_label(title);
    root.set_bounds(b.bounds(crate::geom::rect(0.0, 0.0, ui.window.w, ui.window.h)));
    let mut children = Vec::new();
    for layer in &ui.layers {
        b.visit(layer.nodes.start, ROOT, false, &mut children);
    }
    root.set_children(children);
    b.nodes.push((ROOT, root));
    b.connect();
    let focus = NodeId(ui.input.focus.0);
    TreeUpdate {
        focus: if b.used.contains(&focus) { focus } else { ROOT },
        nodes: b.nodes,
        tree: Some(TreeInfo::new(ROOT)),
        tree_id: TreeId::ROOT,
    }
}

impl<M: Clone + 'static> Builder<'_, M> {
    /// Physical pixels relative to the client area.
    fn bounds(&self, r: Rect) -> accesskit::Rect {
        let s = f64::from(self.ui.scale);
        accesskit::Rect {
            x0: f64::from(r.x) * s,
            y0: f64::from(r.y) * s,
            x1: f64::from(r.right()) * s,
            y1: f64::from(r.bottom()) * s,
        }
    }

    /// A reference to something that is not in the tree would be a mistake that readers
    /// of the tree do not forgive, so such references are left out.
    fn connect(&mut self) {
        for link in std::mem::take(&mut self.links) {
            let same = Some(NodeId(link.to.0)).filter(|id| self.used.contains(id));
            let Some(to) = same.or_else(|| self.stand_ins.get(&link.to).copied()) else {
                continue;
            };
            let node = &mut self.nodes[link.from].1;
            if link.active {
                node.set_active_descendant(to);
                node.set_auto_complete(AutoComplete::List);
            } else {
                node.set_controls([to]);
            }
        }
    }

    fn unique(&mut self, id: Id, parent: NodeId, i: usize) -> NodeId {
        let mut id = if id == Id::NONE {
            Id(parent.0).with(i as u64)
        } else {
            id
        };
        while !self.used.insert(NodeId(id.0)) {
            debug_assert!(false, "two elements share the id {id:?}");
            id = id.with(1);
        }
        NodeId(id.0)
    }

    fn text_of(&self, i: usize, out: &mut String) {
        if let Content::Text { layout, .. } = &self.ui.items[i].content
            && !layout.spoken().is_empty()
        {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(layout.spoken());
        }
        let mut child = self.ui.nodes[i].first;
        while child != NONE {
            let c = child as usize;
            child = self.ui.nodes[c].next;
            if self.ui.items[c].access.is_none() {
                self.text_of(c, out);
            }
        }
    }

    fn children(&mut self, i: usize, parent: NodeId, named: bool, out: &mut Vec<NodeId>) {
        let mut child = self.ui.nodes[i].first;
        while child != NONE {
            let c = child as usize;
            child = self.ui.nodes[c].next;
            self.visit(c, parent, named, out);
        }
    }

    fn visit(&mut self, i: usize, parent: NodeId, named: bool, out: &mut Vec<NodeId>) {
        let item = &self.ui.items[i];
        let region = item.act.as_deref().and_then(|a| a.region);
        // Windows describes the caption buttons itself.
        let caption = matches!(
            region,
            Some(Region::Minimize | Region::Maximize | Region::Close)
        );
        if item.look.opacity <= 0.0 || caption {
            return;
        }
        let rect = self.ui.nodes[i].rect();
        let Some(a) = &item.access else {
            if let Content::Text { layout, .. } = &item.content {
                if !named && !layout.spoken().is_empty() {
                    let mut node = Node::new(Role::Label);
                    node.set_value(layout.spoken());
                    node.set_bounds(self.bounds(rect));
                    let id = self.unique(item.id, parent, i);
                    self.nodes.push((id, node));
                    out.push(id);
                }
            } else {
                let before = out.len();
                self.children(i, parent, named, out);
                if item.id != Id::NONE && out.len() == before + 1 {
                    self.stand_ins.insert(item.id, out[before]);
                }
            }
            return;
        };
        let id = self.unique(item.id, parent, i);
        let mut node = Node::new(a.role);
        node.set_bounds(self.bounds(rect));
        match &a.label {
            // The name of a text is what it says. Windows ignores a label here.
            Some(label) if a.role == Role::Label => node.set_value(&**label),
            Some(label) => node.set_label(&**label),
            None if named_by_content(a.role) => {
                let mut text = String::new();
                self.text_of(i, &mut text);
                if a.role == Role::Label {
                    node.set_value(text);
                } else {
                    node.set_label(text);
                }
            }
            None => {}
        }
        if let Some(v) = &a.value {
            node.set_value(&**v);
        }
        if let Some(v) = &a.placeholder {
            node.set_placeholder(&**v);
        }
        if let Some(v) = &a.description {
            node.set_description(&**v);
        }
        if let Some(v) = a.shortcut {
            node.set_keyboard_shortcut(v);
        }
        if let Some(v) = a.automation {
            node.set_author_id(v);
        }
        if let Some(v) = a.selected {
            node.set_selected(v);
        }
        if let Some(v) = a.toggled {
            node.set_toggled(v.into());
        }
        if let Some(v) = a.expanded {
            node.set_expanded(v);
        }
        if a.disabled {
            node.set_disabled();
        }
        if let Some(v) = a.index {
            node.set_position_in_set(v);
        }
        if let Some(v) = a.count {
            node.set_size_of_set(v);
        }
        if let Some(v) = a.level {
            node.set_level(v);
        }
        if a.live {
            node.set_live(Live::Polite);
        }
        if a.vertical {
            node.set_orientation(accesskit::Orientation::Vertical);
        }
        if let Some(n) = a.number {
            node.set_numeric_value(n.value);
            node.set_min_numeric_value(n.min);
            node.set_max_numeric_value(n.max);
            node.set_numeric_value_step(n.step);
        }
        if let Some(act) = item.act.as_deref().filter(|act| !act.disabled) {
            if act.click.is_some() || act.press.is_some() {
                node.add_action(Action::Click);
            }
            if act.menu.is_some() {
                node.add_action(Action::ShowContextMenu);
            }
            if act.stop != Stop::No {
                node.add_action(Action::Focus);
                node.add_action(Action::ScrollIntoView);
            }
            if act.adjust.is_some() {
                node.add_action(Action::SetValue);
                node.add_action(Action::Increment);
                node.add_action(Action::Decrement);
            }
        }
        let mut children = Vec::new();
        if let (Some((anchor, caret)), Content::Field(field)) = (a.text, &item.content) {
            node.add_action(Action::SetValue);
            node.add_action(Action::SetTextSelection);
            let run = self.unique(Id(id.0).with(u64::MAX), id, i);
            let at = |character_index| TextPosition {
                node: run,
                character_index,
            };
            node.set_text_selection(TextSelection {
                anchor: at(anchor),
                focus: at(caret),
            });
            let run_node = self.text_run(field, a.value.as_deref().unwrap_or(""), i);
            self.nodes.push((run, run_node));
            children.push(run);
        } else {
            let named = named || named_by_content(a.role);
            self.children(i, id, named, &mut children);
        }
        node.set_children(children);
        for (to, active) in [(a.controls, false), (a.active, true)] {
            let from = self.nodes.len();
            self.links.extend(to.map(|to| Link { from, to, active }));
        }
        self.nodes.push((id, node));
        out.push(id);
    }

    fn text_run(&self, field: &crate::element::Field, text: &str, i: usize) -> Node {
        let mut node = Node::new(Role::TextRun);
        let rect = self.ui.nodes[i].rect();
        let scroll = self
            .ui
            .fields
            .get(&self.ui.items[i].id)
            .copied()
            .unwrap_or(0.0);
        node.set_bounds(self.bounds(crate::geom::rect(
            rect.x - scroll,
            rect.y,
            field.layout.size.w,
            rect.h,
        )));
        node.set_value(text);
        let mut lengths = Vec::new();
        let mut positions = Vec::new();
        let mut words = Vec::new();
        let mut space = true;
        for (index, (at, g)) in text.grapheme_indices(true).enumerate() {
            lengths.push(g.len() as u8);
            positions.push(field.layout.x_at(at) * self.ui.scale);
            let blank = g.chars().all(char::is_whitespace);
            if space && !blank {
                words.push(index as u8);
            }
            space = blank;
        }
        // Compositions are shown inside the text but are not part of its value.
        if field.layout.text() == text {
            let end = field.layout.size.w * self.ui.scale;
            let ends = positions.iter().skip(1).copied().chain([end]);
            let widths: Vec<f32> = positions
                .iter()
                .zip(ends)
                .map(|(a, b)| (b - a).max(0.0))
                .collect();
            node.set_character_positions(positions);
            node.set_character_widths(widths);
        }
        if lengths.len() <= usize::from(u8::MAX) {
            node.set_word_starts(words);
        }
        node.set_character_lengths(lengths);
        node.set_text_direction(accesskit::TextDirection::LeftToRight);
        node
    }
}

const _: () = assert!(X == 0);
