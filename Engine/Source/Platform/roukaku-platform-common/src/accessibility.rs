use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use accesskit::{
    Action, ActionData, ActionRequest, ActivationHandler, Node, NodeId, Rect, Role, Toggled,
    TreeId, TreeInfo, TreeUpdate,
};
use roukaku_platform::{PlatformError, PlatformErrorCode, WindowHandle};
use roukaku_ui_core::{UiSemanticAction, UiSemanticNode, UiSemanticRole, UiSemanticSnapshot};

#[derive(Debug)]
pub struct AccessibilityActionRequest {
    pub window: WindowHandle,
    pub semantic_id: String,
    pub action: String,
    pub value: Option<String>,
}

pub struct InitialTreeHandler {
    pub latest: Arc<Mutex<Option<TreeUpdate>>>,
}

impl ActivationHandler for InitialTreeHandler {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        self.latest.lock().ok()?.clone()
    }
}

pub fn decode_action_request(
    window: WindowHandle,
    ids: &Mutex<BTreeMap<NodeId, String>>,
    request: ActionRequest,
) -> Option<AccessibilityActionRequest> {
    if request.target_tree != TreeId::ROOT {
        return None;
    }
    let semantic_id = ids
        .lock()
        .ok()
        .and_then(|ids| ids.get(&request.target_node).cloned())?;
    let action = action_name(request.action)?;
    let value = match request.data {
        Some(ActionData::Value(value)) => Some(value.into_string()),
        Some(ActionData::NumericValue(value)) => Some(value.to_string()),
        _ => None,
    };
    Some(AccessibilityActionRequest {
        window,
        semantic_id,
        action: action.to_string(),
        value,
    })
}

pub fn build_tree_update(
    snapshot: &UiSemanticSnapshot,
    operation: &'static str,
) -> Result<(TreeUpdate, BTreeMap<NodeId, String>), PlatformError> {
    let error = |message: &'static str| {
        PlatformError::new(PlatformErrorCode::IntegrityMismatch, operation, message)
    };
    let mut semantic_to_native = BTreeMap::new();
    let mut native_to_semantic = BTreeMap::new();
    for (index, node) in snapshot.nodes.iter().enumerate() {
        let raw = u64::try_from(index)
            .ok()
            .and_then(|index| index.checked_add(1))
            .ok_or_else(|| error("semantic node id overflow"))?;
        let id = NodeId(raw);
        semantic_to_native.insert(node.id.as_str(), id);
        native_to_semantic.insert(id, node.id.clone());
    }
    let root = *semantic_to_native
        .get(snapshot.root_id.as_str())
        .ok_or_else(|| error("semantic root is absent"))?;
    let mut children = BTreeMap::<&str, Vec<NodeId>>::new();
    for node in &snapshot.nodes {
        if let Some(parent) = node.parent_id.as_deref() {
            let child = *semantic_to_native
                .get(node.id.as_str())
                .ok_or_else(|| error("semantic child is absent"))?;
            children.entry(parent).or_default().push(child);
        }
    }
    let mut nodes = Vec::with_capacity(snapshot.nodes.len());
    let mut focus = root;
    for semantic in &snapshot.nodes {
        let id = *semantic_to_native
            .get(semantic.id.as_str())
            .ok_or_else(|| error("semantic node is absent"))?;
        let mut node = Node::new(role(semantic.role));
        if let Some(name) = semantic.name.as_deref() {
            node.set_label(name);
        }
        if let Some(description) = semantic.description.as_deref() {
            node.set_description(description);
        }
        if let Some(value) = semantic.value.as_deref() {
            node.set_value(value);
        }
        if semantic.role == UiSemanticRole::Slider {
            node.set_numeric_value(semantic_property_number(semantic, "range.value", operation)?);
            node.set_min_numeric_value(semantic_property_number(semantic, "range.min", operation)?);
            node.set_max_numeric_value(semantic_property_number(semantic, "range.max", operation)?);
            node.set_numeric_value_step(semantic_property_number(
                semantic,
                "range.step",
                operation,
            )?);
        }
        node.set_bounds(Rect {
            x0: semantic.bounds_points.min.x as f64,
            y0: semantic.bounds_points.min.y as f64,
            x1: semantic.bounds_points.max.x as f64,
            y1: semantic.bounds_points.max.y as f64,
        });
        if let Some(node_children) = children.remove(semantic.id.as_str()) {
            node.set_children(node_children);
        }
        if !semantic.enabled {
            node.set_disabled();
        }
        if semantic.hidden {
            node.set_hidden();
        }
        if semantic.selected {
            node.set_selected(true);
        }
        if let Some(checked) = semantic.checked {
            node.set_toggled(Toggled::from(checked));
        }
        if semantic.focused {
            focus = id;
        }
        for action in &semantic.actions {
            node.add_action(native_action(*action));
        }
        nodes.push((id, node));
    }
    let mut tree = TreeInfo::new(root);
    tree.toolkit_name = Some("Roukaku UI".to_string());
    tree.toolkit_version = Some("1".to_string());
    Ok((
        TreeUpdate {
            nodes,
            tree: Some(tree),
            tree_id: TreeId::ROOT,
            focus,
        },
        native_to_semantic,
    ))
}

