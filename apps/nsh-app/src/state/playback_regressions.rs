//! Playback regressions use the same store, FIFO, controller and SQLite writes
//! as the app. Only the native AVKit observation and stream URL are supplied.
use super::playback_preference_tests::{check_harness, fixture};
use super::*;
use NativePlaybackControlStatus as Status;
use nsh_core::{EventKind, EventPayload, MountItem, PayloadValue, ViewKind};
use nsh_engine::{App as EngineApp, EngineConfig, Root};

fn store_for(status: Status) -> AppStore {
    let mut rt = StoreRuntime::new();
    rt.native_control_probe = Arc::new(move |_| status);
    let store = AppStore::with_runtime(rt);
    store.is_headless_runtime.set(true);
    store.route.set(Route::Player);
    store.ios_scene_active.set(true);
    store.background_playback_enabled.set(false);
    store
}

fn load(store: AppStore, id: &str) -> u64 {
    let rt = store.rt();
    let (mut session, mut stream) = fixture(id);
    if id == "local_file" {
        stream.url = "file:///tmp/local.mp4".into();
        session.site_key = "local_file".into();
    }
    let mut ctrl = tokio_rt().block_on(rt.player.lock());
    tokio_rt()
        .block_on(ctrl.load_vod(session.clone(), stream.clone(), 0, 120_000))
        .unwrap();
    let generation = rt.commit_loaded_vod(&ctrl);
    drop(ctrl);
    store.prepare_for_new_stream(&stream.url, "", 0, false);
    store.player_stream_url.set(stream.url);
    store.player_duration_ms.set(120_000);
    store.player_state.set(PlayerState::Playing);
    store.player_title.set(id.to_owned());
    assert!(store.publish_vod_identity(generation, &session.site_key, id));
    generation
}

fn assert_transport(store: AppStore, expected: PlayerState) {
    let rt = store.rt();
    tokio_rt().block_on(rt.drain_playback_queue());
    assert_eq!(tokio_rt().block_on(rt.player.lock()).state(), expected);
    assert_eq!(store.player_state.get_untracked(), expected);
    let media = if expected == PlayerState::Paused {
        MediaSessionPlaybackState::Paused
    } else {
        MediaSessionPlaybackState::Playing
    };
    assert_eq!(
        AppStore::media_state(&store.player_state.get_untracked()),
        media
    );
}

macro_rules! playback_case {
    ($test:ident, $root:ident, $body:block) => {
        #[component]
        fn $root() -> impl IntoElement {
            $body;
            text("verified")
        }
        #[test]
        fn $test() {
            check_harness(EngineConfig::new(EngineApp::Rust(Root::of::<$root>())));
        }
    };
}

playback_case!(
    native_probe_exit_and_home_100ms_distinguish_playing_paused_and_waiting,
    ProbeHome,
    {
        for status in [
            Status::Playing,
            Status::Paused,
            Status::Waiting,
            Status::Unknown,
        ] {
            let store = store_for(status);
            load(store, "probe");
            store.on_native_video_load(120.);
            store.set_ios_native_pip_controls(true);
            let t = std::time::Instant::now();
            for i in 0..3 {
                store.observe_native_motion(i * 250, t + Duration::from_millis(i * 250));
            }
            store.set_ios_native_pip_controls(false);
            if status == Status::Waiting {
                assert_eq!(store.player_state.get_untracked(), PlayerState::Buffering);
            }
            std::thread::sleep(Duration::from_millis(100));
            store.handle_ios_lifecycle_background();
            assert_transport(store, PlayerState::Paused);
            assert_eq!(
                store.player_user_paused.get_untracked(),
                status == Status::Paused
            );
            assert_eq!(
                store.ios_paused_from_unknown.get_untracked(),
                status == Status::Unknown
            );
            store.handle_ios_lifecycle_active();
            let resumes = matches!(status, Status::Playing | Status::Waiting);
            assert_transport(
                store,
                if resumes {
                    PlayerState::Playing
                } else {
                    PlayerState::Paused
                },
            );
        }
    }
);

#[component]
fn LongBufferExit() -> impl IntoElement {
    let done = signal(0);
    for buffering in [false, true] {
        let store = store_for(Status::Unknown);
        load(store, "wait");
        store.pause_from_media_session();
        if buffering {
            store.on_native_video_load(120.);
            store.on_native_video_buffer(true);
        }
        store.set_ios_native_pip_controls(true);
        store.set_ios_native_pip_controls(false);
        set_timeout(Duration::from_secs(3), move || {
            assert!(store.native_exit_reconciling.get_untracked());
            if buffering {
                store.on_native_video_buffer(false);
            } else {
                store.on_native_video_load(120.);
            }
            let t = std::time::Instant::now();
            store.observe_native_motion(100, t);
            store.observe_native_motion(350, t + Duration::from_millis(250));
            assert!(store.player_user_paused.get_untracked());
            store.observe_native_motion(600, t + Duration::from_millis(500));
            assert_transport(store, PlayerState::Playing);
            store.handle_ios_lifecycle_background();
            assert_transport(store, PlayerState::Paused);
            store.handle_ios_lifecycle_active();
            assert_transport(store, PlayerState::Playing);
            done.update(|n| *n += 1);
        });
    }
    text(move || {
        if done.get() == 2 {
            "verified"
        } else {
            "waiting"
        }
    })
}
#[test]
fn paused_avkit_resume_waits_three_seconds_for_load_or_buffer_then_two_intervals() {
    check_harness(EngineConfig::new(EngineApp::Rust(
        Root::of::<LongBufferExit>(),
    )));
}

#[component]
fn FailedSwitchExit() -> impl IntoElement {
    let store = store_for(Status::Unknown);
    load(store, "a");
    store.on_native_video_load(120.);
    store.set_ios_native_pip_controls(true);
    store.set_ios_native_pip_controls(false);
    assert!(store.native_pause_candidate());
    let guard = store.begin_stream_switch();
    let done = signal(false);
    set_timeout(Duration::from_secs(2), move || {
        assert!(!store.native_pause_candidate());
        assert_transport(store, PlayerState::Playing);
        drop(guard);
        assert!(store.native_pause_candidate());
        assert_transport(store, PlayerState::Playing);
        done.set(true);
    });
    text(move || if done.get() { "verified" } else { "waiting" })
}
#[test]
fn failed_cross_switch_freezes_avkit_pause_for_two_seconds_and_rearms() {
    check_harness(EngineConfig::new(EngineApp::Rust(Root::of::<
        FailedSwitchExit,
    >())));
}

fn switch_pause(commit: bool, foreground: bool, explicit: bool) {
    let store = store_for(Status::Unknown);
    load(store, "a");
    let guard = store.begin_stream_switch();
    if explicit {
        store.pause_from_media_session();
    } else {
        store.handle_ios_lifecycle_background();
    }
    assert_transport(store, PlayerState::Paused);
    if foreground {
        store.handle_ios_lifecycle_active();
        assert_transport(store, PlayerState::Playing);
    }
    if commit {
        load(store, "b");
    }
    drop(guard);
    assert_transport(
        store,
        if foreground {
            PlayerState::Playing
        } else {
            PlayerState::Paused
        },
    );
    store.handle_ios_lifecycle_active();
    assert_transport(
        store,
        if explicit {
            PlayerState::Paused
        } else {
            PlayerState::Playing
        },
    );
}
playback_case!(home_during_slow_success_pauses_old_and_new, HomeSuccess, {
    switch_pause(true, false, false);
});
playback_case!(home_during_failed_switch_keeps_a_paused, HomeFailure, {
    switch_pause(false, false, false);
});
playback_case!(
    active_before_switch_result_resumes_visible_a_then_b,
    HomeActive,
    {
        switch_pause(true, true, false);
    }
);
playback_case!(
    single_lock_screen_pause_survives_switch_and_foreground,
    LockPause,
    {
        switch_pause(true, false, true);
    }
);

fn deferred_live_reply(action: u8) {
    let store = store_for(Status::Unknown);
    store.route.set(Route::Live);
    let rt = store.rt();
    let request = rt.begin_live_request();
    let (ok, claimed) = rt
        .commit_live_load(0, request, || {
            tokio_rt()
                .block_on(rt.player.lock())
                .load_live(fixture("live").1)
                .map_err(|e| e.to_string())
        })
        .unwrap();
    ok.unwrap();
    let newer = rt.begin_live_request();
    assert!(
        rt.commit_live_load(0, newer, || Err("no signal".into()))
            .unwrap()
            .0
            .is_err()
    );
    assert!(rt.is_live_stream_active(claimed));
    let pending = rt.begin_live_request();
    match action {
        0 => store.stop_from_media_session(),
        1 => store.stop_live_to_standby(),
        _ => {
            store.leave_live_view();
            store.route.set(Route::Discover);
            store.route.set(Route::Live);
            rt.begin_live_request();
        }
    }
    assert!(!rt.is_live_stream_active(claimed));
    assert!(
        rt.commit_live_load(0, pending, || panic!("retired"))
            .is_none()
    );
    tokio_rt().block_on(rt.drain_playback_queue());
    assert_eq!(
        tokio_rt().block_on(rt.player.lock()).state(),
        PlayerState::Paused
    );
    assert!(!store.player_is_live.get_untracked());
    assert_eq!(store.player_ui_stream_gen.get_untracked(), 0);
}
playback_case!(stop_between_live_commit_and_ui_rejects_success, StopLive, {
    deferred_live_reply(0);
});
playback_case!(
    standby_between_live_commit_and_ui_rejects_success,
    StandbyLive,
    {
        deferred_live_reply(1);
    }
);
playback_case!(
    exit_reentry_between_live_commit_and_ui_rejects_success,
    ExitLive,
    {
        deferred_live_reply(2);
    }
);

playback_case!(
    media_stop_retains_vod_for_system_and_page_play_but_leave_fences,
    VodStop,
    {
        let store = store_for(Status::Unknown);
        let generation = load(store, "stop");
        let rt = store.rt();
        let exit = rt.current_vod_exit_gen();
        store.seek_to_ms(47_000);
        for system in [true, false] {
            store.stop_from_media_session();
            assert_transport(store, PlayerState::Paused);
            assert_eq!(store.control_generation(), Some(generation));
            assert_eq!(rt.current_vod_exit_gen(), exit);
            let saved = tokio_rt()
                .block_on(rt.storage.get_history("site", "stop"))
                .unwrap()
                .unwrap();
            assert_eq!(saved.position_ms, 47_000);
            if system {
                store.play_from_media_session();
            } else {
                store.toggle_play_pause();
            }
            assert_transport(store, PlayerState::Playing);
        }
        store.leave_player_view();
        assert_ne!(rt.current_vod_exit_gen(), exit);
        assert!(store.control_generation().is_none());
    }
);

playback_case!(media_stop_local_file_still_accepts_seek, FileStop, {
    let store = store_for(Status::Unknown);
    load(store, "local_file");
    store.stop_from_media_session();
    store.seek_to_ms(47_000);
    assert_transport(store, PlayerState::Paused);
    assert_eq!(
        tokio_rt().block_on(store.rt().player.lock()).position_ms(),
        47000
    );
});

fn fixture_site() -> SiteConfig {
    SiteConfig {
        key: "site".into(),
        name: "fixture".into(),
        site_type: core_model::SiteType::Json,
        api: "https://media.invalid/api".into(),
        ext: None,
        jar: None,
        play_url: None,
        changeable: true,
        player_type: None,
        categories: vec![],
        hide: false,
        timeout_secs: None,
        headers: HashMap::new(),
        searchable: false,
        quick_search: false,
        filterable: false,
        weight: 1,
    }
}
fn attach_target(store: AppStore, generation: u64, id: &str) -> VodDetail {
    let ep = Episode {
        name: "1".into(),
        url: fixture(id).1.url,
    };
    let site = fixture_site();
    let detail = VodDetail {
        summary: core_model::VodSummary {
            site_key: "site".into(),
            vod_id: id.into(),
            title: id.into(),
            poster: String::new(),
            remarks: String::new(),
            year: None,
        },
        play_sources: ["hd", "alternate"]
            .into_iter()
            .map(|name| core_model::PlaySource {
                flag: name.into(),
                episodes: vec![ep.clone()],
            })
            .collect(),
        director: None,
        actors: None,
        area: None,
        content: None,
    };
    store.current_detail.set(Some(detail.clone()));
    store.active_vod_play_target.set(Some(ActiveVodPlayTarget {
        stream_gen: generation,
        repo_gen: 0,
        detail_snapshot: detail.clone(),
        source_episodes: vec![ep.clone()],
        site,
        vod_id: id.into(),
        title: id.into(),
        poster: String::new(),
        play_flag: "hd".into(),
        episode_index: 0,
        episode: ep,
        repo_parses: vec![],
        pinned_bridge_authority: None,
        bridge_origin_at_resolve: None,
        bridge_gen: 0,
    }));
    detail
}

playback_case!(
    restore_same_film_resets_browsed_flag_and_preserves_source_fence,
    RestoreFlag,
    {
        let store = store_for(Status::Unknown);
        let generation = load(store, "film");
        let detail = attach_target(store, generation, "film");
        store.player_mini_mode.set(true);
        store.selected_play_flag.set("alternate".into());
        store.active_episode_index.set(2);
        store.restore_mini_player_to_full_window();
        assert_eq!(store.selected_play_flag.get_untracked(), "hd");
        assert_eq!(store.active_episode_index.get_untracked(), 0);
        assert_eq!(store.source_origin(&detail).unwrap().flag, "hd");
        assert!(!store.player_mini_mode.get_untracked());
    }
);

