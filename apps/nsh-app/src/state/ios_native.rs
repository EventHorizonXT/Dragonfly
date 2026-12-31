//! Match the physical AVPlayer before observing or pausing it. NSURL treats
//! unqualified paths as files and encodes spaces in absoluteString.
fn normalized(source: &str) -> Option<url::Url> {
    if source.contains("://") {
        url::Url::parse(source).ok()
    } else {
        url::Url::from_file_path(source).ok()
    }
}

fn owner_index(target: &str, candidates: &[Option<String>]) -> Option<usize> {
    if target.is_empty() {
        return None;
    }
    // A candidate without an inspectable URL has no physical ownership proof. Read-only
    // probing may report Unknown, but write operations such as force_pause must never stop an
    // unrelated AVPlayer merely because it is the only visible item.
    let target = normalized(target)?;
    let mut matching = candidates
        .iter()
        .enumerate()
        .filter_map(|(index, candidate)| {
            (normalized(candidate.as_deref()?)? == target).then_some(index)
        });
    let index = matching.next()?;
    matching.next().is_none().then_some(index)
}

#[cfg(target_os = "ios")]
pub(super) use platform::{force_pause, probe};

#[cfg(target_os = "ios")]
mod platform {
    use super::{
        super::{NativePlaybackControlStatus as Status, PauseValidity},
        owner_index,
    };
    use dispatch2::DispatchQueue;
    use objc2::{
        MainThreadMarker, msg_send,
        runtime::{AnyClass, AnyObject, Bool},
        sel,
    };
    use objc2_foundation::NSString;
    use objc2_ui_kit::UIApplication;
    use std::{collections::HashSet, sync::mpsc, time::Duration};

    pub(crate) fn probe(url: &str) -> Status {
        on_main(url, None).unwrap_or(Status::Unknown)
    }

    pub(crate) fn force_pause(url: &str, valid: PauseValidity) -> bool {
        on_main(url, Some(valid)) == Some(Status::Paused)
    }

    fn on_main(url: &str, pause: Option<PauseValidity>) -> Option<Status> {
        let timeout = Duration::from_millis(80);
        let start = std::time::Instant::now();
        let deadline = start + timeout;
        if let Some(main) = MainThreadMarker::new() {
            return inspect(main, url, pause, deadline);
        }
        // No ObjC pointers cross the queue. Do not execute a timed-out pause
        // against a later player that happens to use the same URL.
        let (tx, rx) = mpsc::sync_channel(1);
        let url = url.to_owned();
        DispatchQueue::main().exec_async(move || {
            if let Some(main) = MainThreadMarker::new()
                && start.elapsed() < timeout
            {
                let _ = tx.send(inspect(main, &url, pause, deadline));
            }
        });
        rx.recv_timeout(timeout).ok().flatten()
    }

    fn inspect(
        main: MainThreadMarker,
        url: &str,
        pause: Option<PauseValidity>,
        deadline: std::time::Instant,
    ) -> Option<Status> {
        let app = UIApplication::sharedApplication(main);
        let mut players = HashSet::new();
        // SAFETY: All traversal is synchronous on the main thread. Arrays and
        // their contents are borrowed from UIKit for the current run-loop turn.
        unsafe {
            let windows: *mut AnyObject = msg_send![&*app, windows];
            let mut layers: Vec<*mut AnyObject> = Vec::new();
            let mut controllers: Vec<*mut AnyObject> = Vec::new();
            for window in children(windows) {
                let hidden: Bool = msg_send![window, isHidden];
                if hidden.as_bool() {
                    continue;
                }
                layers.push(msg_send![window, layer]);
                controllers.push(msg_send![window, rootViewController]);
            }
            for (stack, class) in [
                (&mut layers, AnyClass::get(c"AVPlayerLayer")),
                (&mut controllers, AnyClass::get(c"AVPlayerViewController")),
            ] {
                let Some(class) = class else { continue };
                let mut visited = HashSet::new();
                while let Some(node) = stack.pop() {
                    if node.is_null() || !visited.insert(node) {
                        continue;
                    }
                    let matches: Bool = msg_send![node, isKindOfClass: class];
                    if matches.as_bool() {
                        let player: *mut AnyObject = msg_send![node, player];
                        if !player.is_null() {
                            players.insert(player);
                        }
                    }
                    let layer: Bool = msg_send![node, respondsToSelector: sel!(sublayers)];
                    if layer.as_bool() {
                        stack.extend(children(msg_send![node, sublayers]));
                    } else {
                        stack.extend(children(msg_send![node, childViewControllers]));
                        stack.push(msg_send![node, presentedViewController]);
                    }
                }
            }
            let mut candidates = Vec::new();
            let mut urls = Vec::new();
            for player in players {
                let item: *mut AnyObject = msg_send![player, currentItem];
                if item.is_null() {
                    continue;
                }
                let asset: *mut AnyObject = msg_send![item, asset];
                let has_url: Bool = msg_send![asset, respondsToSelector: sel!(URL)];
                let mut identity = None;
                if has_url.as_bool() {
                    let source: *mut AnyObject = msg_send![asset, URL];
                    if !source.is_null() {
                        let text: *const NSString = msg_send![source, absoluteString];
                        identity = text.as_ref().map(|s| s.to_string());
                    }
                }
                urls.push(identity);
                candidates.push((player, item));
            }
            let (player, item) = candidates[owner_index(url, &urls)?];
            let current: *mut AnyObject = msg_send![player, currentItem];
            if current != item {
                return None;
            }
            if let Some(valid) = pause {
                if !valid() || std::time::Instant::now() >= deadline {
                    return None;
                }
                let _: () = msg_send![player, pause];
            }
            let status: isize = msg_send![player, timeControlStatus];
            Some(match status {
                0 => Status::Paused,
                1 => Status::Waiting,
                2 => Status::Playing,
                _ => Status::Unknown,
            })
        }
    }

    unsafe fn children(array: *mut AnyObject) -> Vec<*mut AnyObject> {
        if array.is_null() {
            return Vec::new();
        }
        let count: usize = unsafe { msg_send![array, count] };
        (0..count)
            .map(|i| unsafe { msg_send![array, objectAtIndex: i] })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::owner_index;

    #[test]
    fn unknown_single_player_is_never_a_physical_pause_owner() {
        assert_eq!(owner_index("file:///tmp/a.mp4", &[None]), None);
        assert_eq!(owner_index("https://example.org/a", &[None]), None);
    }

    #[test]
    fn file_spaces_and_escaped_urls_require_a_unique_physical_owner() {
        let item = Some("file:///tmp/a%20b.mp4".into());
        assert_eq!(
            owner_index("/tmp/a b.mp4", std::slice::from_ref(&item)),
            Some(0)
        );
        assert_eq!(
            owner_index("file:///tmp/a b.mp4", &[None, item.clone()]),
            Some(1)
        );
        assert_eq!(
            owner_index("/tmp/new.mp4", std::slice::from_ref(&item)),
            None
        );
        assert_eq!(owner_index("/tmp/a b.mp4", &[item.clone(), item]), None);
        assert_eq!(
            owner_index("https://a/b", &[Some("https://other/b".into())]),
            None
        );
        assert_eq!(owner_index("https://a/b", &[None]), None);
        assert_eq!(owner_index("https://a/b", &[None, None]), None);
        assert_eq!(
            owner_index("https://a/b", &[Some("https://other/b".into()), None]),
            None
        );
    }
}
