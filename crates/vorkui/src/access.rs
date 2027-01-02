//! Accessibility work starts on the first assistive client request. Text
//! fragments can contribute semantic children independent of line wrapping.
use crate::*;
pub use accesskit::{self, Action as AccessibleAction, Role, Toggled};
use accesskit::{ActionRequest, Node, NodeId, Rect, TreeUpdate};
use std::{collections::HashMap, hash::Hash, rc::Rc};
const ROOT: NodeId = NodeId(1);

pub(crate) struct Semantics(Node, bool);
impl Semantics {
    pub(crate) fn is_control(&self) -> bool {
        !self.0.is_disabled()
            && matches!(
                self.0.role(),
                Role::Button
                    | Role::Link
                    | Role::Switch
                    | Role::Tab
                    | Role::MenuItem
                    | Role::CheckBox
                    | Role::RadioButton
                    | Role::ListBoxOption
            )
    }
}
impl Div {
    #[cfg(feature = "test-support")]
    pub fn accessibility_node(&self) -> Option<&Node> {
        self.semantics.as_ref().map(|s| &s.0)
    }
    fn aria(&mut self) -> &mut Node {
        &mut self
            .semantics
            .get_or_insert_with(|| Box::new(Semantics(Node::new(Role::GenericContainer), false)))
            .0
    }
    pub fn role(mut self, role: Role) -> Self {
        self.aria().set_role(role);
        self
    }
    pub fn aria_label(mut self, text: impl AsRef<str>) -> Self {
        self.aria().set_label(text.as_ref());
        self
    }
    pub fn aria_description(mut self, text: impl AsRef<str>) -> Self {
        self.aria().set_description(text.as_ref());
        self
    }
    pub fn aria_value(mut self, text: impl AsRef<str>) -> Self {
        self.aria().set_value(text.as_ref());
        self
    }
    pub fn aria_keyshortcuts(mut self, text: impl AsRef<str>) -> Self {
        self.aria().set_keyboard_shortcut(text.as_ref());
        self
    }
    pub fn aria_disabled(mut self, disabled: bool) -> Self {
        if disabled {
            self.aria().set_disabled();
        }
        self
    }
    pub fn aria_active_descendant(mut self) -> Self {
        self.aria();
        self.semantics.as_mut().unwrap().1 = true;
        self
    }
    pub fn aria_selected(mut self, selected: bool) -> Self {
        self.aria().set_selected(selected);
        self
    }
    pub fn aria_expanded(mut self, open: bool) -> Self {
        self.aria().set_expanded(open);
        self
    }
    pub fn aria_toggled(mut self, on: Toggled) -> Self {
        self.aria().set_toggled(on);
        self
    }
    pub fn aria_numeric_value(mut self, n: f64) -> Self {
        self.aria().set_numeric_value(n);
        self
    }
    pub fn aria_min_numeric_value(mut self, n: f64) -> Self {
        self.aria().set_min_numeric_value(n);
        self
    }
    pub fn aria_max_numeric_value(mut self, n: f64) -> Self {
        self.aria().set_max_numeric_value(n);
        self
    }
    pub fn aria_numeric_value_step(mut self, n: f64) -> Self {
        self.aria().set_numeric_value_step(n);
        self
    }
}

pub struct A11ySubtreeBuilder {
    scope: u64,
    extra: Vec<(NodeId, Node)>,
}
impl A11ySubtreeBuilder {
    pub(crate) fn new(scope: u64) -> Self {
        Self {
            scope,
            extra: vec![],
        }
    }
    pub fn synthetic_node_id(&self, key: impl Hash) -> NodeId {
        NodeId(fingerprint((self.scope, key)) | (1 << 63))
    }
    pub fn push_child(&mut self, id: NodeId, node: Node) -> bool {
        self.extra.push((id, node));
        true
    }
}