playback_case!(
    system_stop_keeps_source_switch_identity_and_position,
    StopSwitch,
    {
        let store = store_for(Status::Unknown);
        let generation = load(store, "film");
        let detail = attach_target(store, generation, "film");
        store.seek_to_ms(47_000);
        store.stop_from_media_session();
        assert_transport(store, PlayerState::Paused);
        let origin = store.source_origin(&detail).unwrap();
        let rt = store.rt();
        tokio_rt().block_on(async {
            let mut ctrl = rt.player.lock().await;
            assert!(rt.can_switch_source(&origin, 0, &ctrl));
            ctrl.switch_source("alternate".into(), 0, "1".into(), fixture("alt").1)
                .await
                .unwrap();
            assert_eq!(ctrl.session().unwrap().play_flag, "alternate");
            assert_eq!(ctrl.position_ms(), 47_000);
        });
    }
);

fn delayed_renewal(seek: bool, fail: bool) {
    let store = store_for(Status::Unknown);
    let old = load(store, "film");
    attach_target(store, old, "film");
    let rt = store.rt();
    let switch = store.begin_switch(SwitchKind::Renewal { origin: old });
    store.player_ticket_refresh_in_flight.set(true);
    if seek {
        store.seek_to_ms(0);
    } else {
        store.pause_from_media_session();
    }
    tokio_rt().block_on(rt.drain_playback_queue());
    let mut ctrl = tokio_rt().block_on(rt.player.lock());
    tokio_rt()
        .block_on(ctrl.reload_vod(fixture("signed").1, 0, 120_000))
        .unwrap();
    let generation = rt.commit_loaded_vod(&ctrl);
    let initial = RenewalReceipt {
        paused: ctrl.is_paused(),
        state: ctrl.state(),
        position: 0,
        pause_seq: rt.current_pause_intent_seq(),
        seek_seq: rt.current_seek_intent_seq(),
        backend_error: None,
        flush_error: None,
    };
    let first = tokio_rt().block_on(rt.apply_renewal_edits(&mut ctrl, initial, !seek));
    if fail {
        let DesktopPlayerBackend::Headless(backend) = ctrl.backend_mut() else {
            panic!()
        };
        backend.fail_next_play = !seek;
        backend.fail_next_seek = seek;
    }
    drop(ctrl);
    // Hold the library snapshot after commit. Neither the control worker nor
    // the UI receipt depends on completing this read.
    let (release, wait) = oneshot::channel::<()>();
    let storage = rt.storage.clone();
    let history = tokio_rt().spawn(async move {
        wait.await.unwrap();
        storage.list_history(5, 0).await.unwrap()
    });
    if seek {
        store.seek_to_ms(47_000);
    } else {
        store.play_from_media_session();
    }
    let ack = tokio_rt()
        .block_on(store.await_renewal_edits(generation, rt.current_vod_exit_gen(), first))
        .unwrap();
    assert!(!history.is_finished());
    assert_eq!(ack.backend_error.is_some(), fail);
    assert!(store.publish_vod_identity(generation, "site", "film"));
    store.publish_renewal_transport(&ack);
    store.player_ticket_refresh_in_flight.set(false);
    drop(switch);
    let position = if seek && !fail { 47_000 } else { 0 };
    let state = if fail && !seek {
        PlayerState::Paused
    } else {
        PlayerState::Playing
    };
    assert_transport(store, state.clone());
    assert_eq!(store.player_position_ms.get_untracked(), position);
    let mut ctrl = tokio_rt().block_on(rt.player.lock());
    let (pos, _, actual, _, _) = tokio_rt().block_on(ctrl.poll_live_backend_progress());
    assert_eq!((pos, actual), (position, state));
    drop(ctrl);
    release.send(()).unwrap();
    assert_eq!(
        tokio_rt().block_on(history).unwrap()[0].position_ms,
        position as i64
    );
}

playback_case!(
    renewal_pause_then_play_beats_stale_paused_snapshot,
    RenewPlay,
    {
        delayed_renewal(false, false);
    }
);
playback_case!(
    renewal_zero_then_mid_seek_does_not_wait_for_history,
    RenewSeek,
    {
        delayed_renewal(true, false);
    }
);
playback_case!(
    renewal_failed_corrections_publish_actual_clock_and_state,
    RenewFailure,
    {
        delayed_renewal(false, true);
        delayed_renewal(true, true);
    }
);

#[component]
fn SameUrlNode() -> impl IntoElement {
    let store = store_for(Status::Unknown);
    load(store, "same");
    store.is_headless_runtime.set(false);
    store.player_backend_name.set("avplayer".into());
    store.player_fallback_attempted.set(true);
    let next = signal(0u64);
    view()
        .child(crate::components::native_video_surface(store))
        .child(text("begin").on_press(move || store.player_stream_switching.set(true)))
        .child(text("fail").on_press(move || store.player_stream_switching.set(false)))
        .child(text(move || {
            if matches!(store.player_state.get(), PlayerState::Error(_)) {
                "failed"
            } else {
                "healthy"
            }
        }))
        .child(text("commit").on_press(move || {
            store.player_stream_switching.set(true);
            next.set(store.rt().commit_vod_stream_claim());
        }))
        .child(text("publish").on_press(move || {
            store.prepare_for_new_stream(
                &store.player_stream_url.get_untracked(),
                "",
                47_000,
                false,
            );
            store.publish_vod_identity(next.get_untracked(), "site", "same");
            store.player_stream_switching.set(false);
        }))
        .child(text(move || {
            format!(
                "ready={} pos={}",
                store.native_video_ready.get(),
                store.player_position_ms.get()
            )
        }))
}

#[test]
fn same_url_keeps_video_node_ready_seek_once_and_progress_across_commit() {
    for when in 0..3 {
        let (engine, batches) = nsh_testing::start(EngineConfig::new(EngineApp::Rust(Root::of::<
            SameUrlNode,
        >())))
        .unwrap();
        let initial = batches.recv_timeout(Duration::from_secs(5)).unwrap();
        let vid = initial
            .items
            .iter()
            .find_map(|item| match item {
                MountItem::Create {
                    id,
                    kind: ViewKind::Video,
                    ..
                } => Some(*id),
                _ => None,
            })
            .unwrap();
        let control = engine.control();
        control.dispatch_event(vid, EventKind::LoadStart, EventPayload::None);
        for phase in 0..3 {
            if phase > 0 {
                let button = if phase == 1 { "commit" } else { "publish" };
                let id = initial
                    .items
                    .iter()
                    .find_map(|item| match item {
                        MountItem::Text { id, text, .. } if text.text == button => Some(*id),
                        _ => None,
                    })
                    .unwrap();
                control.dispatch_event(id, EventKind::Press, EventPayload::None);
            }
            if phase == when {
                control.dispatch_event(
                    vid,
                    EventKind::Load,
                    EventPayload::Map(vec![("duration", PayloadValue::Number(120.0))]),
                );
            }
        }
        let mut seeks = 0;
        let mut progressed = false;
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while std::time::Instant::now() < deadline {
            let Ok(batch) = batches.recv_timeout(Duration::from_millis(300)) else {
                if progressed {
                    break;
                }
                continue;
            };
            for item in batch.items {
                match item {
                    MountItem::Create {
                        kind: ViewKind::Video,
                        ..
                    } => panic!("same URL was remounted"),
                    MountItem::Delete { id } if id == vid => panic!("same URL deleted"),
                    MountItem::Command {
                        id,
                        command: nsh_core::Command::Seek(sec),
                    } if id == vid => {
                        assert_eq!(sec, 47.);
                        seeks += 1;
                        control.dispatch_event(
                            vid,
                            EventKind::Progress,
                            EventPayload::Map(vec![
                                ("currentTime", PayloadValue::Number(47.25)),
                                ("duration", PayloadValue::Number(120.)),
                            ]),
                        );
                    }
                    MountItem::Text { text, .. } if text.text == "ready=true pos=47250" => {
                        progressed = true
                    }
                    _ => {}
                }
            }
        }
        assert_eq!((seeks, progressed), (1, true), "arrival {when}");
    }
}

playback_case!(
    home_inherited_pause_during_source_replacement_is_not_user_pause,
    InheritPause,
    {
        let store = store_for(Status::Unknown);
        load(store, "first");
        let switch = store.begin_stream_switch();
        store.handle_ios_lifecycle_background();
        assert_transport(store, PlayerState::Paused);
        let rt = store.rt();
        let mut ctrl = tokio_rt().block_on(rt.player.lock());
        let stream = fixture("second").1;
        tokio_rt()
            .block_on(ctrl.switch_source("alternate".into(), 0, "1".into(), stream.clone()))
            .unwrap();
        let generation = rt.commit_loaded_vod(&ctrl);
        assert_eq!(ctrl.state(), PlayerState::Paused);
        store.prepare_for_new_stream(&stream.url, "", 0, ctrl.state() == PlayerState::Paused);
        drop(ctrl);
        store.player_stream_url.set(stream.url);
        store.publish_vod_identity(generation, "site", "first");
        drop(switch);
        assert!(!store.player_user_paused.get_untracked());
        store.handle_ios_lifecycle_active();
        assert_transport(store, PlayerState::Playing);
    }
);

playback_case!(
    native_probe_confirms_resume_before_ready_and_during_wait,
    ProbeBeforeReady,
    {
        for status in [Status::Playing, Status::Waiting] {
            let store = store_for(status);
            load(store, "waiting");
            store.pause_from_media_session();
            store.set_ios_native_pip_controls(true);
            assert!(!store.native_video_ready.get_untracked());
            store.set_ios_native_pip_controls(false);
            assert!(!store.player_user_paused.get_untracked());
            assert_eq!(
                AppStore::media_state(&store.player_state.get_untracked()),
                MediaSessionPlaybackState::Playing
            );
            assert_eq!(
                store.player_state.get_untracked(),
                if status == Status::Waiting {
                    PlayerState::Buffering
                } else {
                    PlayerState::Playing
                }
            );
            store.handle_ios_lifecycle_background();
            assert_transport(store, PlayerState::Paused);
            store.handle_ios_lifecycle_active();
            assert_transport(store, PlayerState::Playing);
        }
    }
);

#[test]
fn failed_host_stays_failed_across_two_rejections_until_explicit_retry() {
    let (engine, batches) = nsh_testing::start(EngineConfig::new(EngineApp::Rust(Root::of::<
        SameUrlNode,
    >())))
    .unwrap();
    let initial = batches.recv_timeout(Duration::from_secs(5)).unwrap();
    let vid = initial
        .items
        .iter()
        .find_map(|item| match item {
            MountItem::Create {
                id,
                kind: ViewKind::Video,
                ..
            } => Some(*id),
            _ => None,
        })
        .unwrap();
    let control = engine.control();
    let press = |name: &str| {
        let id = initial
            .items
            .iter()
            .find_map(|item| match item {
                MountItem::Text { id, text, .. } if text.text == name => Some(*id),
                _ => None,
            })
            .unwrap();
        control.dispatch_event(id, EventKind::Press, EventPayload::None);
    };
    control.dispatch_event(vid, EventKind::LoadStart, EventPayload::None);
    press("begin");
    control.dispatch_event(
        vid,
        EventKind::Load,
        EventPayload::Map(vec![("duration", PayloadValue::Number(120.))]),
    );
    control.dispatch_event(
        vid,
        EventKind::Error,
        EventPayload::Error {
            message: "broken".into(),
        },
    );
    press("fail");
    let mut failed = 0;
    for _ in 0..2 {
        while let Ok(batch) = batches.recv_timeout(Duration::from_millis(300)) {
            for item in batch.items {
                match item {
                    MountItem::Text { text, .. } if text.text == "failed" => failed += 1,
                    MountItem::Text { text, .. }
                        if text.text == "healthy" || text.text.starts_with("ready=true") =>
                    {
                        panic!("failed stream revived")
                    }
                    MountItem::Create {
                        kind: ViewKind::Video,
                        ..
                    } => panic!("failed candidate remounted A"),
                    _ => {}
                }
            }
        }
        assert_eq!(failed, 1);
        press("begin");
        control.dispatch_event(vid, EventKind::LoadStart, EventPayload::None);
        control.dispatch_event(vid, EventKind::Load, EventPayload::None);
        press("fail");
    }
    press("commit");
    press("publish");
    let mut new_host = false;
    while let Ok(batch) = batches.recv_timeout(Duration::from_millis(300)) {
        new_host |= batch
            .items
            .iter()
            .any(|item| matches!(item, MountItem::Create{id,kind:ViewKind::Video,..} if *id!=vid));
    }
    assert!(new_host);
}

