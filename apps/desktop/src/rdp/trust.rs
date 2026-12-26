//! Device-local RDP trust. This encrypted preference is excluded from
//! sync, import and export. The UI thread serializes mutations across tabs.
use super::*;
use crate::sessions::DirectGateway;
use serde::{Deserialize, Serialize};
use shellpp_core::service::dto::RecordRef;

const KEY: &str = "rdp_certificates_v1";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Target {
    host: String,
    port: u16,
    gateway: Option<(RecordRef, String, u16)>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pin {
    target: Target,
    sha256: [u8; 32],
}

fn canonical(host: &str) -> String {
    host.parse::<std::net::IpAddr>()
        .map(|ip| ip.to_string())
        .unwrap_or_else(|_| host.to_ascii_lowercase())
}

impl Target {
    pub(super) fn new(host: &str, port: u16, gateway: Option<&DirectGateway>) -> Self {
        Self {
            host: canonical(host),
            port,
            gateway: gateway.map(|g| (g.id, canonical(&g.address), g.port)),
        }
    }

    fn read(&self, state: &AppState) -> Result<(Vec<Pin>, Option<usize>), Failure> {
        let pins = list(state)?;
        let mut matches = pins
            .iter()
            .enumerate()
            .filter(|(_, entry)| &entry.target == self);
        let found = matches.next().map(|(index, _)| index);
        if matches.next().is_some() {
            return Err(Failure::CertificateStore);
        }
        Ok((pins, found))
    }

    pub(super) fn lookup(&self, state: &AppState) -> Result<Option<[u8; 32]>, Failure> {
        let (pins, index) = self.read(state)?;
        Ok(index.map(|i| pins[i].sha256))
    }

    pub(super) fn recheck(
        &self,
        state: &AppState,
        expected: Option<[u8; 32]>,
    ) -> Result<(), Failure> {
        (self.lookup(state)? == expected)
            .then_some(())
            .ok_or(Failure::CertificatePinMismatch)
    }

    pub(super) fn confirm(
        &self,
        state: &AppState,
        sha256: [u8; 32],
        remember: bool,
    ) -> Result<(), Failure> {
        // A different tab may have confirmed this route while our dialog
        // was open. Neither button may override a different saved pin.
        let (mut pins, index) = self.read(state)?;
        if let Some(i) = index {
            return (pins[i].sha256 == sha256)
                .then_some(())
                .ok_or(Failure::CertificatePinMismatch);
        }
        if remember {
            pins.push(Pin {
                target: self.clone(),
                sha256,
            });
            save(state, pins)?;
        }
        Ok(())
    }

    pub(super) fn forget(&self, state: &AppState, expected: [u8; 32]) -> Result<(), Failure> {
        let (mut pins, index) = self.read(state)?;
        if let Some(i) = index {
            if pins[i].sha256 != expected {
                return Err(Failure::CertificatePinMismatch);
            }
            pins.remove(i);
            save(state, pins)?;
        }
        Ok(())
    }
}

pub(crate) fn list(state: &AppState) -> Result<Vec<Pin>, Failure> {
    if !state.is_unlocked() {
        return Err(Failure::Closed);
    }
    let value = state
        .core()
        .ok_or(Failure::Closed)?
        .device_preference(KEY)
        .map_err(|_| Failure::CertificateStore)?;
    match value {
        None => Ok(Vec::new()),
        Some(data) => serde_json::from_value(data).map_err(|_| Failure::CertificateStore),
    }
}

impl Pin {
    pub(crate) fn title(&self, state: &AppState) -> String {
        let server = endpoint(&self.target.host, self.target.port);
        match &self.target.gateway {
            None => server,
            Some((id, address, port)) => {
                let gateway = endpoint(address, *port);
                let label = state
                    .host(id.record_id)
                    .filter(|host| host.vault_id == id.vault_id)
                    .and_then(|host| host.label.clone())
                    .unwrap_or_default();
                format!("SSH · {label} {gateway} → {server}")
            }
        }
    }

    pub(crate) fn fingerprint(&self) -> String {
        fingerprint_lines(&shellpp_core::sync::fingerprint_text(&self.sha256))
    }

    pub(crate) fn forget(&self, state: &AppState) -> Result<(), Failure> {
        self.target.forget(state, self.sha256)
    }
}

fn save(state: &AppState, pins: Vec<Pin>) -> Result<(), Failure> {
    let value = if pins.is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::to_value(pins).map_err(|_| Failure::CertificateStore)?
    };
    state
        .core()
        .ok_or(Failure::Closed)?
        .save_device_preference(KEY, value)
        .map_err(|_| Failure::CertificateStore)
}
