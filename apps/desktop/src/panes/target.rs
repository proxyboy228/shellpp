//! What a pane connects to ([`PaneTarget`]): the target of its session, used
//! to open a pane (the compact picker, Duplicate, Restore) and saved in the
//! Restore snapshot (lead decision L5: host record ids, quick-connect
//! `user@host:port`, local shell ids; never secrets or terminal content).
//!
//! On disk a target is the `session` object of docs/data-model.md, section
//! 12: `{"kind": "ssh", "host": {"vault_id", "record_id"}}` for a saved
//! host, `{"kind": "tmux", "host": host_link, "name": string}` for a
//! named attachment, `{"kind": "ssh", "address", "port"?, "username"?}` for a quick
//! connect and `{"kind": "local", "shell"?}` for a local terminal (no
//! `shell`: the default shell of the device that restores it). A serial
//! port is never saved (port names belong to one device, D88): snapshots
//! leave it out, and `{"kind": "serial"}` does not read back.

use gpui::SharedString;
use serde::{Deserialize, Serialize};
use shellpp_core::service::{
    dto::{RecordRef, SessionTarget},
    last_session::{SavedSession, TmuxName},
};
use shellpp_ssh::TmuxSession;
use shellpp_term_local::serial::SerialConfig;
use uuid::Uuid;

use crate::hosts::QuickTarget;
use crate::session_ui::TabInfo;
use crate::sessions::OpenRequest;
use crate::shell::{SessionKind, SessionRequest, display_address};
use crate::state::AppState;

/// The target of a pane's session.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(try_from = "SavedSession")]
pub enum PaneTarget {
    /// A saved host.
    Host {
        vault_id: Uuid,
        record_id: Uuid,
    },
    /// Only an explicit user command may start a new tmux session.
    Tmux {
        host: RecordRef,
        session: TmuxSession,
    },
    /// A quick connect without a saved host (UI 2.1).
    Quick(QuickTarget),
    /// A local terminal; `None` = the default shell (`terminal.local_shell`
    /// or the detected default, UI 12.4).
    Local {
        shell_id: Option<String>,
    },
    LocalIn(crate::sessions::LocalDirectory),
    /// Telnet to a saved host's Telnet block (D87).
    Telnet {
        vault_id: Uuid,
        record_id: Uuid,
    },
    /// A serial port with its settings (D88).
    Serial(SerialConfig),
}

impl PaneTarget {
    /// The target of an open request (what a session pane was opened with).
    pub fn from_open(request: &OpenRequest) -> Self {
        match request {
            OpenRequest::Tmux { host, session } => PaneTarget::Tmux {
                host: *host,
                session: session.clone().reattach(),
            },
            OpenRequest::Ssh(SessionTarget::Host {
                vault_id,
                record_id,
            }) => PaneTarget::Host {
                vault_id: *vault_id,
                record_id: *record_id,
            },
            OpenRequest::Ssh(SessionTarget::Quick {
                address,
                port,
                username,
            }) => PaneTarget::Quick(QuickTarget {
                username: username.clone(),
                host: address.clone(),
                port: *port,
            }),
            OpenRequest::LocalIn(_) => PaneTarget::Local { shell_id: None },
            OpenRequest::Local { shell_id } => PaneTarget::Local {
                shell_id: shell_id.clone(),
            },
            OpenRequest::Telnet {
                vault_id,
                record_id,
            } => PaneTarget::Telnet {
                vault_id: *vault_id,
                record_id: *record_id,
            },
            OpenRequest::Serial(config) => PaneTarget::Serial(config.clone()),
        }
    }

    /// The target of a session tab request (SSH to a saved host or a quick
    /// connect, a local terminal); `None` for non-terminal pages, serial
    /// (which needs a port configuration) and SSH without a target.
    pub fn from_request(request: &SessionRequest, state: &AppState) -> Option<Self> {
        match request.kind() {
            SessionKind::Ssh => {
                if let Some(record_id) = request.host_id() {
                    let vault_id = Self::vault_of(state, record_id)?;
                    return Some(PaneTarget::Host {
                        vault_id,
                        record_id,
                    });
                }
                request.quick_target().cloned().map(PaneTarget::Quick)
            }
            SessionKind::Local => Some(PaneTarget::Local { shell_id: None }),
            SessionKind::Telnet => Self::telnet(state, request.host_id()?),
            SessionKind::Sftp | SessionKind::Rdp | SessionKind::Serial | SessionKind::NewTab => {
                None
            }
        }
    }