// Restore the mini player while a real CMS request is blocked before its
// response. The CMS resolver passes direct episode URLs through unchanged.
fn delayed_detail_during_restore(quick: bool) -> impl IntoElement {
    use std::io::{Read, Write};
    let store = store_for(Status::Unknown);
    load(store, "B");
    store.seek_to_ms(23_000);
    let rt = store.rt();
    tokio_rt().block_on(rt.drain_playback_queue());
    let old_b = tokio_rt()
        .block_on(rt.storage.get_history("site", "B"))
        .unwrap()
        .unwrap();
    let generation = load(store, "A");
    attach_target(store, generation, "A");
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let (arrive, arrived) = oneshot::channel();
    let (release, wait) = std::sync::mpsc::channel();
    let (done, sent) = oneshot::channel();
    std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut bytes = [0; 4096];
        let n = socket.read(&mut bytes).unwrap();
        let query = String::from_utf8_lossy(&bytes[..n]);
        assert!(query.contains("ids=B"), "{query}");
        arrive.send(()).unwrap();
        wait.recv_timeout(Duration::from_secs(5)).unwrap();
        let body = r#"{"list":[{"vod_id":"B","vod_name":"B","vod_play_from":"hd","vod_play_url":"B-1$https://media.invalid/B-1.mp4#B-2$https://media.invalid/B-2.mp4"}]}"#;
        write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}", body.len(), body).unwrap();
        drop(socket);
        done.send(()).unwrap();
    });
    let mut a = store.active_vod_play_target.get_untracked().unwrap();
    a.site.api = format!("http://{addr}/api");
    let second = Episode {
        name: "A-2".into(),
        url: "https://media.invalid/A-2.mp4".into(),
    };
    a.detail_snapshot.play_sources[0]
        .episodes
        .push(second.clone());
    a.source_episodes.push(second);
    store.sites.set(vec![a.site.clone()]);
    store.active_vod_play_target.set(Some(a));
    store.enter_mini_player();
    if quick {
        store.quick_play_vod("site".into(), "B".into());
    } else {
        store.open_detail("site".into(), "B".into());
    }
    let verified = signal(false);
    store.spawn_app(async move {
        arrived.await.unwrap();
        let seq = store.detail_req_seq.get_untracked();
        store.restore_mini_player_to_full_window();
        assert_ne!(seq, store.detail_req_seq.get_untracked());
        assert!(store.pending_quick_play.get_untracked().is_none());
        release.send(()).unwrap();
        sent.await.unwrap();
        set_timeout(Duration::from_millis(200), move || {
            assert_eq!(
                store.current_detail.get_untracked().unwrap().summary.vod_id,
                "A"
            );
            assert_eq!(store.player_ui_stream_gen.get_untracked(), generation);
            assert_eq!(store.visible_player_episodes()[1].1.name, "A-2");
            if !quick {
                assert!(!store.play_active_vod_episode(generation + 1, "hd".into(), 1));
                assert!(store.play_active_vod_episode(generation, "hd".into(), 1));
            }
            let rt = rt.clone();
            let old_b = old_b.clone();
            set_timeout(Duration::from_millis(400), move || {
                let expected_url = if quick {
                    "https://media.invalid/A.mp4"
                } else {
                    "https://media.invalid/A-2.mp4"
                };
                assert_eq!(store.player_stream_url.get_untracked(), expected_url);
                tokio_rt().block_on(async {
                    let ctrl = rt.player.lock().await;
                    assert_eq!(ctrl.session().unwrap().vod_id, "A");
                    assert_eq!(ctrl.current_stream().unwrap().url, expected_url);
                    let a = rt.storage.get_history("site", "A").await.unwrap().unwrap();
                    assert_eq!(a.episode_name, if quick { "1" } else { "A-2" });
                    assert_eq!(a.play_flag, "hd");
                    assert_eq!(a.episode_index, i32::from(!quick));
                    let b = rt.storage.get_history("site", "B").await.unwrap().unwrap();
                    assert_eq!(b, old_b);
                });
                verified.set(true);
            });
        });
    });
    text(move || {
        if verified.get() {
            "verified"
        } else {
            "waiting"
        }
    })
}

#[component]
fn LateQuickDetail() -> impl IntoElement {
    delayed_detail_during_restore(true)
}
#[component]
fn LateBrowseDetail() -> impl IntoElement {
    delayed_detail_during_restore(false)
}

#[test]
fn delayed_quick_play_b_after_restore_never_resolves_or_writes_as_a() {
    check_harness(EngineConfig::new(EngineApp::Rust(Root::of::<
        LateQuickDetail,
    >())));
}

#[test]
fn delayed_browse_b_after_restore_selects_a_episode_from_active_snapshot() {
    check_harness(EngineConfig::new(EngineApp::Rust(Root::of::<
        LateBrowseDetail,
    >())));
}

playback_case!(
    renewal_paused_receipt_survives_buffering_then_first_media_play,
    RenewalPaused,
    {
        let store = store_for(Status::Unknown);
        let original = load(store, "film");
        attach_target(store, original, "film");
        let guard = store.begin_switch(SwitchKind::Renewal { origin: original });
        store.player_ticket_refresh_in_flight.set(true);
        store.pause_from_media_session();
        let rt = store.rt();
        tokio_rt().block_on(rt.drain_playback_queue());
        let mut ctrl = tokio_rt().block_on(rt.player.lock());
        tokio_rt()
            .block_on(ctrl.reload_vod(fixture("renewed").1, 0, 120_000))
            .unwrap();
        let generation = rt.commit_loaded_vod(&ctrl);
        let mut ack = tokio_rt().block_on(rt.apply_renewal_edits(
            &mut ctrl,
            RenewalReceipt {
                paused: false,
                state: PlayerState::Buffering,
                position: 0,
                pause_seq: rt.current_pause_intent_seq(),
                seek_seq: 0,
                backend_error: None,
                flush_error: None,
            },
            true,
        ));
        assert!(ack.paused);
        assert_eq!(ack.pause_seq, rt.current_pause_intent_seq());
        ack.state = PlayerState::Buffering; // stress a resource snapshot racing the confirmed pause
        drop(ctrl);
        assert!(store.publish_vod_identity(generation, "site", "film"));
        store.publish_renewal_transport(&ack);
        store.player_ticket_refresh_in_flight.set(false);
        drop(guard);
        assert_transport(store, PlayerState::Paused);
        assert!(store.player_user_paused.get_untracked());
        tokio_rt().block_on(async {
            assert_eq!(
                rt.player.lock().await.poll_live_backend_progress().await.2,
                PlayerState::Paused
            );
        });
        store.play_from_media_session();
        assert_transport(store, PlayerState::Playing);
    }
);

playback_case!(
    home_source_switch_retains_pause_reason_in_all_six_publication_windows,
    SwitchWindows,
    {
        for user_paused in [false, true] {
            for foreground_at in 0..3 {
                let store = store_for(Status::Unknown);
                load(store, "A");
                if user_paused {
                    store.pause_from_media_session();
                }
                let guard = store.begin_stream_switch();
                store.handle_ios_lifecycle_background();
                assert_transport(store, PlayerState::Paused);
                assert_eq!(store.ios_paused_by_lifecycle.get_untracked(), !user_paused);
                if foreground_at == 0 {
                    store.handle_ios_lifecycle_active();
                }
                let rt = store.rt();
                tokio_rt().block_on(rt.drain_playback_queue());
                let mut ctrl = tokio_rt().block_on(rt.player.lock());
                let stream = fixture("B").1;
                tokio_rt()
                    .block_on(ctrl.switch_source("alt".into(), 0, "1".into(), stream.clone()))
                    .unwrap();
                let generation = rt.commit_loaded_vod(&ctrl);
                let inherited = ctrl.state();
                drop(ctrl);
                if foreground_at == 1 {
                    store.handle_ios_lifecycle_active();
                }
                assert!(store.publish_vod_identity(generation, "site", "A"));
                store.prepare_for_new_stream(&stream.url, "", 0, inherited == PlayerState::Paused);
                store.player_stream_url.set(stream.url);
                store.player_state.set(inherited);
                drop(guard);
                if foreground_at == 2 {
                    store.handle_ios_lifecycle_active();
                }
                assert_transport(
                    store,
                    if user_paused {
                        PlayerState::Paused
                    } else {
                        PlayerState::Playing
                    },
                );
                assert_eq!(store.player_user_paused.get_untracked(), user_paused);
                assert!(!store.ios_paused_by_lifecycle.get_untracked());
            }
        }
    }
);

playback_case!(
    unknown_avkit_rate_is_physically_stopped_by_pause_stop_and_home,
    PhysicalPause,
    {
        use std::sync::atomic::{AtomicU64, Ordering};
        for action in 0..3 {
            let rate = Arc::new(AtomicU64::new(1));
            let output = rate.clone();
            let mut rt = StoreRuntime::new();
            rt.native_control_probe = Arc::new(|_| Status::Unknown);
            rt.native_force_pause = Arc::new(move |url, valid| {
                assert!(valid());
                assert_eq!(url, "https://media.invalid/rate.mp4");
                output.store(0, Ordering::Release);
                true
            });
            let store = AppStore::with_runtime(rt);
            store.route.set(Route::Player);
            store.is_headless_runtime.set(true);
            store.background_playback_enabled.set(false);
            load(store, "rate");
            store.toggle_play_pause();
            assert!(store.playback_paused());
            store.set_ios_native_pip_controls(true);
            rate.store(1, Ordering::Release);
            store.set_ios_native_pip_controls(false);
            assert!(store.playback_paused());
            let mut clock = 250;
            match action {
                0 => store.pause_from_media_session(),
                1 => store.stop_from_media_session(),
                _ => store.handle_ios_lifecycle_background(),
            }
            clock += 250 * rate.load(Ordering::Acquire);
            assert_eq!(clock, 250);
            assert_transport(store, PlayerState::Paused);
        }
    }
);

playback_case!(
    native_error_and_eof_reject_late_pause_stop_until_explicit_replay,
    NativeTerminal,
    {
        for error in [true, false] {
            let store = store_for(Status::Paused);
            let generation = load(store, "local_file");
            store.on_native_video_load(120.);
            store.player_fallback_attempted.set(true);
            store.set_ios_native_pip_controls(true);
            if error {
                store.on_native_video_error("decoder failed");
            } else {
                store.on_native_video_end();
            }
            let terminal = store.player_state.get_untracked();
            if error {
                assert!(matches!(terminal, PlayerState::Error(_)));
            } else {
                assert_eq!(terminal, PlayerState::Ended);
            }
            store.set_ios_native_pip_controls(false);
            store.sync_control_status(Status::Paused);
            store.sync_native_intent(true);
            store.pause_from_media_session();
            store.stop_from_media_session();
            assert_eq!(store.player_state.get_untracked(), terminal);
            assert!(!store.native_exit_reconciling.get_untracked());
            store.toggle_play_pause();
            if error {
                assert_eq!(store.player_state.get_untracked(), terminal);
            } else {
                assert_eq!(store.ended_consumed_gen.get_untracked(), None);
                assert_transport(store, PlayerState::Playing);
                store.on_native_video_end();
                assert_eq!(store.ended_consumed_gen.get_untracked(), Some(generation));
            }
        }
    }
);

#[component]
fn LatestPlay() -> impl IntoElement {
    let mut stores = Vec::new();
    for outcome in 0..3 {
        let store = store_for(Status::Unknown);
        load(store, "a");
        let b = store.begin_stream_switch();
        store.pause_from_media_session();
        assert_transport(store, PlayerState::Paused);
        let first = store
            .pending_cross_switch_user_intent
            .get_untracked()
            .unwrap();
        store.play_from_media_session();
        let last = store
            .pending_cross_switch_user_intent
            .get_untracked()
            .unwrap();
        assert!(last.0 > first.0 && !last.1);
        assert_transport(store, PlayerState::Playing);
        let c = (outcome == 2).then(|| store.begin_stream_switch());
        if outcome == 0 {
            load(store, "b");
        }
        drop(b);
        if outcome == 2 {
            load(store, "c");
        }
        drop(c);
        assert_transport(store, PlayerState::Playing);
        stores.push(store);
    }
    verified_after(move || {
        for store in stores {
            assert_eq!(store.pending_cross_switch_user_intent.get_untracked(), None);
            assert!(!store.player_user_paused.get_untracked());
        }
    })
}
#[test]
fn cross_stream_pause_play_latest_wins_success_failure_and_supersession() {
    check_harness(EngineConfig::new(EngineApp::Rust(Root::of::<LatestPlay>())));
}

playback_case!(
    cross_stream_latest_intent_survives_failed_candidate_before_b_release,
    CrossSwitchInterleave,
    {
        for play_after_pause in [false, true] {
            let store = store_for(Status::Unknown);
            load(store, "interleave");
            let b = store.begin_stream_switch();
            store.pause_from_media_session();
            if play_after_pause {
                store.play_from_media_session();
            }
            let c = store.begin_stream_switch();
            drop(c); // C fails first. B is still in flight and must retain the latest intent.
            let pending = store.pending_cross_switch_user_intent.get_untracked();
            assert_eq!(pending.map(|(_, paused)| paused), Some(!play_after_pause));
            drop(b); // B publishes/retains A and now consumes the still-current intent.
            assert_eq!(store.player_user_paused.get_untracked(), !play_after_pause);
            assert_transport(
                store,
                if play_after_pause {
                    PlayerState::Playing
                } else {
                    PlayerState::Paused
                },
            );
        }
    }
);

playback_case!(
    physical_pause_failure_retries_on_next_native_progress,
    PhysicalPauseRetry,
    {
        use std::sync::atomic::{AtomicU32, Ordering};
        let attempts = Arc::new(AtomicU32::new(0));
        let calls = attempts.clone();
        let mut rt = StoreRuntime::new();
        rt.native_control_probe = Arc::new(|_| Status::Unknown);
        rt.native_force_pause = Arc::new(move |_, valid| {
            assert!(valid());
            let n = calls.fetch_add(1, Ordering::AcqRel);
            n >= 1
        });
        let store = AppStore::with_runtime(rt);
        store.is_headless_runtime.set(true);
        store.route.set(Route::Player);
        load(store, "pause-retry");
        store.pause_from_media_session();
        assert!(store.pending_physical_pause.get_untracked().is_some());
        store.on_native_video_progress(0.25, 120.);
        assert!(attempts.load(Ordering::Acquire) >= 2);
        assert!(store.pending_physical_pause.get_untracked().is_none());
    }
);

