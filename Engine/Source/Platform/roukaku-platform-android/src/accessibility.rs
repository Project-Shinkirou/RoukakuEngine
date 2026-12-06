#![cfg(target_os = "android")]

use std::{
    collections::BTreeMap,
    mem::ManuallyDrop,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
};

use accesskit::{ActionHandler, ActionRequest, NodeId, TreeUpdate};
use accesskit_android::{
    InjectingAdapter,
    jni::{JavaVM, objects::JObject},
};
use android_activity::AndroidApp;
use roukaku_platform::{PlatformError, PlatformErrorCode, WindowHandle};
use roukaku_platform_common::accessibility::{
    AccessibilityActionRequest, InitialTreeHandler, build_tree_update, decode_action_request,
};
use roukaku_ui_core::{UiSemanticSnapshot, ValidateUi};

struct RequestHandler {
    window: WindowHandle,
    ids: Arc<Mutex<BTreeMap<NodeId, String>>>,
    tx: mpsc::SyncSender<AccessibilityActionRequest>,
    overflow_count: Arc<AtomicU64>,
}

impl ActionHandler for RequestHandler {
    fn do_action(&mut self, request: ActionRequest) {
        let Some(decoded) = decode_action_request(self.window, &self.ids, request) else {
            return;
        };
        if self.tx.try_send(decoded).is_err() {
            self.overflow_count.fetch_add(1, Ordering::Relaxed);
        }
    }
}

pub(crate) struct AndroidAccessibilityBridge {
    adapter: InjectingAdapter,
    latest: Arc<Mutex<Option<TreeUpdate>>>,
    ids: Arc<Mutex<BTreeMap<NodeId, String>>>,
    action_rx: mpsc::Receiver<AccessibilityActionRequest>,
    overflow_count: Arc<AtomicU64>,
}

impl AndroidAccessibilityBridge {
    pub(crate) fn new(
        app: &AndroidApp,
        window: WindowHandle,
        action_capacity: usize,
    ) -> Result<Self, PlatformError> {
        let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) }
            .map_err(|_| accessibility_state_error("Java VM is unavailable"))?;
        let mut env = vm
            .attach_current_thread()
            .map_err(|_| accessibility_state_error("Java thread attachment failed"))?;
        let activity = ManuallyDrop::new(unsafe {
            JObject::from_raw(app.activity_as_ptr() as accesskit_android::jni::sys::jobject)
        });
        let decor_view = env
            .call_method(
                &*activity,
                "getRoukakuAccessibilityView",
                "()Landroid/view/View;",
                &[],
            )
            .and_then(|value| value.l())
            .map_err(|_| accessibility_state_error("Activity decor view is unavailable"))?;
        let latest = Arc::new(Mutex::new(None));
        let ids = Arc::new(Mutex::new(BTreeMap::new()));
        let (action_tx, action_rx) = mpsc::sync_channel(action_capacity.max(1));
        let overflow_count = Arc::new(AtomicU64::new(0));
        let adapter = InjectingAdapter::new(
            &mut env,
            &decor_view,
            InitialTreeHandler {
                latest: Arc::clone(&latest),
            },
            RequestHandler {
                window,
                ids: Arc::clone(&ids),
                tx: action_tx,
                overflow_count: Arc::clone(&overflow_count),
            },
        );
        Ok(Self {
            adapter,
            latest,
            ids,
            action_rx,
            overflow_count,
        })
    }

    pub(crate) fn update(&mut self, snapshot: &UiSemanticSnapshot) -> Result<(), PlatformError> {
        snapshot.validate().map_err(|_| {
            PlatformError::new(
                PlatformErrorCode::IntegrityMismatch,
                "accessibility.android.update",
                "semantic snapshot validation failed",
            )
        })?;
        let (update, ids) = build_tree_update(snapshot, "accessibility.android.update")?;
        *self.ids.lock().map_err(|_| poisoned())? = ids;
        *self.latest.lock().map_err(|_| poisoned())? = Some(update.clone());
        self.adapter.update_if_active(|| update);
        Ok(())
    }

    pub(crate) fn drain_actions(
        &mut self,
    ) -> Result<Vec<AccessibilityActionRequest>, PlatformError> {
        let dropped_count = self.overflow_count.swap(0, Ordering::AcqRel);
        if dropped_count != 0 {
            tracing::error!(
                event = "platform.android.accessibility.queue_overflow",
                diagnostic_code = "ROUKAKU_ANDROID_ACCESSIBILITY_QUEUE_OVERFLOW",
                dropped_count,
                "Android accessibility action queue overflowed"
            );
            while self.action_rx.try_recv().is_ok() {}
            return Err(PlatformError::new(
                PlatformErrorCode::QueueOverflow,
                "accessibility.android.drain",
                "Android accessibility action queue overflowed",
            ));
        }
        Ok(self.action_rx.try_iter().collect())
    }
}

fn accessibility_state_error(message: &'static str) -> PlatformError {
    PlatformError::new(
        PlatformErrorCode::InvalidState,
        "accessibility.android.initialize",
        message,
    )
}

fn poisoned() -> PlatformError {
    accessibility_state_error("accessibility bridge state was poisoned")
}
