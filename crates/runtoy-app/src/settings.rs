//! Applying settings changes coming from the WebView.
//!
//! Kept apart from [`crate::bridge`] on purpose: that module is transport (what
//! the JSON means), this one is policy (what a change does to the running app).

use runtoy_config::RuntoyConfig;

use crate::bridge::ConfigPatch;

/// What changed, so the caller knows what side effects to run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Applied {
    /// The window needs its backdrop or opacity re-applied.
    pub appearance: bool,
    /// The result limit changed, so the current list must be recomputed.
    pub limit: bool,
    /// The hotkey text changed; it takes effect after a restart.
    pub hotkey: bool,
}

/// Merge a patch into `config`, returning what needs re-applying.
///
/// Unknown enum names are ignored rather than rejected: a typo in the WebView
/// must not leave the user unable to change anything, and the previous value is
/// already the safe fallback.
pub fn apply(config: &mut RuntoyConfig, patch: &ConfigPatch) -> Applied {
    let mut applied = Applied::default();

    if let Some(theme) = &patch.theme {
        if matches!(theme.as_str(), "system" | "dark" | "light") {
            config.theme = theme.clone();
            applied.appearance = true;
        } else {
            tracing::warn!(%theme, "ignoring unknown theme");
        }
    }

    if let Some(name) = &patch.backdrop {
        let parsed = match name.as_str() {
            "none" => Some(runtoy_config::BackdropTheme::None),
            "acrylic" => Some(runtoy_config::BackdropTheme::Acrylic),
            "mica" => Some(runtoy_config::BackdropTheme::Mica),
            "mica_alt" => Some(runtoy_config::BackdropTheme::MicaAlt),
            other => {
                tracing::warn!(backdrop = %other, "ignoring unknown backdrop");
                None
            }
        };
        if let Some(backdrop) = parsed {
            config.appearance.backdrop = backdrop;
            applied.appearance = true;
        }
    }

    if let Some(rounded) = patch.rounded_corners {
        config.appearance.rounded_corners = rounded;
        applied.appearance = true;
    }

    if let Some(alpha) = patch.panel_alpha {
        // The window is driven from CSS, so the value only has to be in range;
        // the front end applies it as a custom property.
        if (0.0..=1.0).contains(&alpha) {
            config.appearance.panel_alpha = alpha;
            applied.appearance = true;
        } else {
            tracing::warn!(alpha, "ignoring out-of-range opacity");
        }
    }

    if let Some(limit) = patch.max_results {
        if limit >= 1 {
            config.max_results = limit;
            applied.limit = true;
        } else {
            tracing::warn!(limit, "ignoring a zero result limit");
        }
    }

    if let Some(hide) = patch.hide_on_focus_loss {
        config.panel.hide_on_focus_loss = hide;
    }

    if let Some(hotkey) = &patch.hotkey {
        if hotkey.trim() != config.hotkey {
            config.hotkey = hotkey.trim().to_string();
            applied.hotkey = true;
        }
    }

    applied
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> RuntoyConfig {
        RuntoyConfig::default()
    }

    #[test]
    fn an_empty_patch_changes_nothing() {
        let mut c = config();
        let before = c.clone();
        let applied = apply(&mut c, &ConfigPatch::default());
        assert_eq!(c, before);
        assert_eq!(applied, Applied::default());
    }

    #[test]
    fn theme_and_backdrop_are_applied() {
        let mut c = config();
        let applied = apply(
            &mut c,
            &ConfigPatch {
                theme: Some("light".to_string()),
                backdrop: Some("acrylic".to_string()),
                ..ConfigPatch::default()
            },
        );
        assert_eq!(c.theme, "light");
        assert!(applied.appearance);
    }

    #[test]
    fn unknown_names_are_ignored_not_fatal() {
        let mut c = config();
        let before_theme = c.theme.clone();
        apply(
            &mut c,
            &ConfigPatch {
                theme: Some("chartreuse".to_string()),
                backdrop: Some("hologram".to_string()),
                ..ConfigPatch::default()
            },
        );
        assert_eq!(c.theme, before_theme);
    }

    #[test]
    fn out_of_range_opacity_is_rejected() {
        let mut c = config();
        let before = c.appearance.panel_alpha;
        apply(
            &mut c,
            &ConfigPatch {
                panel_alpha: Some(4.2),
                ..ConfigPatch::default()
            },
        );
        assert_eq!(c.appearance.panel_alpha, before);
    }

    #[test]
    fn a_zero_limit_is_rejected() {
        let mut c = config();
        let before = c.max_results;
        apply(
            &mut c,
            &ConfigPatch {
                max_results: Some(0),
                ..ConfigPatch::default()
            },
        );
        assert_eq!(c.max_results, before);
    }

    #[test]
    fn a_hotkey_change_is_reported_for_the_restart_notice() {
        let mut c = config();
        let applied = apply(
            &mut c,
            &ConfigPatch {
                hotkey: Some("Ctrl+Shift+K".to_string()),
                ..ConfigPatch::default()
            },
        );
        assert!(applied.hotkey);
        assert_eq!(c.hotkey, "Ctrl+Shift+K");
    }
}