playback_case!(
    transient_probe_wait_recovers_on_progress_without_host_buffer_false,
    ProbeWait,
    {
        use std::sync::atomic::{AtomicBool, Ordering};
        let waiting = Arc::new(AtomicBool::new(true));
        let probe = waiting.clone();
        let mut rt = StoreRuntime::new();
        rt.native_control_probe = Arc::new(move |_| {
            if probe.load(Ordering::Acquire) {
                Status::Waiting
            } else {
                Status::Playing
            }
        });
        let store = AppStore::with_runtime(rt);
        store.is_headless_runtime.set(true);
        store.route.set(Route::Player);
        load(store, "wait");
        store.on_native_video_load(120.);
        store.on_native_video_buffer(false);
        store.set_ios_native_pip_controls(true);
        store.set_ios_native_pip_controls(false);
        assert_eq!(store.player_state.get_untracked(), PlayerState::Buffering);
        assert!(!store.ios_native_buffering.get_untracked());
        assert!(store.probe_waiting_pending.get_untracked());
        store.player_intro_skip_ms.set(30_000);
        waiting.store(false, Ordering::Release);
        store.on_native_video_progress(0.25, 120.);
        assert_transport(store, PlayerState::Playing);
        assert!(!store.probe_waiting_pending.get_untracked());
        assert_eq!(store.player_position_ms.get_untracked(), 30_000);
        assert!(store.player_intro_skip_applied.get_untracked());
    }
);

#[test]
fn ready_same_url_error_during_switch_seeks_only_replacement_after_load() {
    let (engine, batches) = nsh_testing::start(EngineConfig::new(EngineApp::Rust(Root::of::<
        SameUrlNode,
    >())))
    .unwrap();
    let first = batches.recv_timeout(Duration::from_secs(5)).unwrap().items;
    let vid = first
        .iter()
        .find_map(|item| match item {
            MountItem::Create {
                id,
                kind: ViewKind::Video,
            } => Some(*id),
            _ => None,
        })
        .unwrap();
    let control = engine.control();
    let press = |name: &str| {
        let id = first
            .iter()
            .find_map(|item| match item {
                MountItem::Text { id, text, .. } if text.text == name => Some(*id),
                _ => None,
            })
            .unwrap();
        control.dispatch_event(id, EventKind::Press, EventPayload::None);
    };
    let ready = |id| {
        control.dispatch_event(id, EventKind::LoadStart, EventPayload::None);
        control.dispatch_event(
            id,
            EventKind::Load,
            EventPayload::Map(vec![("duration", PayloadValue::Number(120.))]),
        );
    };
    ready(vid);
    control.dispatch_event(
        vid,
        EventKind::Progress,
        EventPayload::Map(vec![
            ("currentTime", PayloadValue::Number(47.)),
            ("duration", PayloadValue::Number(120.)),
        ]),
    );
    let mut at_target = false;
    while let Ok(batch) = batches.recv_timeout(Duration::from_millis(250)) {
        at_target |= batch.items.iter().any(
            |item| matches!(item, MountItem::Text{text,..} if text.text == "ready=true pos=47000"),
        );
    }
    assert!(at_target);
    press("begin");
    control.dispatch_event(
        vid,
        EventKind::Error,
        EventPayload::Error {
            message: "retire".into(),
        },
    );
    press("commit");
    press("publish");
    let mut replacement = None;
    while let Ok(batch) = batches.recv_timeout(Duration::from_millis(350)) {
        for item in batch.items {
            match item {
                MountItem::Create {
                    id,
                    kind: ViewKind::Video,
                } if id != vid => replacement = Some(id),
                MountItem::Command {
                    command: nsh_core::Command::Seek(_),
                    ..
                } => panic!("early seek"),
                _ => {}
            }
        }
    }
    let new_vid = replacement.unwrap();
    ready(new_vid);
    let mut seeks = vec![];
    while let Ok(batch) = batches.recv_timeout(Duration::from_millis(350)) {
        for item in batch.items {
            if let MountItem::Command {
                id,
                command: nsh_core::Command::Seek(sec),
            } = item
            {
                seeks.push((id, sec));
            }
        }
    }
    assert_eq!(seeks, vec![(new_vid, 47.)]);
}

const WINDOWS_MEDIA: [&str; 4] = [
    r"C:\Videos\demo.mp4",
    "C:/Videos/demo.mp4",
    r"D:\我的 视频\测试 (1).mp4",
    r"\\nas\media\a b.mkv",
];

#[component]
fn WindowsFallback() -> impl IntoElement {
    view().children(WINDOWS_MEDIA.into_iter().map(|path| {
        let store = store_for(Status::Unknown);
        let rt = store.rt();
        let backend = DesktopPlayerBackend::from_mpv_result(Err(core_model::AppError::Player(
            "missing mpv_wait_event".into(),
        )));
        assert!(!backend.is_mpv());
        *tokio_rt().block_on(rt.player.lock()) =
            PlayerController::new(backend, Some(rt.storage.clone()));
        store.is_headless_runtime.set(false);
        store.player_backend_name.set("native-av".into());
        store.open_local_file(PathBuf::from(path));
        view()
            .child(crate::components::native_video_surface(store))
            .child(text(move || {
                if store.native_video_ready.get() {
                    let entry = tokio_rt()
                        .block_on(rt.storage.get_history("local_file", path))
                        .unwrap()
                        .unwrap();
                    assert_eq!(entry.vod_id, path);
                    format!("ready-{path}")
                } else {
                    "loading".into()
                }
            }))
    }))
}

#[test]
fn missing_mpv_windows_drive_unicode_and_unc_mount_with_raw_history_keys() {
    let (engine, batches) = nsh_testing::start(EngineConfig::new(EngineApp::Rust(Root::of::<
        WindowsFallback,
    >())))
    .unwrap();
    let mut ready = std::collections::HashSet::new();
    let mut sources = std::collections::HashSet::new();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < deadline && ready.len() < WINDOWS_MEDIA.len() {
        let Ok(batch) = batches.recv_timeout(Duration::from_millis(500)) else {
            continue;
        };
        for item in batch.items {
            match item {
                MountItem::NativeProps {
                    id,
                    props: nsh_core::NativeProps::Video(props),
                } => {
                    if let Some(src) = props.source
                        && sources.insert(src.to_string())
                    {
                        engine.control().dispatch_event(
                            id,
                            EventKind::LoadStart,
                            EventPayload::None,
                        );
                        engine.control().dispatch_event(
                            id,
                            EventKind::Load,
                            EventPayload::Map(vec![("duration", PayloadValue::Number(80.))]),
                        );
                    }
                }
                MountItem::Text { text, .. } => {
                    if let Some(path) = text.text.strip_prefix("ready-") {
                        ready.insert(path.to_owned());
                    }
                }
                _ => {}
            }
        }
    }
    assert_eq!(
        sources,
        WINDOWS_MEDIA.into_iter().map(str::to_owned).collect()
    );
    assert_eq!(ready, sources);
}

#[test]
fn windows_platform_manifest_includes_media_video_host_feature() {
    let manifest = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"))
        .expect("read nsh-app Cargo.toml");
    let windows = manifest
        .split("[target.'cfg(target_os = \"windows\")'.dependencies]")
        .nth(1)
        .expect("windows dependency section");
    let declaration = windows
        .lines()
        .find(|line| line.contains("nsh-platform-windows"))
        .expect("windows platform declaration");
    assert!(declaration.contains("\"media\""));
}

// Let the NSH UI executor deliver FIFO receipts before checking the presentation layer.
fn verified_after(check: impl FnOnce() + 'static) -> impl IntoElement {
    let done = signal(false);
    set_timeout(Duration::from_millis(180), move || {
        check();
        done.set(true);
    });
    text(move || if done.get() { "verified" } else { "waiting" })
}

macro_rules! deferred_case {
    ($test:ident, $root:ident, $body:expr) => {
        #[component]
        fn $root() -> impl IntoElement {
            $body
        }
        #[test]
        fn $test() {
            check_harness(EngineConfig::new(EngineApp::Rust(Root::of::<$root>())));
        }
    };
}

fn delayed_physical_pause(action: u8) -> impl IntoElement {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let rate = Arc::new(AtomicUsize::new(1));
    let attempts = Arc::new(AtomicUsize::new(0));
    let queued = Arc::new(std::sync::Mutex::new(None::<PauseValidity>));
    let mut runtime = StoreRuntime::new();
    let (output, count, on_main) = (rate.clone(), attempts.clone(), queued.clone());
    runtime.native_force_pause = Arc::new(move |_, valid| {
        if count.fetch_add(1, Ordering::AcqRel) == 0 {
            *on_main.lock().unwrap() = Some(valid);
            return false;
        }
        assert!(valid());
        output.store(0, Ordering::Release);
        true
    });
    let store = AppStore::with_runtime(runtime);
    store.route.set(Route::Player);
    let original = load(store, "physical");
    store.pause_from_media_session();
    assert_transport(store, PlayerState::Paused);
    match action {
        1 => {
            assert_ne!(original, load(store, "physical"));
        }
        2 => {
            store.play_from_media_session();
            assert_transport(store, PlayerState::Playing);
        }
        _ => {}
    }
    if action != 0 {
        let guard = queued.lock().unwrap().take().unwrap();
        assert!(!guard(), "timed-out main-queue write is stale");
    }
    verified_after(move || {
        assert_eq!(rate.load(Ordering::Acquire), usize::from(action != 0));
        assert_eq!(
            attempts.load(Ordering::Acquire),
            if action == 0 { 2 } else { 1 }
        );
        assert!(store.pending_physical_pause.get_untracked().is_none());
    })
}
deferred_case!(
    physical_pause_timeout_retries_and_stops_clock,
    RetryExpiry,
    delayed_physical_pause(0)
);
deferred_case!(
    physical_pause_timeout_rejects_same_url_new_generation,
    RetryOtherGeneration,
    delayed_physical_pause(1)
);
deferred_case!(
    physical_pause_timeout_never_overrides_new_play,
    RetryAfterPlay,
    delayed_physical_pause(2)
);

fn failed_media_pause(scenario: u8) -> impl IntoElement {
    let store = store_for(Status::Unknown);
    load(store, "pause-error");
    store.on_native_video_load(120.);
    let rt = store.rt();
    {
        let mut ctrl = tokio_rt().block_on(rt.player.lock());
        let DesktopPlayerBackend::Headless(backend) = ctrl.backend_mut() else {
            panic!()
        };
        backend.fail_next_pause = true;
    }
    if scenario == 2 {
        store.handle_ios_lifecycle_background();
    } else {
        store.pause_from_media_session();
        if scenario == 1 {
            // The failed first receipt must not overwrite a second, successful Pause.
            store.pause_from_media_session();
        }
    }
    tokio_rt().block_on(rt.drain_playback_queue());
    verified_after(move || match scenario {
        0 => {
            assert_transport(store, PlayerState::Playing);
            assert!(!store.player_user_paused.get_untracked());
            assert!(!rt.latest_user_paused());
            store.on_native_video_progress(4., 120.);
            assert_eq!(store.player_position_ms.get_untracked(), 4000);
            store.toggle_play_pause();
            assert_transport(store, PlayerState::Paused);
        }
        1 => {
            assert_transport(store, PlayerState::Paused);
            assert!(store.player_user_paused.get_untracked() && rt.latest_user_paused());
        }
        _ => {
            assert!(store.ios_paused_by_lifecycle.get_untracked());
            assert!(!store.player_user_paused.get_untracked());
            assert!(!rt.latest_user_paused());
            assert!(rt.start_paused());
            store.handle_ios_lifecycle_active();
            assert_transport(store, PlayerState::Playing);
        }
    })
}
deferred_case!(
    failed_system_pause_rolls_back_and_first_hud_click_pauses,
    FailPause,
    failed_media_pause(0)
);
deferred_case!(
    late_failed_pause_receipt_cannot_undo_new_pause,
    StaleFailPause,
    failed_media_pause(1)
);
#[component]
fn FailHome() -> impl IntoElement {
    failed_media_pause(2)
}
#[test]
fn failed_background_pause_keeps_lifecycle_without_user_pause() {
    let mut config = EngineConfig::new(EngineApp::Rust(Root::of::<FailHome>()));
    // Drive both lifecycle edges explicitly, without the host's automatic Active event.
    config.environment.os = Os::MacOs;
    check_harness(config);
}