    /// A saved host by its primary protocol: Telnet when its
    /// `primary_protocol` is Telnet and it has a Telnet block (D87), else
    /// SSH. `None` without a vault for a host that is not known here.
    pub fn primary(state: &AppState, record_id: Uuid) -> Option<Self> {
        if state
            .host(record_id)
            .is_some_and(|host| host.primary_telnet())
        {
            return Self::telnet(state, record_id);
        }
        let vault_id = Self::vault_of(state, record_id)?;
        Some(PaneTarget::Host {
            vault_id,
            record_id,
        })
    }

    /// Telnet to a saved host.
    pub fn telnet(state: &AppState, record_id: Uuid) -> Option<Self> {
        let vault_id = Self::vault_of(state, record_id)?;
        Some(PaneTarget::Telnet {
            vault_id,
            record_id,
        })
    }

    fn vault_of(state: &AppState, record_id: Uuid) -> Option<Uuid> {
        state
            .host(record_id)
            .map(|host| host.vault_id)
            .or_else(|| state.vault_id())
    }

    /// The saved host, if any.
    pub fn host_id(&self) -> Option<Uuid> {
        match self {
            PaneTarget::Tmux { host, .. } => Some(host.record_id),
            PaneTarget::Host { record_id, .. } | PaneTarget::Telnet { record_id, .. } => {
                Some(*record_id)
            }
            PaneTarget::Quick(_)
            | PaneTarget::Local { .. }
            | PaneTarget::LocalIn(_)
            | PaneTarget::Serial(_) => None,
        }
    }

    pub(crate) fn ssh_host(&self) -> Option<RecordRef> {
        match self {
            Self::Host {
                vault_id,
                record_id,
            } => Some(RecordRef {
                vault_id: *vault_id,
                record_id: *record_id,
            }),
            Self::Tmux { host, .. } => Some(*host),
            _ => None,
        }
    }

    /// Duplicate opens an independent shell. Only Restore reattaches.
    pub(crate) fn for_duplicate(self) -> Self {
        match self {
            Self::Tmux { host, .. } => Self::Host {
                vault_id: host.vault_id,
                record_id: host.record_id,
            },
            other => other,
        }
    }

    pub fn is_serial(&self) -> bool {
        matches!(self, PaneTarget::Serial(_))
    }

    pub fn is_local(&self) -> bool {
        matches!(self, PaneTarget::Local { .. } | PaneTarget::LocalIn(_))
    }

    /// The request that opens a session to this target.
    pub fn open_request(&self) -> OpenRequest {
        match self {
            PaneTarget::Tmux { host, session } => OpenRequest::Tmux {
                host: *host,
                session: session.clone(),
            },
            PaneTarget::Host {
                vault_id,
                record_id,
            } => OpenRequest::Ssh(SessionTarget::Host {
                vault_id: *vault_id,
                record_id: *record_id,
            }),
            PaneTarget::Quick(quick) => OpenRequest::Ssh(SessionTarget::Quick {
                address: quick.host.clone(),
                port: quick.port,
                username: quick.username.clone(),
            }),
            PaneTarget::LocalIn(dir) => OpenRequest::LocalIn(dir.clone()),
            PaneTarget::Local { shell_id } => OpenRequest::Local {
                shell_id: shell_id.clone(),
            },
            PaneTarget::Telnet {
                vault_id,
                record_id,
            } => OpenRequest::Telnet {
                vault_id: *vault_id,
                record_id: *record_id,
            },
            PaneTarget::Serial(config) => OpenRequest::Serial(config.clone()),
        }
    }