type Handler = Rc<dyn Fn(&ActionRequest, &mut Window, &mut App)>;
#[derive(Default)]
pub(crate) struct Tree {
    pub enabled: bool,
    nodes: Vec<(NodeId, Node)>,
    parents: Vec<usize>,
    actions: HashMap<(NodeId, AccessibleAction), Handler>,
    regions: HashMap<NodeId, usize>,
    occurrences: HashMap<u64, usize>,
    scale: f32,
}
impl Tree {
    pub fn start(&mut self, b: Bounds<Pixels>, scale: f32) {
        if !self.enabled {
            return;
        }
        self.scale = scale;
        self.parents.clear();
        self.nodes.clear();
        self.actions.clear();
        self.regions.clear();
        self.occurrences.clear();
        let mut root = Node::new(Role::Window);
        root.set_bounds(self.rect(b));
        self.nodes.push((ROOT, root));
        self.parents.push(0);
    }
    fn rect(&self, b: Bounds<Pixels>) -> Rect {
        let b = b.map(|v| (v * self.scale).to_f64());
        Rect {
            x0: b.left(),
            x1: b.right(),
            y0: b.top(),
            y1: b.bottom(),
        }
    }
    fn insert(&mut self, mut node: Node, b: Bounds<Pixels>, scope: Option<u64>) -> NodeId {
        // Native clicks can arrive after another draw. Inserting a tool row
        // must never turn a pending click into a click on the next control.
        // Reserve the high bit for synthetic children and low IDs for text.
        let id = if let Some(scope) = scope {
            let key = fingerprint((scope, node.role(), node.label()));
            let ordinal = self.occurrences.entry(key).or_default();
            let id = NodeId((1 << 62) | (fingerprint((key, *ordinal)) >> 2));
            *ordinal += 1;
            id
        } else {
            NodeId(1 + self.nodes.len() as u64)
        };
        node.set_bounds(self.rect(b));
        let parent = *self.parents.last().unwrap();
        self.nodes[parent].1.push_child(id);
        self.nodes.push((id, node));
        id
    }
    pub fn insert_group(&mut self, role: Role, b: Bounds<Pixels>, builder: A11ySubtreeBuilder) {
        let mut parent = Node::new(role);
        parent.set_children(builder.extra.iter().map(|(id, _)| *id).collect::<Vec<_>>());
        self.insert(parent, b, Some(builder.scope));
        self.nodes.extend(builder.extra);
    }
    pub fn push(&mut self, s: &Semantics, b: Bounds<Pixels>, scope: u64, region: Option<usize>) {
        let mut node = s.0.clone();
        if !node.is_disabled() && region.is_some() {
            node.add_action(AccessibleAction::Focus);
            if s.is_control() {
                node.add_action(AccessibleAction::Click);
            }
        }
        let id = self.insert(node, b, Some(scope));
        if s.1
            && let Some(&parent) = self.parents.last()
        {
            self.nodes[parent].1.set_active_descendant(id);
        }
        if !s.0.is_disabled()
            && let Some(i) = region
        {
            self.regions.insert(id, i);
        }
        self.parents.push(self.nodes.len() - 1);
    }
    pub fn pop(&mut self) {
        self.parents.pop();
    }
    pub fn text(&mut self, b: Bounds<Pixels>, value: &str) {
        if value.is_empty() {
            return;
        }
        let mut node = Node::new(Role::Label);
        node.set_value(value);
        self.insert(node, b, None);
    }
    pub fn take_update(
        &mut self,
        frame: &cache::Frame,
        focused: Option<&FocusHandle>,
    ) -> TreeUpdate {
        let focus = self
            .regions
            .iter()
            .find_map(|(id, &i)| {
                let handle = frame.regions.get(i)?.rules.focus.as_ref()?;
                (Some(handle) == focused).then_some(*id)
            })
            .unwrap_or(ROOT);
        TreeUpdate {
            nodes: std::mem::take(&mut self.nodes),
            tree: Some(accesskit::Tree::new(ROOT)),
            tree_id: accesskit::TreeId::ROOT,
            focus,
        }
    }
}
impl Window {
    pub fn on_a11y_action(
        &mut self,
        id: NodeId,
        action: AccessibleAction,
        handle: impl Fn(&ActionRequest, &mut Window, &mut App) + 'static,
    ) {
        if self.access.enabled {
            self.access.actions.insert((id, action), Rc::new(handle));
        }
    }
    pub(crate) fn accessibility_action(&mut self, req: ActionRequest, cx: &mut App) {
        if let Some(handle) = self
            .access
            .actions
            .get(&(req.target_node, req.action))
            .cloned()
        {
            handle(&req, self, cx);
            return;
        }
        let Some(&i) = self.access.regions.get(&req.target_node) else {
            return;
        };
        let Some(r) = self.frame.regions.get(i).cloned() else {
            return;
        };
        match req.action {
            AccessibleAction::Focus => {
                if let Some(handle) = &r.rules.focus {
                    self.focus(handle, cx);
                }
            }
            AccessibleAction::Click if r.rules.control => {
                self.activate_control(i, Modifiers::default(), cx);
            }
            _ => {}
        }
    }
    #[cfg(feature = "test-support")]
    pub fn debug_a11y_tree_json(&self) -> Option<String> {
        if !self.access.enabled {
            return None;
        }
        let mut nodes = serde_json::Map::new();
        for (id, n) in &self.access.nodes {
            nodes.insert(id.0.to_string(),serde_json::json!({
                "accesskit_id":id.0.to_string(),
                "aria":{"role":format!("{:?}",n.role()),"value":n.value(),"label":n.label(),"description":n.description()},
                "children":n.children().iter().map(|child|child.0.to_string()).collect::<Vec<_>>()
            }));
        }
        Some(serde_json::json!({"nodes":nodes}).to_string())
    }
}

pub(crate) struct Delegate(pub WindowId);
impl accesskit::ActivationHandler for Delegate {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        platform::post(self.0, |w, _| {
            w.access.enabled = true;
            w.refresh();
        });
        None
    }
}
impl accesskit::ActionHandler for Delegate {
    fn do_action(&mut self, request: ActionRequest) {
        platform::post(self.0, move |w, cx| w.accessibility_action(request, cx));
    }
}

#[test]
fn delayed_accessibility_clicks_stay_with_their_control() {
    let mut tree = Tree {
        enabled: true,
        ..Tree::default()
    };
    let bounds = Bounds::default();
    let draw = |tree: &mut Tree, scope, index, disabled| {
        let mut button = Node::new(Role::Button);
        button.set_label("Open report");
        if disabled {
            button.set_disabled();
        }
        tree.push(&Semantics(button, false), bounds, scope, Some(index));
        tree.pop();
        tree.nodes.last().unwrap().0
    };
    tree.start(bounds, 1.);
    let first = draw(&mut tree, 7, 0, false);
    tree.start(bounds, 1.);
    tree.text(bounds, "New activity");
    assert_ne!(draw(&mut tree, 6, 0, false), first);
    assert_eq!(draw(&mut tree, 7, 1, false), first);
    assert_eq!(tree.regions.get(&first), Some(&1));
    tree.start(bounds, 1.);
    draw(&mut tree, 7, 0, true);
    assert!(!tree.regions.contains_key(&first));
}