fn interleaved_source_commit(resume: bool) -> impl IntoElement {
    let store = store_for(Status::Unknown);
    load(store, "film");
    let rt = store.rt();
    let b = store.begin_stream_switch();
    if resume {
        store.pause_from_media_session();
        assert_transport(store, PlayerState::Paused);
    }
    let mut ctrl = tokio_rt().block_on(rt.player.lock());
    let replacement = fixture("alt").1;
    // Hold the controller through the pending flush and C's failure. A's queued
    // command cannot run until after B has claimed the replacement generation.
    let inherited = rt.start_paused();
    assert_eq!(inherited, resume);
    let mut request = Box::pin(ctrl.switch_source_with_pause(
        "alt".into(),
        0,
        "1".into(),
        replacement.clone(),
        inherited,
    ));
    tokio_rt().block_on(std::future::poll_fn(|cx| {
        assert!(request.as_mut().poll(cx).is_pending());
        std::task::Poll::Ready(())
    }));
    if resume {
        store.play_from_media_session();
    } else {
        store.pause_from_media_session();
    }
    let c = store.begin_stream_switch();
    drop(c);
    let pending = store
        .pending_cross_switch_user_intent
        .get_untracked()
        .unwrap();
    assert_eq!(pending.1, !resume);
    tokio_rt().block_on(request).unwrap();
    let generation = rt.commit_loaded_vod(&ctrl);
    let state = ctrl.state();
    drop(ctrl);
    assert!(store.publish_vod_identity(generation, "site", "film"));
    store.prepare_for_new_stream(&replacement.url, "", 0, inherited);
    store.player_stream_url.set(replacement.url);
    store.player_state.set(state);
    b.published();
    drop(b);
    assert_eq!(
        store.pending_cross_switch_user_intent.get_untracked(),
        Some(pending)
    );
    assert_transport(
        store,
        if resume {
            PlayerState::Playing
        } else {
            PlayerState::Paused
        },
    );
    verified_after(move || {
        assert_eq!(store.pending_cross_switch_user_intent.get_untracked(), None);
        assert_eq!(store.player_user_paused.get_untracked(), !resume);
        assert_eq!(
            tokio_rt()
                .block_on(rt.player.lock())
                .session()
                .unwrap()
                .play_flag,
            "alt"
        );
        store.toggle_play_pause();
        assert_transport(
            store,
            if resume {
                PlayerState::Paused
            } else {
                PlayerState::Playing
            },
        );
    })
}
deferred_case!(
    play_during_locked_source_flush_survives_newer_failed_episode,
    PlayLocked,
    interleaved_source_commit(true)
);
deferred_case!(
    pause_during_locked_source_flush_survives_newer_failed_episode,
    PauseLocked,
    interleaved_source_commit(false)
);

fn delay_resolution(store: AppStore) -> (oneshot::Receiver<()>, oneshot::Sender<bool>) {
    let (arrive, arrived) = oneshot::channel();
    let (release, wait) = oneshot::channel();
    *store.rt().resolve_gate.lock().unwrap() = Some((arrive, wait));
    (arrived, release)
}

fn mock_quick_b_detail(store: AppStore, mut site: SiteConfig) {
    use std::io::{Read, Write};
    let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    site.api = format!("http://{}/api", server.local_addr().unwrap());
    store.sites.set(vec![site]);
    std::thread::spawn(move || {
        let (mut socket, _) = server.accept().unwrap();
        let mut data = [0; 4096];
        let n = socket.read(&mut data).unwrap();
        assert!(String::from_utf8_lossy(&data[..n]).contains("ids=B"));
        let body = r#"{"list":[{"vod_id":"B","vod_name":"B","vod_play_from":"hd","vod_play_url":"B-1$https://media.invalid/B-1.mp4"}]}"#;
        write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body).unwrap();
    });
}
#[component]
fn RestoreDuringResolution() -> impl IntoElement {
    let store = store_for(Status::Unknown);
    let generation = load(store, "A");
    attach_target(store, generation, "A");
    mock_quick_b_detail(
        store,
        store.active_vod_play_target.get_untracked().unwrap().site,
    );
    let (arrived, release) = delay_resolution(store);
    store.enter_mini_player();
    store.quick_play_vod("site".into(), "B".into());
    let done = signal(false);
    store.spawn_app(async move {
        arrived.await.unwrap();
        assert_eq!(
            store.current_detail.get_untracked().unwrap().summary.vod_id,
            "B"
        );
        assert!(store.pending_quick_play_seq.get_untracked().is_some());
        store.restore_mini_player_to_full_window();
        assert_eq!(store.control_generation(), Some(generation));
        store.toggle_play_pause();
        assert_transport(store, PlayerState::Paused);
        release.send(true).unwrap();
        set_timeout(Duration::from_millis(250), move || {
            let rt = store.rt();
            assert_eq!(store.control_generation(), Some(generation));
            assert_eq!(store.player_title.get_untracked(), "A");
            let mut ctrl = tokio_rt().block_on(rt.player.lock());
            assert_eq!(ctrl.session().unwrap().vod_id, "A");
            let DesktopPlayerBackend::Headless(b) = ctrl.backend_mut() else {
                panic!()
            };
            assert_eq!(b.load_history.len(), 1);
            assert!(
                tokio_rt()
                    .block_on(rt.storage.get_history("site", "B"))
                    .unwrap()
                    .is_none()
            );
            done.set(true);
        });
    });
    text(move || if done.get() { "verified" } else { "waiting" })
}
#[test]
fn restore_mini_after_quick_detail_before_url_resolution_keeps_a_controllable() {
    check_harness(EngineConfig::new(EngineApp::Rust(Root::of::<
        RestoreDuringResolution,
    >())));
}

playback_case!(
    last_episode_media_stop_and_pause_preserve_ended_until_replay,
    LastStop,
    {
        let store = store_for(Status::Unknown);
        let generation = load(store, "last");
        attach_target(store, generation, "last");
        store.on_native_video_end();
        store.stop_from_media_session();
        store.pause_from_media_session();
        assert_eq!(store.player_state.get_untracked(), PlayerState::Ended);
        assert!(store.pending_auto_next.get_untracked().is_none());
        store.play_from_media_session();
        assert_transport(store, PlayerState::Playing);
        assert_eq!(store.control_generation(), Some(generation));
    }
);

#[derive(Clone, Copy, PartialEq)]
enum NextAction {
    Stop,
    Pause,
    PausePlay,
    Reject,
    CommittedStop,
    CommittedPause,
}
fn control_next(action: NextAction) -> impl IntoElement {
    use NextAction::*;
    let store = store_for(Status::Unknown);
    let generation = load(store, "series");
    attach_target(store, generation, "series");
    let mut active = store.active_vod_play_target.get_untracked().unwrap();
    let next = Episode {
        name: "2".into(),
        url: "https://media.invalid/second.mp4".into(),
    };
    active.source_episodes.push(next.clone());
    active.detail_snapshot.play_sources[0].episodes.push(next);
    store.active_vod_play_target.set(Some(active));
    let committed = matches!(action, CommittedPause | CommittedStop);
    let rt = store.rt();
    let (arrived, release) = if committed {
        let (arrive, arrived) = oneshot::channel();
        let (release, wait) = oneshot::channel();
        *rt.publication_gate.lock().unwrap() = Some((arrive, wait));
        (arrived, release)
    } else {
        delay_resolution(store)
    };
    store.on_native_video_end();
    assert!(store.auto_next_requested.get_untracked());
    let done = signal(false);
    store.spawn_app(async move {
        arrived.await.unwrap();
        assert_eq!(rt.current_stream_gen() != generation, committed);
        match action {
            Stop | CommittedStop => store.stop_from_media_session(),
            PausePlay => {
                store.pause_from_media_session();
                store.play_from_media_session();
            }
            _ => store.pause_from_media_session(),
        }
        assert_eq!(store.player_state.get_untracked(), PlayerState::Ended);
        if action == Stop {
            assert_eq!(store.control_generation(), Some(generation));
            assert!(!store.auto_next_requested.get_untracked());
        } else if committed {
            tokio_rt().block_on(rt.drain_playback_queue());
            assert!(tokio_rt().block_on(rt.player.lock()).is_paused());
        } else {
            assert_eq!(rt.start_paused(), action != PausePlay);
        }
        release.send(action != Reject).unwrap();
        set_timeout(Duration::from_millis(350), move || {
            assert!(store.pending_auto_next.get_untracked().is_none());
            assert!(!store.auto_next_requested.get_untracked());
            if matches!(action, Stop | Reject) {
                assert_eq!(store.player_state.get_untracked(), PlayerState::Ended);
                assert_eq!(store.control_generation(), Some(generation));
                assert_eq!(
                    tokio_rt()
                        .block_on(rt.player.lock())
                        .session()
                        .unwrap()
                        .episode_index,
                    0
                );
                store.play_from_media_session();
                assert_transport(store, PlayerState::Playing);
                assert_eq!(store.player_position_ms.get_untracked(), 0);
            } else {
                assert_eq!(store.control_generation(), Some(rt.current_stream_gen()));
                assert_eq!(
                    tokio_rt()
                        .block_on(rt.player.lock())
                        .session()
                        .unwrap()
                        .episode_index,
                    1
                );
                assert_transport(
                    store,
                    if action == PausePlay {
                        PlayerState::Playing
                    } else {
                        PlayerState::Paused
                    },
                );
                assert_eq!(
                    store.player_user_paused.get_untracked(),
                    action != PausePlay
                );
            }
            done.set(true);
        });
    });
    text(move || if done.get() { "verified" } else { "waiting" })
}
deferred_case!(
    eof_stop_cancels_slow_next_without_changing_terminal_a,
    SlowNextStop,
    control_next(NextAction::Stop)
);
deferred_case!(
    eof_pause_loads_slow_next_in_paused_state,
    SlowNextPause,
    control_next(NextAction::Pause)
);
deferred_case!(
    eof_play_supersedes_pause_while_next_resolves,
    SlowNextPlay,
    control_next(NextAction::PausePlay)
);
deferred_case!(
    eof_failed_next_discards_candidate_pause_and_allows_replay,
    SlowNextReject,
    control_next(NextAction::Reject)
);
deferred_case!(
    eof_stop_after_commit_before_publication_pauses_b,
    PostCommitStop,
    control_next(NextAction::CommittedStop)
);
deferred_case!(
    eof_pause_after_commit_before_publication_pauses_b,
    PostCommitPause,
    control_next(NextAction::CommittedPause)
);

#[component]
fn FileDropPaths() -> impl IntoElement {
    let store = store_for(Status::Unknown);
    let rt = store.rt();
    view()
        .child(text("drop-target").on_file_drop(move |ev: &FileDropEvent| {
            store.handle_desktop_file_drop(ev);
        }))
        .child(text(move || {
            let file = store.player_stream_url.get();
            if file.is_empty() {
                return "waiting".to_owned();
            }
            let history = tokio_rt()
                .block_on(rt.storage.get_history("local_file", &file))
                .unwrap()
                .unwrap();
            assert_eq!(history.vod_id, file);
            format!("saved-{file}")
        }))
}
#[test]
fn real_file_drop_event_uses_decoded_picker_path_as_sqlite_key() {
    let (engine, batches) = nsh_testing::start(EngineConfig::new(EngineApp::Rust(Root::of::<
        FileDropPaths,
    >())))
    .unwrap();
    let batch = batches.recv_timeout(Duration::from_secs(3)).unwrap();
    let target = batch
        .items
        .iter()
        .find_map(|item| match item {
            MountItem::Text { id, text, .. } if text.text == "drop-target" => Some(*id),
            _ => None,
        })
        .unwrap();
    for (uri, picker) in [
        ("file:///C:/Videos/demo.mp4", r"C:\Videos\demo.mp4"),
        (
            "file:///C:/%E6%88%91%E7%9A%84%20%E8%A7%86%E9%A2%91/a%231%2520.mp4",
            r"C:\我的 视频\a#1%20.mp4",
        ),
        #[cfg(not(windows))]
        ("file:///tmp/a%20b%231.mp4", "/tmp/a b#1.mp4"),
    ] {
        engine.control().dispatch_event(
            target,
            EventKind::FileDrop,
            EventPayload::FileDrop(vec![uri.to_string()]),
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            let batch = batches
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .unwrap();
            if batch.items.iter().any(|item|matches!(item,MountItem::Text{text,..} if text.text==format!("saved-{picker}"))) {break;}
        }
    }
}

#[component]
fn PickerDropHistory() -> impl IntoElement {
    let store = store_for(Status::Unknown);
    let path = std::env::temp_dir().join(format!(
        "dragonfly-我的 视频-{}-#1%20.mp4",
        std::process::id()
    ));
    std::fs::write(&path, []).unwrap();
    let key = path.to_str().unwrap().to_owned();
    let mut event = FileDropEvent::default();
    event.uris.push(Url::from_file_path(&path).unwrap().into());
    let done = signal(false);
    store.open_local_file(path.clone());
    set_timeout(Duration::from_millis(180), move || {
        assert_eq!(store.player_stream_url.get_untracked(), key);
        store.handle_desktop_file_drop(&event);
        set_timeout(Duration::from_millis(180), move || {
            assert_eq!(store.player_stream_url.get_untracked(), key);
            store.open_detail("local_file".into(), key.clone());
            set_timeout(Duration::from_millis(180), move || {
                std::fs::remove_file(path).unwrap();
                let rt = store.rt();
                let mut ctrl = tokio_rt().block_on(rt.player.lock());
                let DesktopPlayerBackend::Headless(b) = ctrl.backend_mut() else {
                    panic!()
                };
                assert_eq!(b.load_history.len(), 3);
                assert!(b.load_history.iter().all(|(url, _)| url == &key));
                assert_eq!(
                    tokio_rt()
                        .block_on(rt.storage.get_history("local_file", &key))
                        .unwrap()
                        .unwrap()
                        .vod_id,
                    key
                );
                done.set(true);
            });
        });
    });
    text(move || if done.get() { "verified" } else { "waiting" })
}
#[test]
fn picker_drop_and_history_reopen_use_one_existing_file_with_literal_percent() {
    check_harness(EngineConfig::new(EngineApp::Rust(Root::of::<
        PickerDropHistory,
    >())));
}
deferred_case!(
    unc_picker_keeps_raw_share_path_without_uri_fallback,
    UncPicker,
    {
        let store = store_for(Status::Unknown);
        let key = r"\\nas\media\a b.mkv";
        store.open_local_file(PathBuf::from(key));
        verified_after(move || {
            assert_eq!(store.player_stream_url.get_untracked(), key);
            assert_eq!(
                tokio_rt()
                    .block_on(store.rt().storage.get_history("local_file", key))
                    .unwrap()
                    .unwrap()
                    .vod_id,
                key
            );
        })
    }
);

