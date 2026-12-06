use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc as std_mpsc,
    },
    thread,
    time::Instant,
};

use crate::accessibility::WindowsAccessibilityBridge;

use roukaku_media::{DecodeOutput as MediaDecodeOutput, DecodeProvider};

use roukaku_platform::{
    AudioDeviceFormat, AudioOutputHandle, AudioOutputRequest, AudioWakeRegistration,
    DecodeKind, DecodeOutput, DecodeSessionHandle, HostCommand, HostLaunchProfile,
    OpenedAudioOutput, PackageSourceHandle, PackageSourceRequest, PlatformBackendChannels,
    PlatformCommandWakeRegistration, PlatformDecodeRequest, PlatformError, PlatformErrorCode,
    PlatformEvent, PlatformEventKind, PlatformHostProfile, PlatformHostSession,
    SaveTransactionHandle, SurfaceHandle, WindowHandle, host_channel_with_command_wake,
};

use roukaku_platform_common::{
    AtomicSaveStore, CachedPackageSource, FilePackageSource, ResourceTable, SaveTransaction,
    VerifiedPackageCache,
};

use tokio::sync::oneshot;

use winit::{
    application::ApplicationHandler,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy},
    platform::windows::EventLoopBuilderExtWindows,
    window::{Window, WindowAttributes, WindowId},
};

mod start;
use start::PackageHostConfig;
use start::WindowsHostApp;
pub use start::start;
pub use start::start_services;
mod new;

mod process_commands;

mod start_https_package_open;
use start_https_package_open::AudioCompletion;
use start_https_package_open::PackageCompletion;
use start_https_package_open::PackageSourceResource;
use start_https_package_open::SurfaceResource;
use start_https_package_open::capture_surface;
use start_https_package_open::create_surface;
use start_https_package_open::windows_gamepad_worker;
mod audio_stream;
use audio_stream::AudioResource;
use audio_stream::DecodeResource;
use audio_stream::DecodeWorkerState;
use audio_stream::WindowsVideoStreamState;
mod decode_worker_state;
use decode_worker_state::default_roots;
use decode_worker_state::host_error;