    /// What the pane shows before the session layer knows more (title,
    /// address, OS icon) and what it opens. A saved host that is gone
    /// still opens: the session layer reports it (UI 4.8).
    pub fn session(&self, state: &AppState) -> (TabInfo, OpenRequest) {
        use crate::session_ui::bridge::initial_icon;
        let info = match self {
            PaneTarget::Host { record_id, .. }
            | PaneTarget::Tmux {
                host: RecordRef { record_id, .. },
                ..
            } => match state.host(*record_id) {
                Some(host) => TabInfo::remote(
                    match self {
                        Self::Tmux { session, .. } => {
                            format!("{} · tmux {}", host.title(), session.name())
                        }
                        _ => host.title().to_owned(),
                    },
                    display_address(host.username.as_deref(), &host.address, host.port),
                    initial_icon(host.os_family.as_deref(), false),
                ),
                None => TabInfo::remote(
                    SharedString::from(SessionKind::Ssh.default_title()),
                    "",
                    initial_icon(None, false),
                ),
            },
            PaneTarget::Quick(quick) => TabInfo::remote(
                quick.title(),
                display_address(quick.username.as_deref(), &quick.host, quick.port),
                initial_icon(None, false),
            ),
            PaneTarget::Local { .. } | PaneTarget::LocalIn(_) => TabInfo::local(
                SessionKind::Local.default_title(),
                SessionKind::Local.default_icon(),
            ),
            PaneTarget::Telnet { record_id, .. } => match state.host(*record_id) {
                Some(host) => TabInfo::remote(
                    host.title().to_owned(),
                    host.address.clone(),
                    initial_icon(host.os_family.as_deref(), false),
                ),
                None => TabInfo::remote(
                    SharedString::from(SessionKind::Telnet.default_title()),
                    "",
                    initial_icon(None, false),
                ),
            },
            PaneTarget::Serial(config) => {
                TabInfo::local(config.port.clone(), SessionKind::Serial.default_icon())
            }
        };
        (info, self.open_request())
    }
}

impl std::fmt::Display for PaneTarget {
    /// Only the kind: targets name hosts and users, which never go to logs.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            PaneTarget::Host { .. } => "host",
            PaneTarget::Tmux { .. } => "tmux",
            PaneTarget::Quick(_) => "quick connect",
            PaneTarget::Local { .. } | PaneTarget::LocalIn(_) => "local terminal",
            PaneTarget::Telnet { .. } => "telnet",
            PaneTarget::Serial(_) => "serial",
        })
    }
}

// Share the core's strict session format with named workspaces and last_session.
// A creation policy never goes on disk, even for a newly opened tmux tab.
impl Serialize for PaneTarget {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let saved = match self {
            Self::Host {
                vault_id,
                record_id,
            } => SavedSession::Host(RecordRef {
                vault_id: *vault_id,
                record_id: *record_id,
            }),
            Self::Tmux { host, session } => SavedSession::Tmux {
                host: *host,
                name: TmuxName::new(session.name().to_owned())
                    .ok_or_else(|| serde::ser::Error::custom("invalid tmux name"))?,
            },
            Self::Quick(quick) => SavedSession::Quick {
                address: quick.host.clone(),
                port: quick.port,
                username: quick.username.clone(),
            },
            Self::LocalIn(_) => SavedSession::Local { shell: None },
            Self::Local { shell_id } => SavedSession::Local {
                shell: shell_id.clone(),
            },
            Self::Telnet {
                vault_id,
                record_id,
            } => SavedSession::Telnet(RecordRef {
                vault_id: *vault_id,
                record_id: *record_id,
            }),
            // Serial panes are excluded from snapshots.
            Self::Serial(_) => return serde_json::json!({"kind":"serial"}).serialize(serializer),
        };
        saved.serialize(serializer)
    }
}

impl TryFrom<SavedSession> for PaneTarget {
    type Error = &'static str;