fn pause_failure_with_intervening_seek(hud: bool, newer: Option<bool>) -> impl IntoElement {
    let store = store_for(Status::Unknown);
    load(store, "seek-between");
    let rt = store.rt();
    {
        let mut ctrl = tokio_rt().block_on(rt.player.lock());
        let DesktopPlayerBackend::Headless(backend) = ctrl.backend_mut() else {
            panic!()
        };
        backend.fail_next_pause = true;
    }
    if hud {
        store.toggle_play_pause();
    } else {
        store.pause_from_media_session();
    }
    let intent = rt.current_pause_intent_seq();
    store.seek_to_ms(47_000);
    assert_eq!(rt.current_pause_intent_seq(), intent);
    match newer {
        Some(true) => store.pause_from_media_session(),
        Some(false) => store.handle_ios_lifecycle_background(),
        None => {}
    }
    tokio_rt().block_on(rt.drain_playback_queue());
    verified_after(move || {
        assert_eq!(store.player_position_ms.get_untracked(), 47_000);
        match newer {
            Some(true) => {
                assert_transport(store, PlayerState::Paused);
                assert!(store.player_user_paused.get_untracked());
            }
            Some(false) => {
                assert!(store.ios_paused_by_lifecycle.get_untracked());
                assert!(!rt.latest_user_paused());
                assert_transport(store, PlayerState::Paused);
                store.handle_ios_lifecycle_active();
                assert_transport(store, PlayerState::Playing);
            }
            None => {
                assert_transport(store, PlayerState::Playing);
                assert!(!store.player_user_paused.get_untracked() && !rt.latest_user_paused());
                store.toggle_play_pause();
                assert_transport(store, PlayerState::Paused);
            }
        }
    })
}
deferred_case!(
    failed_system_pause_then_seek_accepts_transport_rollback,
    SystemPauseSeek,
    pause_failure_with_intervening_seek(false, None)
);
deferred_case!(
    failed_hud_pause_then_seek_accepts_transport_rollback,
    HudPauseSeek,
    pause_failure_with_intervening_seek(true, None)
);
deferred_case!(
    failed_pause_then_seek_does_not_override_second_pause,
    NewPauseSeek,
    pause_failure_with_intervening_seek(false, Some(true))
);
#[component]
fn HomePauseSeek() -> impl IntoElement {
    pause_failure_with_intervening_seek(false, Some(false))
}
#[test]
fn failed_pause_then_seek_respects_new_home_constraint() {
    let mut config = EngineConfig::new(EngineApp::Rust(Root::of::<HomePauseSeek>()));
    config.environment.os = Os::MacOs;
    check_harness(config);
}

fn cross_candidate(store: AppStore) -> StreamSwitchGuard {
    let play_seq = store.play_req_seq.get_untracked().wrapping_add(1);
    store.play_req_seq.set(play_seq);
    store.begin_switch(SwitchKind::CrossStream { play_seq })
}

// Drive the Ended -> auto-next code paths with the controller locked across
// SQLite's first Pending. The UI still shows A and cannot address B by ID yet.
fn automatic_episode_during_first_write(action: NextAction) {
    auto_next_write_with_candidate(action, None);
}
fn auto_next_write_with_candidate(action: NextAction, fail_before_control: Option<bool>) {
    let store = store_for(Status::Unknown);
    let rt = store.rt();
    let original = load(store, "auto");
    store.player_state.set(PlayerState::Ended);
    store.ended_consumed_gen.set(Some(original));
    let guard = cross_candidate(store);
    let request = store.pending_episode();
    store.pending_auto_next.set(Some(request));
    store.auto_next_requested.set(true);
    let mut ctrl = tokio_rt().block_on(rt.player.lock());
    let exit = rt.current_vod_exit_gen();
    assert!(rt.admit_play(request.play));
    let (mut session, _) = fixture("auto");
    let stream = fixture("second").1;
    session.episode_index = 1;
    let mut load = Box::pin(ctrl.load_vod_with_pause(session, stream.clone(), 0, 120_000, true));
    tokio_rt().block_on(std::future::poll_fn(|cx| {
        assert!(load.as_mut().poll(cx).is_pending());
        std::task::Poll::Ready(())
    }));
    // C issues a newer play number, then its resolution fails before or
    // after the media command. B owns the decoder and is still inside load.
    let mut c = fail_before_control.map(|_| cross_candidate(store));
    if fail_before_control == Some(true) {
        drop(c.take());
    }
    match action {
        NextAction::Stop => store.stop_from_media_session(),
        NextAction::Pause => store.pause_from_media_session(),
        NextAction::PausePlay => {
            store.pause_from_media_session();
            store.play_from_media_session();
        }
        _ => unreachable!(),
    }
    drop(c);
    if fail_before_control.is_some() {
        assert_ne!(request.play, store.play_req_seq.get_untracked());
        assert_eq!(rt.start_paused(), action != NextAction::PausePlay);
        assert_eq!(rt.switches().len(), 1);
    }
    assert_eq!(rt.current_stream_gen(), original);
    assert_eq!(store.player_state.get_untracked(), PlayerState::Ended);
    tokio_rt().block_on(load).unwrap();
    assert!(ctrl.is_paused());
    let generation = rt.commit_loaded_vod(&ctrl);
    rt.start_committed_vod(&mut ctrl, exit, 0, Some(request.play));
    let state = ctrl.state();
    assert_eq!(ctrl.position_ms(), 0);
    let paused = action != NextAction::PausePlay;
    assert_eq!(ctrl.is_paused(), paused);
    drop(ctrl);
    assert!(store.publish_vod_identity(generation, "site", "auto"));
    store.prepare_for_new_stream(&stream.url, "", 0, paused);
    store.player_stream_url.set(stream.url);
    store.player_state.set(state);
    guard.published();
    drop(guard);
    assert_transport(
        store,
        if paused {
            PlayerState::Paused
        } else {
            PlayerState::Playing
        },
    );
    assert_eq!(store.player_user_paused.get_untracked(), paused);
}
playback_case!(
    auto_next_stop_while_first_sqlite_flush_pending,
    NextFlushStop,
    {
        automatic_episode_during_first_write(NextAction::Stop);
    }
);
playback_case!(
    auto_next_pause_while_first_sqlite_flush_pending,
    NextFlushPause,
    {
        automatic_episode_during_first_write(NextAction::Pause);
    }
);
playback_case!(
    auto_next_pause_play_while_first_sqlite_flush_pending,
    NextFlushPlay,
    {
        automatic_episode_during_first_write(NextAction::PausePlay);
    }
);

#[component]
fn RetiredResolve() -> impl IntoElement {
    let store = store_for(Status::Unknown);
    let old = load(store, "origin");
    attach_target(store, old, "origin");
    store.on_native_video_load(120.);
    let (arrived, release) = delay_resolution(store);
    assert!(store.play_active_vod_episode(old, "hd".into(), 0));
    let done = signal(false);
    store.spawn_app(async move {
        arrived.await.unwrap();
        let (c_arrived, c_release) = delay_resolution(store);
        assert!(store.play_active_vod_episode(old, "hd".into(), 0));
        c_arrived.await.unwrap();
        c_release.send(false).unwrap();
        set_timeout(Duration::from_millis(180), move || {
            assert!(!store.player_stream_switching.get_untracked());
            assert_eq!(store.control_generation(), Some(old));
            store.toggle_play_pause();
            assert_transport(store, PlayerState::Paused);
            store.toggle_play_pause();
            store.on_native_video_progress(7., 120.);
            assert_eq!(store.player_position_ms.get_untracked(), 7000);
            store.seek_to_ms(47_000);
            assert_transport(store, PlayerState::Playing);
            assert_eq!(
                tokio_rt().block_on(store.rt().player.lock()).position_ms(),
                47_000
            );
            release.send(true).unwrap();
            set_timeout(Duration::from_millis(180), move || {
                assert_eq!(store.control_generation(), Some(old));
                assert!(store.rt().switches().is_empty());
                done.set(true);
            });
        });
    });
    text(move || if done.get() { "verified" } else { "waiting" })
}
#[test]
fn failed_c_releases_a_while_unadmitted_b_is_still_resolving() {
    check_harness(EngineConfig::new(EngineApp::Rust(
        Root::of::<RetiredResolve>(),
    )));
}
playback_case!(
    failed_c_preserves_admitted_b_and_latest_play_until_publication,
    KeepAdmitted,
    {
        let store = store_for(Status::Unknown);
        load(store, "A");
        let rt = store.rt();
        let b = cross_candidate(store);
        store.pause_from_media_session();
        assert!(rt.admit_play(store.play_req_seq.get_untracked()));
        store.play_from_media_session();
        let intent = rt.current_pause_intent_seq();
        drop(cross_candidate(store));
        assert!(store.player_stream_switching.get_untracked());
        assert_eq!(
            store.pending_cross_switch_user_intent.get_untracked(),
            Some((intent, false))
        );
        load(store, "B");
        b.published();
        drop(b);
        assert_transport(store, PlayerState::Playing);
    }
);

fn overlapping_renewal(hud: bool, pause_last: bool) {
    let store = store_for(Status::Unknown);
    let original = load(store, "A");
    let rt = store.rt();
    let b = cross_candidate(store);
    if pause_last {
        store.play_from_media_session();
    } else {
        store.pause_from_media_session();
    }
    let first = rt.current_pause_intent_seq();
    store.player_ticket_refresh_in_flight.set(true);
    let renewal = store.begin_switch(SwitchKind::Renewal { origin: original });
    assert!(store.control_generation().is_none());
    if hud {
        store.toggle_play_pause();
    } else if pause_last {
        store.pause_from_media_session();
    } else {
        store.play_from_media_session();
    }
    let seq = rt.current_pause_intent_seq();
    assert!(seq > first);
    assert_eq!(
        store.pending_cross_switch_user_intent.get_untracked(),
        Some((seq, pause_last))
    );
    assert!(rt.admit_play(store.play_req_seq.get_untracked()));
    let current = load(store, "B");
    b.published();
    drop(b);
    assert_eq!(store.control_generation(), Some(current));
    drop(renewal);
    assert_transport(
        store,
        if pause_last {
            PlayerState::Paused
        } else {
            PlayerState::Playing
        },
    );
    assert_eq!(store.player_user_paused.get_untracked(), pause_last);
    assert_eq!(rt.latest_user_paused(), pause_last);
    assert_eq!(rt.current_pause_intent_seq(), seq);
}
playback_case!(
    renewal_during_episode_switch_keeps_latest_system_play,
    RenewalSystemPlay,
    {
        overlapping_renewal(false, false);
    }
);
playback_case!(
    renewal_during_episode_switch_keeps_latest_hud_play,
    RenewalHudPlay,
    {
        overlapping_renewal(true, false);
    }
);
playback_case!(
    renewal_during_episode_switch_keeps_latest_pause,
    RenewalSystemPause,
    {
        overlapping_renewal(false, true);
        overlapping_renewal(true, true);
    }
);

playback_case!(
    avkit_entry_retires_pre_entry_pause_before_first_progress,
    RetirePhysical,
    {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let calls = Arc::new(AtomicUsize::new(0));
        let queued = Arc::new(std::sync::Mutex::new(None::<PauseValidity>));
        let (count, last) = (calls.clone(), queued.clone());
        let mut rt = StoreRuntime::new();
        rt.native_control_probe = Arc::new(|_| Status::Unknown);
        rt.native_force_pause = Arc::new(move |_, valid| {
            count.fetch_add(1, Ordering::AcqRel);
            *last.lock().unwrap() = Some(valid);
            false
        });
        let store = AppStore::with_runtime(rt);
        store.is_headless_runtime.set(true);
        store.route.set(Route::Player);
        load(store, "avkit");
        store.on_native_video_load(120.);
        assert!(!store.playback_paused());
        store.pause_from_media_session();
        assert!(store.playback_paused());
        assert_eq!(calls.load(Ordering::Acquire), 1);
        store.set_ios_native_pip_controls(true);
        assert!(!queued.lock().unwrap().as_ref().unwrap()());
        store.on_native_video_progress(0.25, 120.);
        assert_eq!(calls.load(Ordering::Acquire), 1);
        assert!(store.pending_physical_pause.get_untracked().is_none());
    }
);

#[component]
fn PausedMpvError() -> impl IntoElement {
    let mut runtime = StoreRuntime::new();
    runtime.backend_name = "libmpv".into();
    let store = AppStore::with_runtime(runtime);
    store.route.set(Route::Player);
    load(store, "decoder");
    store.pause_from_media_session();
    assert_transport(store, PlayerState::Paused);
    let rt = store.rt();
    {
        let mut ctrl = tokio_rt().block_on(rt.player.lock());
        let DesktopPlayerBackend::Headless(backend) = ctrl.backend_mut() else {
            panic!()
        };
        backend.simulated_live_position_ms = Some(98_000);
        backend.state = PlayerState::Error("decoder failed".into());
    }
    let done = signal(false);
    set_timeout(Duration::from_millis(850), move || {
        assert_eq!(
            store.player_state.get_untracked(),
            PlayerState::Error("decoder failed".into())
        );
        assert_eq!(
            store.player_error_message.get_untracked().as_deref(),
            Some("decoder failed")
        );
        assert_eq!(store.player_position_ms.get_untracked(), 0);
        assert_eq!(tokio_rt().block_on(rt.player.lock()).position_ms(), 0);
        assert_eq!(
            tokio_rt()
                .block_on(rt.storage.get_history("site", "decoder"))
                .unwrap()
                .unwrap()
                .position_ms,
            0
        );
        done.set(true);
    });
    text(move || if done.get() { "verified" } else { "waiting" })
}
#[test]
fn paused_mpv_poll_surfaces_decoder_error_without_clock_or_history_tick() {
    check_harness(EngineConfig::new(EngineApp::Rust(
        Root::of::<PausedMpvError>(),
    )));
}

