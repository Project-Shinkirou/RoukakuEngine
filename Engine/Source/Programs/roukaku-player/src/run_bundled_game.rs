use super::*;

#[cfg(any(
    target_os = "windows",
    target_os = "linux",
    target_os = "macos",
    target_os = "ios"
))]
pub(super) fn run_bundled_game(
    test_null_audio: bool,
    preview_control: bool,
) -> Result<(), PlayerCliError> {
    use crate::native_session::{
        apply_ui_input, default_viewport, handle_ui_host_request, launch_vn_session,
        map_platform_event, new_frame_scheduler, open_vn_session, player_error_owned,
        shutdown_vn_session, step_fixed_ticks,
    };
    use roukaku_platform::{
        HostLaunchProfile, PackageSourceRequest, PlatformEventKind, PlatformHostFactory,
    };
    use roukaku_vn_core::VnRunConfig;

    let (config, package, manifest, profile, package_storage_hash) = bundle_config::load_bundle()?;
    #[cfg(target_os = "macos")]
    let (mut runner, factory) = roukaku_platform_macos::main_thread_host()?;
    #[cfg(target_os = "ios")]
    let (runner, factory) = roukaku_platform_macos::ios::main_thread_host()?;
    let player = move || async move {
        #[cfg(target_os = "windows")]
        let factory = roukaku_platform_windows::factory().with_test_null_audio(test_null_audio);
        #[cfg(target_os = "linux")]
        let factory = roukaku_platform_linux::factory();
        let mut session = factory.start(HostLaunchProfile::platform(profile)).await?;
        let mut preview: Option<preview_control::PreviewControl> = None;
        let session_result: Result<(), roukaku_platform::PlatformError> = async {
            let source = session
                .client
                .open_package(PackageSourceRequest::Bundled {
                    relative_path: config.package.clone(),
                    expected_hash: package_storage_hash.clone(),
                })
                .await?;
            let _container_header = session.client.read_package_range(source, 0, 16).await?;
            session.client.close_package(source).await?;

            let width = config.display.original_resolution.width;
            let height = config.display.original_resolution.height;
            let title = if test_null_audio {
                format!("{} [TEST NULL AUDIO]", manifest.package_id)
            } else {
                manifest.package_id
            };
            let Some(mut open) = open_vn_session(
                &mut session,
                &package,
                title,
                VnRunConfig {
                    profile: config.profile,
                    locale: config.locale,
                },
                width,
                height,
            )
            .await?
            else {
                return Ok(());
            };
            let mut media = roukaku_player::NativeVnProductMediaHost::default();
            let player_result: Result<(), roukaku_platform::PlatformError> = async {
                launch_vn_session(&mut open.vn, &mut open.executor).await?;
                let mut pointer = (0.0_f64, 0.0_f64);
                let mut viewport = default_viewport(width, height);
                let mut window_insets = [0_u32; 4];
                let mut save_transaction_id = 1000_u64;
                let mut timeline_clock =
                    native_session_clock::ActiveSessionClock::new(std::time::Instant::now());
                media
                    .process(
                        &mut open.vn,
                        &mut open.executor,
                        timeline_clock.elapsed_ms(std::time::Instant::now()),
                        Vec::new(),
                    )
                    .await?;
                preview = if preview_control {
                    Some(preview_control::PreviewControl::attach(&mut open.vn, &media).await?)
                } else {
                    None
                };
                timeline_clock =
                    native_session_clock::ActiveSessionClock::new(std::time::Instant::now());
                let mut timeline_tick = new_frame_scheduler("player.runtime.scheduler")?;
                loop {
                    let event = tokio::select! {
                        control = async { preview.as_mut().expect("preview branch enabled").recv().await }, if preview.is_some() => {
                            let request = control?;
                            if !preview.as_mut().unwrap().request(request, &mut open.vn, &mut media, &mut open.executor).await? { break; }
                            if preview.as_ref().unwrap().is_paused() {
                                timeline_clock.pause(std::time::Instant::now());
                            } else if timeline_clock.resume(std::time::Instant::now()) {
                                timeline_tick = new_frame_scheduler("player.preview.resume")?;
                            }
                            continue;
                        }
                        event = async {
                            if let Some(event) = open.startup_events.pop_front() {
                                Ok(event)
                            } else {
                                session.events.recv().await
                            }
                        } => event?,
                        _ = tokio::time::sleep_until(tokio::time::Instant::from_std(timeline_tick.next_deadline())), if !timeline_clock.is_paused() => {
                            step_fixed_ticks(
                                &mut timeline_tick,
                                &timeline_clock,
                                &mut open.vn,
                                &mut media,
                                &mut open.executor,
                            )
                            .await?;
                            if let Some(preview) = preview.as_mut() { preview.record(&mut open.vn, &media)?; }
                            continue;
                        }
                    };
                    let player_sequence = event.sequence;
                    let ui_input = match event.kind {
                        PlatformEventKind::WindowClosed { window: closed }
                            if closed == open.window =>
                        {
                            break;
                        }
                        PlatformEventKind::Suspended => {
                            timeline_clock.pause(std::time::Instant::now());
                            continue;
                        }
                        PlatformEventKind::Resumed => {
                            if timeline_clock.resume(std::time::Instant::now()) {
                                timeline_tick = new_frame_scheduler("player.runtime.scheduler")?;
                            }
                            continue;
                        }
                        _ if timeline_clock.is_paused() => continue,
                        kind => map_platform_event(
                            open.window,
                            kind,
                            &mut pointer,
                            &mut viewport,
                            &mut window_insets,
                        ),
                    };
                    if let Some(kind) = ui_input {
                        apply_ui_input(&mut open.vn, &mut open.executor, kind).await?;
                        if open.vn.exit_requested() {
                            tracing::info!(
                                event = "player.session.exit_requested",
                                player_sequence,
                                "closing the Player session after a typed UI exit request"
                            );
                            break;
                        }
                        handle_ui_host_request(
                            &mut open.vn,
                            &mut media,
                            &mut open.executor,
                            &mut save_transaction_id,
                            timeline_clock.elapsed_ms(std::time::Instant::now()),
                        )
                        .await?;
                        media
                            .process_with_audio_tick(
                                &mut open.vn,
                                &mut open.executor,
                                timeline_clock.elapsed_ms(std::time::Instant::now()),
                                Vec::new(),
                                false,
                            )
                            .await?;
                        log_consumed_vn_step(player_sequence, "physical_ui", &open.vn)?;
                    }
                }
                Ok(())
            }
            .await;
            let mut outcome = player_result;
            shutdown_vn_session(
                &mut session,
                open.window,
                open.surface,
                open.vn,
                &mut media,
                &mut open.executor,
                &mut outcome,
            )
            .await;
            outcome
        }
        .await;
        // The host owns partially created package, window and surface resources too.
        let shutdown_result = session.client.shutdown().await;
        let result = match (session_result, shutdown_result) {
            (Ok(()), result) | (result, Ok(())) => result,
            (Err(error), Err(cleanup)) => Err(player_error_owned(
                "player.session",
                format!("{error}; cleanup: {cleanup}"),
            )),
        };
        if let Some(preview) = &preview {
            preview.finished(result.is_ok());
        }
        result
    };
    #[cfg(target_os = "macos")]
    runner.run(player)??;
    #[cfg(target_os = "ios")]
    runner.run(player)?;
    #[cfg(not(any(target_os = "macos", target_os = "ios")))]
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(player())?;
    Ok(())
}
