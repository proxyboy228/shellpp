//! A workspace can wait behind several login prompts. Compare the effective
//! destination and scripts against the preview at launch, even if a core
//! change notification has not reached the UI yet. No credentials, host
//! names or script bodies are retained by the queue.
use std::collections::HashMap;
use std::hash::{BuildHasher, Hash, Hasher, RandomState};
use std::rc::Rc;

use shellpp_core::service::{
    dto::{RecordRef, SessionTarget},
    host_api::SessionConfig,
    last_session::{SavedTab, SavedWindow},
};
use uuid::Uuid;

use crate::{sessions::OpenRequest, state::AppState};

pub(crate) struct ReviewedWorkspace {
    pub(crate) window: SavedWindow,
    pub(crate) review: Rc<Review>,
}

#[derive(Clone)]
pub(crate) struct Review {
    key: RandomState,
    hosts: HashMap<(Uuid, Uuid), u64>,
}

fn id(link: RecordRef) -> (Uuid, Uuid) {
    (link.vault_id, link.record_id)
}

impl Review {
    pub(crate) fn capture(tabs: &[SavedTab], state: &AppState) -> Rc<Self> {
        let key = RandomState::new();
        let hosts = shellpp_core::model::workspace::host_links(tabs)
            .into_iter()
            .filter_map(|host| {
                let target = SessionTarget::Host {
                    vault_id: host.vault_id,
                    record_id: host.record_id,
                };
                let config = state.core()?.session_config(&target).ok()?;
                Some((id(host), signature(&config, &key)))
            })
            .collect();
        Rc::new(Self { key, hosts })
    }

    pub(super) fn current(&self, request: &OpenRequest, state: &AppState) -> bool {
        let target = match request {
            OpenRequest::Ssh(target) => target.clone(),
            OpenRequest::Tmux { host, .. } => SessionTarget::Host {
                vault_id: host.vault_id,
                record_id: host.record_id,
            },
            OpenRequest::Telnet {
                vault_id,
                record_id,
            } => SessionTarget::Host {
                vault_id: *vault_id,
                record_id: *record_id,
            },
            OpenRequest::Local { .. } => return state.is_unlocked(),
            _ => return false,
        };
        state.is_unlocked()
            && state
                .core()
                .and_then(|core| core.session_config(&target).ok())
                .is_some_and(|config| self.accepts(&config))
    }

    pub(super) fn accepts(&self, config: &SessionConfig) -> bool {
        config
            .host
            .and_then(|link| self.hosts.get(&id(link)))
            .is_some_and(|expected| *expected == signature(config, &self.key))
    }
}

fn signature(config: &SessionConfig, key: &RandomState) -> u64 {
    let mut hash = key.build_hasher();
    config.jump_hosts.len().hash(&mut hash);
    for endpoint in config.jump_hosts.iter().chain([config]) {
        endpoint.host.map(id).hash(&mut hash);
        endpoint.address.hash(&mut hash);
        endpoint.port.hash(&mut hash);
        endpoint.telnet_port.hash(&mut hash);
        endpoint.username.hash(&mut hash);
        endpoint.key.as_ref().map(|key| id(key.key)).hash(&mut hash);
        endpoint.password.is_some().hash(&mut hash);
        endpoint.allow_legacy_algorithms.hash(&mut hash);
    }
    config.route_problem.is_some().hash(&mut hash);
    config
        .proxy
        .as_ref()
        .map(|proxy| {
            (
                std::mem::discriminant(&proxy.kind),
                &proxy.address,
                proxy.port,
                &proxy.username,
            )
        })
        .hash(&mut hash);
    config.agent_forwarding.hash(&mut hash);
    config.agent_forward_system.hash(&mut hash);
    config.agent_confirm.hash(&mut hash);
    config.os_detection_script.hash(&mut hash);
    config
        .startup_snippet
        .as_ref()
        .map(|snippet| &snippet.script)
        .hash(&mut hash);
    hash.finish()
}