fn held_live_publication(line: bool) -> impl IntoElement {
    live_with_hud_input(line, true, 0)
}
fn live_with_hud_input(line: bool, paused: bool, clicks: usize) -> impl IntoElement {
    let store = store_for(Status::Unknown);
    let rt = store.rt();
    store.route.set(Route::Live);
    let mut channel = LiveChannel {
        name: "A".into(),
        group: "group".into(),
        urls: vec![
            "https://media.invalid/a".into(),
            "https://media.invalid/backup".into(),
        ],
        tvg_id: None,
        tvg_name: None,
        tvg_logo: None,
        headers: HashMap::new(),
    };
    let req = rt.begin_live_request();
    let (res, origin) = rt
        .commit_live_load(0, req, || {
            tokio_rt()
                .block_on(rt.player.lock())
                .load_live(fixture("live").1)
                .map_err(|e| e.to_string())
        })
        .unwrap();
    res.unwrap();
    store.player_stream_url.set(channel.urls[0].clone());
    store.player_ui_stream_gen.set(origin);
    store.player_is_live.set(true);
    store.active_live_channel.set(Some(channel.clone()));
    store.player_state.set(PlayerState::Playing);
    if paused {
        store.pause_from_media_session();
        assert_transport(store, PlayerState::Paused);
    }
    let (arrive, arrived) = oneshot::channel();
    let (release, wait) = oneshot::channel();
    *rt.publication_gate.lock().unwrap() = Some((arrive, wait));
    if line {
        store.step_live_line(1);
    } else {
        channel.name = "B".into();
        channel.urls[0] = "https://media.invalid/other".into();
        store.select_live_channel_at_line(channel, 0);
    }
    let done = signal(false);
    store.spawn_app(async move {
        arrived.await.unwrap();
        assert_eq!(store.player_ui_stream_gen.get_untracked(), origin);
        assert_ne!(rt.current_stream_gen(), origin);
        assert_eq!(tokio_rt().block_on(rt.player.lock()).is_paused(), paused);
        for _ in 0..clicks {
            store.toggle_play_pause();
        }
        let desired = paused ^ (clicks % 2 == 1);
        assert_eq!(rt.latest_user_paused(), desired);
        release.send(true).unwrap();
        set_timeout(Duration::from_millis(200), move || {
            assert_eq!(store.control_generation(), Some(rt.current_stream_gen()));
            assert_eq!(store.tv_live_line_index.get_untracked(), usize::from(line));
            assert_transport(
                store,
                if desired {
                    PlayerState::Paused
                } else {
                    PlayerState::Playing
                },
            );
            assert_eq!(store.player_user_paused.get_untracked(), desired);
            store.play_from_media_session();
            assert_transport(store, PlayerState::Playing);
            done.set(true);
        });
    });
    text(move || if done.get() { "verified" } else { "waiting" })
}
deferred_case!(
    paused_live_channel_stays_silent_through_delayed_publication,
    PausedChannel,
    held_live_publication(false)
);
deferred_case!(
    paused_live_line_stays_silent_through_delayed_publication,
    PausedLine,
    held_live_publication(true)
);

playback_case!(
    mounted_video_pause_edge_retires_retry_but_unchanged_pause_retries_unknown,
    MountedPauseEdge,
    {
        use std::sync::atomic::{AtomicUsize, Ordering};
        for already_paused in [false, true] {
            let attempts = Arc::new(AtomicUsize::new(0));
            let count = attempts.clone();
            let mut runtime = StoreRuntime::new();
            runtime.native_control_probe = Arc::new(|_| Status::Unknown);
            runtime.native_force_pause = Arc::new(move |_, valid| {
                assert!(valid());
                count.fetch_add(1, Ordering::AcqRel) != 0
            });
            let store = AppStore::with_runtime(runtime);
            store.is_headless_runtime.set(true);
            store.route.set(Route::Player);
            load(store, "mounted");
            store.native_video_ref.set(Some(element_ref()));
            store.on_native_video_load(120.);
            if already_paused {
                // A paused backend snapshot also sets VideoProps.paused,
                // independently of the explicit user flag.
                store.player_state.set(PlayerState::Paused);
            }
            store.pause_from_media_session();
            assert_eq!(
                store.pending_physical_pause.get_untracked().is_some(),
                already_paused
            );
            if !already_paused {
                store.set_ios_native_pip_controls(true);
            }
            store.on_native_video_progress(0.25, 120.);
            assert_eq!(
                attempts.load(Ordering::Acquire),
                if already_paused { 2 } else { 0 }
            );
            assert!(store.pending_physical_pause.get_untracked().is_none());
        }
    }
);

playback_case!(
    admitted_next_stop_after_newer_resolution_failure,
    NextStopAfterFailure,
    {
        auto_next_write_with_candidate(NextAction::Stop, Some(true));
    }
);

playback_case!(
    admitted_next_stop_before_newer_resolution_failure,
    NextStopBeforeFailure,
    {
        auto_next_write_with_candidate(NextAction::Stop, Some(false));
    }
);

playback_case!(
    admitted_next_pause_after_newer_resolution_failure,
    NextPauseAfterFailure,
    {
        auto_next_write_with_candidate(NextAction::Pause, Some(true));
    }
);

playback_case!(
    admitted_next_pause_before_newer_resolution_failure,
    NextPauseBeforeFailure,
    {
        auto_next_write_with_candidate(NextAction::Pause, Some(false));
    }
);

playback_case!(
    admitted_next_pauseplay_after_newer_resolution_failure,
    NextPausePlayAfterFailure,
    {
        auto_next_write_with_candidate(NextAction::PausePlay, Some(true));
    }
);

playback_case!(
    admitted_next_pauseplay_before_newer_resolution_failure,
    NextPausePlayBeforeFailure,
    {
        auto_next_write_with_candidate(NextAction::PausePlay, Some(false));
    }
);

fn avkit_repeat_pause_expiry(use_deadline: bool) -> impl IntoElement {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let attempts = Arc::new(AtomicUsize::new(0));
    let running = Arc::new(AtomicBool::new(false));
    let pending = Arc::new(std::sync::Mutex::new(None::<PauseValidity>));
    let mut runtime = StoreRuntime::new();
    let probe = running.clone();
    runtime.native_control_probe = Arc::new(move |_| {
        if probe.load(Ordering::Acquire) {
            Status::Playing
        } else {
            Status::Unknown
        }
    });
    let (count, queue, physical) = (attempts.clone(), pending.clone(), running.clone());
    runtime.native_force_pause = Arc::new(move |_, valid| {
        assert!(valid());
        count.fetch_add(1, Ordering::AcqRel);
        *queue.lock().unwrap() = Some(valid);
        physical.swap(false, Ordering::AcqRel)
    });
    let store = AppStore::with_runtime(runtime);
    store.is_headless_runtime.set(true);
    store.route.set(Route::Player);
    load(store, "native-repeat");
    store.native_video_ref.set(Some(element_ref()));
    store.on_native_video_load(120.);
    store.set_ios_native_pip_controls(true);
    store.pause_from_media_session();
    store.pause_from_media_session();
    assert_eq!(attempts.load(Ordering::Acquire), 1);
    if use_deadline {
        // Block just this UI harness: a queued UIKit write must expire even
        // before an overdue UI timer gets the chance to clean up the request.
        std::thread::sleep(Duration::from_millis(620));
        assert!(!pending.lock().unwrap().as_ref().unwrap()());
        store.on_native_video_progress(0.0, 120.);
        assert_eq!(attempts.load(Ordering::Acquire), 1);
    } else {
        for _ in 0..12 {
            store.on_native_video_progress(0.0, 120.);
        }
        assert_eq!(attempts.load(Ordering::Acquire), 4);
    }
    assert!(store.pending_physical_pause.get_untracked().is_none());
    let done = signal(false);
    set_timeout(Duration::from_millis(650), move || {
        assert!(store.ios_native_pip_controls.get_untracked());
        assert!(!pending.lock().unwrap().as_ref().unwrap()());
        running.store(true, Ordering::Release);
        for i in 1..=3 {
            store.on_native_video_progress(i as f32 / 4., 120.);
        }
        assert!(running.load(Ordering::Acquire));
        assert_eq!(
            attempts.load(Ordering::Acquire),
            if use_deadline { 1 } else { 4 }
        );
        assert_eq!(store.player_position_ms.get_untracked(), 750);
        done.set(true);
    });
    text(move || if done.get() { "verified" } else { "waiting" })
}
deferred_case!(
    avkit_repeated_pause_stops_after_four_unknown_lookups,
    AvkitFourAttempts,
    avkit_repeat_pause_expiry(false)
);
deferred_case!(
    avkit_queued_pause_expires_before_delayed_ui_timer,
    AvkitHardDeadline,
    avkit_repeat_pause_expiry(true)
);

fn avkit_play_cancels_stale_pause(resumed: Status, timer_first: bool) -> impl IntoElement {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let physical = Arc::new(std::sync::Mutex::new(Status::Unknown));
    let attempts = Arc::new(AtomicUsize::new(0));
    let (probe, output, calls) = (physical.clone(), physical.clone(), attempts.clone());
    let mut runtime = StoreRuntime::new();
    runtime.native_control_probe = Arc::new(move |_| *probe.lock().unwrap());
    runtime.native_force_pause = Arc::new(move |_, valid| {
        assert!(valid());
        calls.fetch_add(1, Ordering::AcqRel);
        let mut status = output.lock().unwrap();
        if *status == Status::Unknown {
            return false;
        }
        *status = Status::Paused;
        true
    });
    let store = AppStore::with_runtime(runtime);
    store.is_headless_runtime.set(true);
    store.route.set(Route::Player);
    load(store, "avkit-play-cancel");
    store.native_video_ref.set(Some(element_ref()));
    store.on_native_video_load(120.);
    store.set_ios_native_pip_controls(true);
    store.pause_from_media_session(); // Mounted property edge pauses the item.
    assert_eq!(attempts.load(Ordering::Acquire), 0);
    store.pause_from_media_session(); // Repeated Pause, owner temporarily unknown.
    let pending = store.pending_physical_pause.get_untracked().unwrap();
    assert!(pending.is_retry);
    assert_eq!(attempts.load(Ordering::Acquire), 1);

    *physical.lock().unwrap() = resumed;
    assert!(std::time::Instant::now() < pending.deadline);
    if !timer_first {
        store.on_native_video_progress(0.25, 120.);
        assert!(store.pending_physical_pause.get_untracked().is_none());
        assert_eq!(attempts.load(Ordering::Acquire), 1);
        assert_eq!(store.player_position_ms.get_untracked(), 250);
    }
    verified_after(move || {
        // The 60 ms retry may also be the first observer of native Play.
        assert!(store.ios_native_pip_controls.get_untracked());
        assert!(store.pending_physical_pause.get_untracked().is_none());
        assert_eq!(*physical.lock().unwrap(), resumed);
        store.on_native_video_progress(0.5, 120.);
        assert_eq!(store.player_position_ms.get_untracked(), 500);
        assert_eq!(attempts.load(Ordering::Acquire), 1);

        // A new explicit Pause must still act on both Playing and Waiting.
        store.pause_from_media_session();
        assert_eq!(attempts.load(Ordering::Acquire), 2);
        assert_eq!(*physical.lock().unwrap(), Status::Paused);
        assert!(store.pending_physical_pause.get_untracked().is_none());
    })
}

deferred_case!(
    avkit_playing_cancels_old_pause_before_first_progress,
    AvkitPlayingCancelsPause,
    avkit_play_cancels_stale_pause(Status::Playing, false)
);
deferred_case!(
    avkit_waiting_cancels_old_pause_before_first_progress,
    AvkitWaitingCancelsPause,
    avkit_play_cancels_stale_pause(Status::Waiting, false)
);
deferred_case!(
    avkit_timer_retires_old_pause_before_first_progress,
    AvkitTimerCancelsPause,
    avkit_play_cancels_stale_pause(Status::Waiting, true)
);

fn empty_repo() -> RepoConfig {
    RepoConfig {
        id: "new".into(),
        name: "new".into(),
        url: "https://media.invalid/repo".into(),
        spider_jar: None,
        wallpaper: None,
        flags: vec![],
        hosts: vec![],
        rules: vec![],
        ads: vec![],
        sites: vec![],
        lives: vec![],
        parses: vec![],
        updated_at: 0,
    }
}

