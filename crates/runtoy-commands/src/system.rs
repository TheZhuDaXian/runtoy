//! System commands exposed to the palette.
//!
//! Safety rule for this module: anything that can lose the user's work or
//! shut the machine down MUST come back as `Action::Internal("system:...")`
//! so the shell layer can ask for confirmation first. This module never returns
//! a `Spawn` that would run such a command immediately, and the tests only
//! inspect the produced `Action`, they never execute anything.

use runtoy_types::{Action, Icon, Item, Provider, Query};

/// A system command the palette can offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SystemCommand {
    /// Stable id, also used as the `Internal` key for dangerous ones.
    pub id: &'static str,
    /// Name shown in the result list.
    pub title: &'static str,
    /// Extra words that should also match this command.
    pub keywords: &'static [&'static str],
    /// Segoe Fluent Icons glyph.
    pub glyph: &'static str,
    /// What running it does.
    pub action: SystemAction,
}

/// How a system command is dispatched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemAction {
    /// Safe to run directly through a program.
    Program {
        /// Executable path.
        program: &'static str,
        /// Arguments.
        args: &'static [&'static str],
    },
    /// Handled by the shell, possibly with a confirmation prompt.
    Internal(&'static str),
}

/// Every command Runtoy knows about.
pub fn commands() -> Vec<SystemCommand> {
    vec![
        SystemCommand {
            id: "lock",
            title: "Lock screen",
            keywords: &["lock", "锁屏"],
            glyph: "\u{E72E}",
            action: SystemAction::Program {
                program: "rundll32.exe",
                args: &["user32.dll,LockWorkStation"],
            },
        },
        SystemCommand {
            id: "taskmgr",
            title: "Task Manager",
            keywords: &["task", "任务管理器"],
            glyph: "\u{E9D9}",
            action: SystemAction::Program {
                program: "taskmgr.exe",
                args: &[],
            },
        },
        SystemCommand {
            id: "regedit",
            title: "Registry Editor",
            keywords: &["reg", "注册表"],
            glyph: "\u{E74C}",
            action: SystemAction::Program {
                program: "regedit.exe",
                args: &[],
            },
        },
        SystemCommand {
            id: "control",
            title: "Control Panel",
            keywords: &["control", "控制面板"],
            glyph: "\u{E713}",
            action: SystemAction::Program {
                program: "control.exe",
                args: &[],
            },
        },
        SystemCommand {
            id: "devmgmt",
            title: "Device Manager",
            keywords: &["device", "设备管理器"],
            glyph: "\u{E90F}",
            action: SystemAction::Program {
                program: "devmgmt.msc",
                args: &[],
            },
        },
        SystemCommand {
            id: "settings",
            title: "Windows Settings",
            keywords: &["settings", "设置"],
            glyph: "\u{E713}",
            action: SystemAction::Internal("system:settings"),
        },
        SystemCommand {
            id: "showdesktop",
            title: "Show desktop",
            keywords: &["desktop", "显示桌面"],
            glyph: "\u{E7C4}",
            action: SystemAction::Internal("system:show-desktop"),
        },
        SystemCommand {
            id: "recyclebin",
            title: "Empty Recycle Bin",
            keywords: &["recycle", "回收站"],
            glyph: "\u{E74D}",
            action: SystemAction::Internal("system:empty-recycle-bin"),
        },
        SystemCommand {
            id: "sleep",
            title: "Sleep",
            keywords: &["sleep", "睡眠"],
            glyph: "\u{E708}",
            action: SystemAction::Internal("system:sleep"),
        },
        SystemCommand {
            id: "restart",
            title: "Restart computer",
            keywords: &["restart", "reboot", "重启"],
            glyph: "\u{E777}",
            action: SystemAction::Internal("system:restart"),
        },
        SystemCommand {
            id: "shutdown",
            title: "Shut down computer",
            keywords: &["shutdown", "poweroff", "关机"],
            glyph: "\u{E7E8}",
            action: SystemAction::Internal("system:shutdown"),
        },
    ]
}

