use gpui::{App, KeyBinding, actions};

actions!(
    echo,
    [
        TogglePlayPause,
        NextTrack,
        PrevTrack,
        FocusSearch,
        CloseOverlay,
        ToggleExpanded,
        ToggleMute,
        SeekForward,
        SeekBackward,
        VolumeUp,
        VolumeDown,
        ToggleGameMode,
    ]
);

pub fn register_keybindings(cx: &mut App) {
    let playback_ctx = Some("EchoWorkspace && !SearchInput");
    cx.bind_keys([
        KeyBinding::new("space", TogglePlayPause, playback_ctx),
        KeyBinding::new("ctrl-f", FocusSearch, Some("EchoWorkspace")),
        KeyBinding::new("ctrl-shift-g", ToggleGameMode, Some("EchoWorkspace")),
        KeyBinding::new("escape", CloseOverlay, None),
        KeyBinding::new("right", SeekForward, playback_ctx),
        KeyBinding::new("left", SeekBackward, playback_ctx),
        KeyBinding::new("up", VolumeUp, playback_ctx),
        KeyBinding::new("down", VolumeDown, playback_ctx),
        KeyBinding::new("m", ToggleMute, playback_ctx),
        KeyBinding::new("e", ToggleExpanded, playback_ctx),
        KeyBinding::new("n", NextTrack, playback_ctx),
        KeyBinding::new("p", PrevTrack, playback_ctx),
    ]);
}

#[cfg(test)]
mod tests {
    use gpui::{KeyBindingContextPredicate, KeyContext};

    #[test]
    fn workspace_bindings_ignore_search_input() {
        let predicate = KeyBindingContextPredicate::parse("EchoWorkspace && !SearchInput")
            .expect("valid predicate");
        let workspace = KeyContext::try_from("EchoWorkspace").expect("valid context");
        let search = KeyContext::try_from("SearchInput").expect("valid context");

        assert!(predicate.depth_of(std::slice::from_ref(&workspace)).is_some());
        assert!(predicate.depth_of(&[workspace, search]).is_none());
    }
}