fn replace_repo_at_first_write(before_play: bool) {
    let store = store_for(Status::Unknown);
    let rt = store.rt();
    load(store, "repo-A");
    let guard = cross_candidate(store);
    let request = store.play_req_seq.get_untracked();
    assert!(rt.admit_play(request));
    let mut ctrl = tokio_rt().block_on(rt.player.lock());
    let exit = rt.current_vod_exit_gen();
    let (session, stream) = fixture("repo-B");
    let mut flight = Box::pin(ctrl.load_vod_with_pause(session, stream, 0, 120_000, true));
    tokio_rt().block_on(std::future::poll_fn(|cx| {
        assert!(flight.as_mut().poll(cx).is_pending());
        std::task::Poll::Ready(())
    }));
    if before_play {
        store.apply_loaded_repo(empty_repo());
    }
    tokio_rt().block_on(flight).unwrap();
    let b = rt.commit_vod_in_repo(&ctrl, 0, false);
    rt.start_committed_vod(&mut ctrl, exit, 0, Some(request));
    assert_eq!(ctrl.is_paused(), before_play);
    drop(ctrl);
    if !before_play {
        store.apply_loaded_repo(empty_repo());
    }
    tokio_rt().block_on(rt.drain_playback_queue());
    assert!(tokio_rt().block_on(rt.player.lock()).is_paused());
    assert_eq!(rt.current_stream_gen(), b);
    assert_ne!(store.repo_gen.get_untracked(), 0);
    store.pause_retired_repo_output();
    drop(guard);
    tokio_rt().block_on(rt.drain_playback_queue());
    assert!(tokio_rt().block_on(rt.player.lock()).is_paused());
    assert!(store.control_generation().is_none());
}
playback_case!(
    repo_replaced_during_first_sqlite_write_never_starts_b,
    RepoAtWrite,
    {
        replace_repo_at_first_write(true);
    }
);
playback_case!(
    repo_replaced_after_play_before_publication_pauses_b,
    RepoAtPublish,
    {
        replace_repo_at_first_write(false);
    }
);

fn stale_replay_before_manual_seek(fail_seek: bool) -> impl IntoElement {
    let store = store_for(Status::Unknown);
    let rt = store.rt();
    let generation = load(store, "replay");
    {
        let mut ctrl = tokio_rt().block_on(rt.player.lock());
        tokio_rt().block_on(ctrl.seek(120_000)).unwrap();
        let DesktopPlayerBackend::Headless(backend) = ctrl.backend_mut() else {
            panic!()
        };
        backend.state = PlayerState::Ended;
        backend.fail_next_seek = fail_seek;
        backend.fail_next_play = !fail_seek;
    }
    store.player_position_ms.set(120_000);
    store.player_state.set(PlayerState::Ended);
    store.ended_consumed_gen.set(Some(generation));
    store.toggle_play_pause();
    // Delay all UI acknowledgements until both commands finish in the FIFO.
    store.seek_to_ms(47_000);
    tokio_rt().block_on(rt.drain_playback_queue());
    verified_after(move || {
        assert_eq!(store.ended_consumed_gen.get_untracked(), None);
        assert_eq!(store.player_position_ms.get_untracked(), 47_000);
        assert_transport(store, PlayerState::Paused);
        assert!(store.player_user_paused.get_untracked());
        store.toggle_play_pause();
        assert_transport(store, PlayerState::Playing);
        assert_eq!(tokio_rt().block_on(rt.player.lock()).position_ms(), 47_000);
        assert_eq!(store.player_position_ms.get_untracked(), 47_000);
    })
}
deferred_case!(
    failed_replay_seek_cannot_rewind_newer_47s_seek,
    ReplaySeekStale,
    stale_replay_before_manual_seek(true)
);
deferred_case!(
    failed_replay_play_cannot_rewind_newer_47s_seek,
    ReplayPlayStale,
    stale_replay_before_manual_seek(false)
);

fn reopen_local_with_history(pos: i64, draft: bool) -> impl IntoElement {
    let store = store_for(Status::Unknown);
    let rt = store.rt();
    let path = std::env::temp_dir().join(format!(
        "蜻蜓 第八轮 #1%20-{}-{pos}-{draft}.mp4",
        std::process::id()
    ));
    std::fs::write(&path, []).unwrap();
    let key = path.to_str().unwrap().to_owned();
    let mut history = WatchHistory {
        id: core_model::media_record_id("local_file", &key),
        site_key: "local_file".into(),
        vod_id: key.clone(),
        title: "local".into(),
        poster: None,
        play_flag: "本地文件".into(),
        episode_index: 0,
        episode_name: "local".into(),
        position_ms: if draft { 1000 } else { pos },
        duration_ms: 120_000,
        intro_skip_ms: 0,
        outro_skip_ms: 0,
        updated_at: Utc::now().timestamp(),
    };
    tokio_rt()
        .block_on(rt.storage.upsert_history(history.clone()))
        .unwrap();
    if draft {
        history.position_ms = pos;
        history.updated_at += 10;
        rt.unsaved_histories
            .lock()
            .unwrap()
            .record_failed_flush(history);
    }
    store.open_detail("local_file".into(), key.clone());
    verified_after(move || {
        std::fs::remove_file(path).unwrap();
        let start = if pos >= 117_000 { 0 } else { pos as u64 };
        let db = tokio_rt()
            .block_on(rt.storage.get_history("local_file", &key))
            .unwrap()
            .unwrap();
        assert_eq!((db.position_ms, db.duration_ms), (start as i64, 120_000));
        let mut ctrl = tokio_rt().block_on(rt.player.lock());
        assert_eq!((ctrl.position_ms(), ctrl.duration_ms()), (start, 120_000));
        let DesktopPlayerBackend::Headless(b) = ctrl.backend_mut() else {
            panic!()
        };
        assert_eq!(b.load_history, vec![(key, start)]);
        assert_eq!(
            (
                store.player_position_ms.get_untracked(),
                store.player_duration_ms.get_untracked()
            ),
            (start, 120_000)
        );
    })
}
deferred_case!(
    local_history_reopens_47s_in_backend_sqlite_and_ui,
    LocalStart,
    reopen_local_with_history(47_000, false)
);
deferred_case!(
    local_history_near_eof_restarts_preserving_duration,
    LocalNearEnd,
    reopen_local_with_history(117_000, false)
);
deferred_case!(
    local_history_newer_unsaved_47s_wins_over_sqlite,
    LocalUnsaved,
    reopen_local_with_history(47_000, true)
);

fn live_fixture_channel() -> LiveChannel {
    LiveChannel {
        name: "L".into(),
        group: "fixture".into(),
        urls: vec!["https://media.invalid/live-L".into()],
        tvg_id: None,
        tvg_name: None,
        tvg_logo: None,
        headers: HashMap::new(),
    }
}
deferred_case!(
    live_choice_retires_stalled_quick_vod_without_mini,
    LiveBeatsQuick,
    {
        let store = store_for(Status::Unknown);
        store.route.set(Route::Discover);
        mock_quick_b_detail(store, fixture_site());
        let (arrived, release) = delay_resolution(store);
        store.quick_play_vod("site".into(), "B".into());
        let done = signal(false);
        store.spawn_app(async move {
            arrived.await.unwrap();
            assert!(matches!(store.route.get_untracked(), Route::Detail { .. }));
            assert!(!store.player_mini_mode.get_untracked());
            assert!(store.pending_quick_play_seq.get_untracked().is_some());
            store.navigate(Route::Live);
            store.select_live_channel(live_fixture_channel());
            set_timeout(Duration::from_millis(220), move || {
                assert!(store.pending_quick_play_seq.get_untracked().is_none());
                assert!(!store.player_stream_switching.get_untracked());
                assert!(store.player_is_live.get_untracked());
                store.toggle_play_pause();
                assert_transport(store, PlayerState::Paused);
                store.toggle_play_pause();
                assert_transport(store, PlayerState::Playing);
                release.send(true).unwrap();
                set_timeout(Duration::from_millis(200), move || {
                    let rt = store.rt();
                    let mut ctrl = tokio_rt().block_on(rt.player.lock());
                    assert!(ctrl.current_stream().unwrap().is_live);
                    let DesktopPlayerBackend::Headless(b) = ctrl.backend_mut() else {
                        panic!()
                    };
                    assert_eq!(b.load_history.len(), 1);
                    assert!(
                        tokio_rt()
                            .block_on(rt.storage.get_history("site", "B"))
                            .unwrap()
                            .is_none()
                    );
                    assert_eq!(store.route.get_untracked(), Route::Live);
                    assert_eq!(store.player_title.get_untracked(), "L");
                    done.set(true);
                });
            });
        });
        text(move || if done.get() { "verified" } else { "waiting" })
    }
);

fn source_switch_vs_renewal(order: u8) -> impl IntoElement {
    let store = store_for(Status::Unknown);
    let rt = store.rt();
    let origin = load(store, "ticket-A");
    let old = rt.committed_vod().unwrap();
    let exit = rt.current_vod_exit_gen();
    attach_target(store, origin, "ticket-A");
    store.sites.set(vec![fixture_site()]);
    let (arrived, release) = delay_resolution(store);
    store.switch_player_source_preserve_episode("alternate".into());
    let done = signal(false);
    store.spawn_app(async move {
        arrived.await.unwrap();
        let renewal = store.begin_switch(SwitchKind::Renewal { origin });
        if order == 0 {
            let mut ctrl = tokio_rt().block_on(rt.player.lock());
            assert!(rt.renewal_is_current(0, origin, exit));
            let mut refreshed = fixture("ticket-A").1;
            refreshed.url.push_str("?token=renewed");
            tokio_rt()
                .block_on(ctrl.reload_vod_with_pause(refreshed, 47_000, 120_000, true))
                .unwrap();
            let next = rt.commit_vod_in_repo(&ctrl, 0, true);
            rt.start_committed_vod(&mut ctrl, exit, 0, None);
            drop(ctrl);
            let current = rt.committed_vod().unwrap();
            assert_ne!(old.generation, current.generation);
            assert_ne!(old.url, current.url);
            assert_eq!(old.session_id, current.session_id);
            store
                .active_vod_play_target
                .update(|a| a.as_mut().unwrap().stream_gen = next);
            assert!(store.publish_vod_identity(next, "site", "ticket-A"));
            store.player_stream_url.set(current.url);
        } else if order == 2 {
            store.open_local_file(PathBuf::from("/tmp/dragonfly-r8-local-C.mp4"));
        }
        set_timeout(Duration::from_millis(160), move || {
            if order == 2 {
                assert_eq!(rt.committed_vod().unwrap().site, "local_file");
            }
            release.send(true).unwrap();
            set_timeout(Duration::from_millis(250), move || {
                assert!(!rt.renewal_is_current(0, origin, exit));
                drop(renewal);
                let next = rt.committed_vod().unwrap();
                assert_ne!(old.session_id, next.session_id);
                let ctrl = tokio_rt().block_on(rt.player.lock());
                assert!(next.matches(&ctrl));
                if order == 2 {
                    assert_eq!(next.site, "local_file");
                    assert_eq!(next.url, "/tmp/dragonfly-r8-local-C.mp4");
                } else {
                    assert_eq!(next.flag, "alternate");
                    assert_eq!(store.selected_play_flag.get_untracked(), "alternate");
                    assert_eq!(next.vod, "ticket-A");
                    if order == 0 {
                        assert_eq!(ctrl.position_ms(), 47_000);
                    }
                }
                assert_eq!(store.control_generation(), Some(next.generation));
                done.set(true);
            });
        });
    });
    text(move || if done.get() { "verified" } else { "waiting" })
}
deferred_case!(
    delayed_source_switch_survives_same_episode_ticket_renewal,
    SourceAfterTicket,
    source_switch_vs_renewal(0)
);
deferred_case!(
    committed_source_switch_rejects_late_old_ticket,
    SourceBeforeTicket,
    source_switch_vs_renewal(1)
);
deferred_case!(
    real_local_file_session_rejects_delayed_online_source_and_ticket,
    SourceAfterFile,
    source_switch_vs_renewal(2)
);

fn vod_with_hud_input(paused: bool, clicks: usize) -> impl IntoElement {
    let store = store_for(Status::Unknown);
    let rt = store.rt();
    let old = load(store, "hud-A");
    attach_target(store, old, "hud-A");
    if paused {
        store.toggle_play_pause();
        assert_transport(store, PlayerState::Paused);
    }
    let (arrive, arrived) = oneshot::channel();
    let (release, wait) = oneshot::channel();
    *rt.publication_gate.lock().unwrap() = Some((arrive, wait));
    assert!(store.play_active_vod_episode(old, "hd".into(), 0));
    let done = signal(false);
    store.spawn_app(async move {
        arrived.await.unwrap();
        assert_ne!(old, rt.current_stream_gen());
        assert!(store.current_bound_stream_gen().is_none());
        let seq = rt.current_pause_intent_seq();
        for _ in 0..clicks {
            store.toggle_play_pause();
        }
        assert_eq!(rt.current_pause_intent_seq(), seq + clicks as u64);
        let desired = paused ^ (clicks % 2 == 1);
        assert_eq!(rt.latest_user_paused(), desired);
        release.send(true).unwrap();
        set_timeout(Duration::from_millis(200), move || {
            assert_eq!(store.control_generation(), Some(rt.current_stream_gen()));
            assert_eq!(store.player_user_paused.get_untracked(), desired);
            assert_transport(
                store,
                if desired {
                    PlayerState::Paused
                } else {
                    PlayerState::Playing
                },
            );
            done.set(true);
        });
    });
    text(move || if done.get() { "verified" } else { "waiting" })
}
deferred_case!(
    hud_pause_in_vod_commit_publication_gap,
    VodGapPause,
    vod_with_hud_input(false, 1)
);
deferred_case!(
    hud_resume_in_vod_commit_publication_gap,
    VodGapResume,
    vod_with_hud_input(true, 1)
);
deferred_case!(
    hud_pause_play_in_vod_commit_publication_gap,
    VodGapTwice,
    vod_with_hud_input(false, 2)
);
deferred_case!(
    hud_pause_in_live_commit_publication_gap,
    LiveGapPause,
    live_with_hud_input(false, false, 1)
);
deferred_case!(
    hud_resume_in_live_commit_publication_gap,
    LiveGapResume,
    live_with_hud_input(false, true, 1)
);
deferred_case!(
    hud_pause_play_in_live_commit_publication_gap,
    LiveGapTwice,
    live_with_hud_input(true, false, 2)
);