    fn try_from(saved: SavedSession) -> Result<Self, Self::Error> {
        match saved {
            SavedSession::Host(host) => Ok(Self::Host {
                vault_id: host.vault_id,
                record_id: host.record_id,
            }),
            SavedSession::Tmux { host, name } => Ok(Self::Tmux {
                host,
                session: TmuxSession::new(name.as_str())
                    .ok_or("invalid tmux name")?
                    .reattach(),
            }),
            SavedSession::Quick {
                address,
                port,
                username,
            } if !address.is_empty() => Ok(Self::Quick(QuickTarget {
                host: address,
                port,
                username: username.filter(|s| !s.is_empty()),
            })),
            SavedSession::Quick { .. } => Err("an SSH session needs an address"),
            SavedSession::Local { shell } => Ok(Self::Local {
                shell_id: shell.filter(|s| !s.is_empty()),
            }),
            SavedSession::Telnet(host) => Ok(Self::Telnet {
                vault_id: host.vault_id,
                record_id: host.record_id,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn local_directory_is_ephemeral_and_redacted() {
        let target = PaneTarget::LocalIn(crate::sessions::LocalDirectory("private-folder".into()));
        let wire = serde_json::to_value(&target).unwrap();
        assert_eq!(wire, json!({"kind":"local"}));
        assert!(!format!("{target:?} {:?}", target.open_request()).contains("private-folder"));
    }

    #[test]
    fn targets_round_trip_on_disk() {
        let vault_id = Uuid::new_v4();
        let record_id = Uuid::new_v4();
        let cases = [
            (
                PaneTarget::Tmux {
                    host: RecordRef {
                        vault_id,
                        record_id,
                    },
                    session: TmuxSession::new("work-2").unwrap().reattach(),
                },
                json!({"kind":"tmux", "name":"work-2", "host":{"vault_id":vault_id,"record_id":record_id}}),
            ),
            (
                PaneTarget::Host {
                    vault_id,
                    record_id,
                },
                json!({"kind": "ssh", "host": {"vault_id": vault_id, "record_id": record_id}}),
            ),
            (
                PaneTarget::Quick(QuickTarget {
                    username: Some("tester".into()),
                    host: "192.0.2.7".into(),
                    port: Some(2222),
                }),
                json!({"kind": "ssh", "address": "192.0.2.7", "port": 2222, "username": "tester"}),
            ),
            (
                PaneTarget::Quick(QuickTarget {
                    username: None,
                    host: "2001:db8::1".into(),
                    port: None,
                }),
                json!({"kind": "ssh", "address": "2001:db8::1"}),
            ),
            (
                PaneTarget::Telnet {
                    vault_id,
                    record_id,
                },
                json!({"kind": "telnet", "host": {"vault_id": vault_id, "record_id": record_id}}),
            ),
            (
                PaneTarget::Local {
                    shell_id: Some("pwsh".into()),
                },
                json!({"kind": "local", "shell": "pwsh"}),
            ),
            (
                PaneTarget::Local { shell_id: None },
                json!({"kind": "local"}),
            ),
        ];
        for (target, wire) in cases {
            assert_eq!(serde_json::to_value(&target).unwrap(), wire);
            assert_eq!(serde_json::from_value::<PaneTarget>(wire).unwrap(), target);
            // The open request leads back to the same target.
            assert_eq!(PaneTarget::from_open(&target.open_request()), target);
        }
        for bad in [
            json!({"kind": "ssh"}),
            json!({"kind": "ssh", "address": ""}),
            json!({"kind": "ssh", "host": {"vault_id": vault_id, "record_id": record_id}, "address": "a"}),
            json!({"kind": "sftp", "address": "a"}),
            json!({"kind": "local", "address": "a"}),
            json!({"kind": "local", "password": "x"}),
        ] {
            assert!(serde_json::from_value::<PaneTarget>(bad).is_err());
        }
    }

    #[test]
    fn display_names_only_the_kind() {
        let quick = PaneTarget::Quick(QuickTarget {
            username: Some("tester".into()),
            host: "192.0.2.7".into(),
            port: None,
        });
        assert_eq!(quick.to_string(), "quick connect");
        assert!(!format!("{quick}").contains("192.0.2.7"));
    }
}