impl SystemAction {
    /// Convert into the shell-facing `Action`.
    pub fn to_action(&self) -> Action {
        match self {
            SystemAction::Program { program, args } => Action::Spawn {
                program: std::path::PathBuf::from(program),
                args: args.iter().map(|s| (*s).to_string()).collect(),
            },
            SystemAction::Internal(key) => Action::Internal((*key).to_string()),
        }
    }
}

/// Provider exposing the system commands.
pub struct SystemProvider {
    commands: Vec<SystemCommand>,
}

impl SystemProvider {
    /// Build a provider over the built-in command list.
    pub fn new() -> Self {
        Self {
            commands: commands(),
        }
    }

    /// The commands this provider offers.
    pub fn commands(&self) -> &[SystemCommand] {
        &self.commands
    }

    fn to_item(&self, cmd: &SystemCommand, score: i32) -> Item {
        Item {
            id: format!("system:{}", cmd.id),
            title: cmd.title.to_string(),
            subtitle: format!("system command · {}", cmd.id),
            icon: Icon::Glyph(cmd.glyph.to_string()),
            source: self.id().to_string(),
            score,
            action: cmd.action.to_action(),
        }
    }
}

impl Default for SystemProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl Provider for SystemProvider {
    fn id(&self) -> &str {
        "system"
    }

    fn name(&self) -> &str {
        "System Commands"
    }

    fn search(&self, query: &Query, limit: usize) -> Vec<Item> {
        let mut scored: Vec<(i32, &SystemCommand)> = Vec::new();
        for cmd in &self.commands {
            let mut best = runtoy_types::score::field(cmd.title, &query.tokens);
            if best == 0 {
                best = runtoy_types::score::field(cmd.id, &query.tokens);
            }
            if best == 0 {
                for kw in cmd.keywords {
                    let s = runtoy_types::score::field(kw, &query.tokens);
                    if s > best {
                        best = s;
                    }
                }
            }
            if best > 0 {
                scored.push((best, cmd));
            }
        }
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.title.cmp(b.1.title)));
        scored
            .into_iter()
            .take(limit)
            .map(|(s, c)| self.to_item(c, s))
            .collect()
    }

    fn defaults(&self, limit: usize) -> Vec<Item> {
        self.commands
            .iter()
            .take(limit)
            .map(|c| self.to_item(c, 1))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn provider() -> SystemProvider {
        SystemProvider::new()
    }

    #[test]
    fn dangerous_commands_are_internal_not_spawn() {
        let p = provider();
        for id in ["shutdown", "restart", "sleep", "recyclebin"] {
            let cmd = match p.commands().iter().find(|c| c.id == id) {
                Some(c) => c,
                None => panic!("missing command {}", id),
            };
            match cmd.action.to_action() {
                Action::Internal(key) => assert!(key.starts_with("system:")),
                other => panic!("{} must be Internal, got {:?}", id, other),
            }
        }
    }

    #[test]
    fn lock_screen_is_a_spawn_of_rundll32() {
        let p = provider();
        let cmd = match p.commands().iter().find(|c| c.id == "lock") {
            Some(c) => c,
            None => panic!("missing lock"),
        };
        match cmd.action.to_action() {
            Action::Spawn { program, args } => {
                assert!(program.to_string_lossy().contains("rundll32"));
                assert_eq!(args.len(), 1);
                assert!(args[0].contains("LockWorkStation"));
            }
            other => panic!("expected Spawn, got {:?}", other),
        }
    }

    #[test]
    fn search_finds_task_manager_by_title() {
        let p = provider();
        let items = p.search(&Query::parse("task manager"), 8);
        assert!(items.iter().any(|i| i.id == "system:taskmgr"));
    }

    #[test]
    fn search_matches_chinese_keyword() {
        let p = provider();
        let items = p.search(&Query::parse("关机"), 8);
        assert!(items.iter().any(|i| i.id == "system:shutdown"));
    }

    #[test]
    fn defaults_are_limited() {
        let p = provider();
        assert_eq!(p.defaults(3).len(), 3);
    }

    #[test]
    fn every_item_has_a_glyph_icon() {
        let p = provider();
        for item in p.defaults(100) {
            match item.icon {
                Icon::Glyph(ref g) => assert!(!g.is_empty()),
                ref other => panic!("expected Glyph, got {:?}", other),
            }
        }
    }
}