fn role(role: UiSemanticRole) -> Role {
    match role {
        UiSemanticRole::Application => Role::Application,
        UiSemanticRole::Window => Role::Window,
        UiSemanticRole::Dialog => Role::Dialog,
        UiSemanticRole::Group => Role::Group,
        UiSemanticRole::Text => Role::Label,
        UiSemanticRole::Image => Role::Image,
        UiSemanticRole::Button => Role::Button,
        UiSemanticRole::Toggle => Role::CheckBox,
        UiSemanticRole::Slider => Role::Slider,
        UiSemanticRole::Select => Role::ComboBox,
        UiSemanticRole::List => Role::List,
        UiSemanticRole::ListItem => Role::ListItem,
        UiSemanticRole::Grid => Role::Grid,
        UiSemanticRole::GridCell => Role::Cell,
        UiSemanticRole::TextInput => Role::TextInput,
        UiSemanticRole::Link => Role::Link,
        UiSemanticRole::Canvas => Role::Canvas,
    }
}

fn native_action(action: UiSemanticAction) -> Action {
    match action {
        UiSemanticAction::Focus => Action::Focus,
        UiSemanticAction::Activate | UiSemanticAction::Dismiss => Action::Click,
        UiSemanticAction::Increment => Action::Increment,
        UiSemanticAction::Decrement => Action::Decrement,
        UiSemanticAction::SetValue => Action::SetValue,
        UiSemanticAction::ScrollIntoView => Action::ScrollIntoView,
    }
}

pub fn action_name(action: Action) -> Option<&'static str> {
    match action {
        Action::Click => Some("invoke"),
        Action::Focus => Some("focus"),
        Action::Increment => Some("increment"),
        Action::Decrement => Some("decrement"),
        Action::SetValue | Action::ReplaceSelectedText => Some("set_value"),
        Action::ScrollIntoView => Some("scroll_into_view"),
        _ => None,
    }
}

fn semantic_property_number(
    node: &UiSemanticNode,
    key: &str,
    operation: &'static str,
) -> Result<f64, PlatformError> {
    node.properties
        .get(key)
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.is_finite())
        .ok_or_else(|| {
            PlatformError::new(
                PlatformErrorCode::IntegrityMismatch,
                operation,
                "semantic range metadata is invalid",
            )
        })
}

#[cfg(feature = "accesskit-winit-host")]
pub use winit_bridge::WinitAccessibilityBridge;

#[cfg(feature = "accesskit-winit-host")]
mod winit_bridge {
    use std::{
        collections::BTreeMap,
        sync::{Arc, Mutex, mpsc},
    };

    use accesskit::{ActionHandler, ActionRequest, DeactivationHandler, NodeId, TreeUpdate};
    use accesskit_winit::Adapter;
    use roukaku_platform::{PlatformError, PlatformErrorCode, WindowHandle};
    use roukaku_ui_core::{UiSemanticSnapshot, ValidateUi};
    use winit::{event::WindowEvent, event_loop::ActiveEventLoop, window::Window};

    use super::{
        AccessibilityActionRequest, InitialTreeHandler, build_tree_update, decode_action_request,
    };

    struct RequestHandler {
        window: WindowHandle,
        ids: Arc<Mutex<BTreeMap<NodeId, String>>>,
        tx: mpsc::Sender<AccessibilityActionRequest>,
    }

    impl ActionHandler for RequestHandler {
        fn do_action(&mut self, request: ActionRequest) {
            if let Some(decoded) = decode_action_request(self.window, &self.ids, request) {
                let _ = self.tx.send(decoded);
            }
        }
    }

    struct DeactivateHandler;

    impl DeactivationHandler for DeactivateHandler {
        fn deactivate_accessibility(&mut self) {}
    }

    pub struct WinitAccessibilityBridge {
        operation: &'static str,
        adapter: Adapter,
        latest: Arc<Mutex<Option<TreeUpdate>>>,
        ids: Arc<Mutex<BTreeMap<NodeId, String>>>,
        action_rx: mpsc::Receiver<AccessibilityActionRequest>,
    }

    impl WinitAccessibilityBridge {
        pub fn new(
            operation: &'static str,
            event_loop: &ActiveEventLoop,
            window: &Window,
            handle: WindowHandle,
        ) -> Self {
            let latest = Arc::new(Mutex::new(None));
            let ids = Arc::new(Mutex::new(BTreeMap::new()));
            let (action_tx, action_rx) = mpsc::channel();
            let adapter = Adapter::with_direct_handlers(
                event_loop,
                window,
                InitialTreeHandler {
                    latest: Arc::clone(&latest),
                },
                RequestHandler {
                    window: handle,
                    ids: Arc::clone(&ids),
                    tx: action_tx,
                },
                DeactivateHandler,
            );
            Self {
                operation,
                adapter,
                latest,
                ids,
                action_rx,
            }
        }

        pub fn process_event(&mut self, window: &Window, event: &WindowEvent) {
            self.adapter.process_event(window, event);
        }

        pub fn update(&mut self, snapshot: &UiSemanticSnapshot) -> Result<(), PlatformError> {
            snapshot.validate().map_err(|error| {
                PlatformError::new(
                    PlatformErrorCode::IntegrityMismatch,
                    self.operation,
                    format!("semantic snapshot validation failed: {error}"),
                )
            })?;
            let (update, ids) = build_tree_update(snapshot, self.operation)?;
            let poisoned = || {
                PlatformError::new(
                    PlatformErrorCode::InvalidState,
                    self.operation,
                    "accessibility bridge state was poisoned",
                )
            };
            *self.ids.lock().map_err(|_| poisoned())? = ids;
            *self.latest.lock().map_err(|_| poisoned())? = Some(update.clone());
            self.adapter.update_if_active(|| update);
            Ok(())
        }

        pub fn drain_actions(&mut self) -> Vec<AccessibilityActionRequest> {
            self.action_rx.try_iter().collect()
        }
    }
}
