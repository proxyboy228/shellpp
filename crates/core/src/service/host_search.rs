//! Host search shared by the desktop and phone. Activity is supplied by the
//! caller, never inferred from an unfinished connection log.
use super::host_items::{GroupItem, HostItem};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, SystemTime};
use uuid::Uuid;

fn same_tag(tag: &str, folded: &str) -> bool {
    if tag.is_ascii() {
        tag.eq_ignore_ascii_case(folded)
    } else {
        tag == folded || tag.to_lowercase() == folded
    }
}

fn contains_folded(field: &str, folded: &str) -> bool {
    if field.contains(folded) {
        return true;
    }
    if field.is_ascii() && !field.as_bytes().iter().any(u8::is_ascii_uppercase) {
        return false;
    }
    field.to_lowercase().contains(folded)
}

/// Filter the redacted records of a single vault, keeping the service order.
pub fn matching_records(
    views: Vec<super::dto::RecordView>,
    text: &str,
    tags: &[String],
    activity: &HostActivity,
) -> Vec<super::dto::RecordView> {
    let (hosts, groups) = super::host_items::split_views(&views);
    let tags: Vec<_> = tags.iter().map(|t| t.to_lowercase()).collect();
    let (g, h) = matching_indices(&hosts, &groups, None, text, &tags, activity);
    let selected: HashSet<_> = g
        .into_iter()
        .map(|i| groups[i].record_id)
        .chain(h.into_iter().map(|i| hosts[i].record_id))
        .collect();
    views
        .into_iter()
        .filter(|v| selected.contains(&v.record_id()))
        .collect()
}

/// Selected tags are normalized once by the caller.
pub fn matches_tags(host: &HostItem, tags: &[String]) -> bool {
    tags.iter()
        .all(|wanted| host.tags.iter().any(|tag| same_tag(tag, wanted)))
}

/// Return indices into the supplied groups and hosts in their original order.
/// The caller controls sorting and must supply a single vault.
pub fn matching_indices(
    hosts: &[HostItem],
    groups: &[GroupItem],
    location: Option<Uuid>,
    text: &str,
    tags: &[String],
    activity: &HostActivity,
) -> (Vec<usize>, Vec<usize>) {
    let query = text.to_lowercase();
    let terms = compile(&query, groups);
    let mut index = QueryIndex::default();
    if query.contains("duplicate") || query.contains("unconfigured") {
        index.groups = groups.iter().map(|g| (g.record_id, &g.data)).collect();
    }
    if query.contains("duplicate") {
        index.duplicates = duplicate_buckets(hosts, &index)
            .into_iter()
            .flatten()
            .map(|ix| hosts[ix].record_id)
            .collect();
    }
    let only_groups = query.trim() == "is:group" && tags.is_empty();
    let show_groups = !structured(&query) && tags.is_empty() && !query.trim().is_empty();
    let in_subtree = |path: &[Uuid]| location.is_none_or(|location| path.contains(&location));
    (
        (0..groups.len())
            .filter(|&ix| {
                let group = &groups[ix];
                Some(group.record_id) != location
                    && in_subtree(&group.path)
                    && (only_groups
                        || (show_groups && group.name.to_lowercase().contains(query.trim())))
            })
            .collect(),
        (0..hosts.len())
            .filter(|&ix| {
                in_subtree(&hosts[ix].path)
                    && accepts(&hosts[ix], &terms, activity, &index)
                    && matches_tags(&hosts[ix], tags)
            })
            .collect(),
    )
}

/// Case-insensitive match of the search text against the label, address,
/// username and tags of a host (UI 2.1). An empty query matches everything.
pub fn text_matches_host(host: &HostItem, query: &str) -> bool {
    matches_terms(host, query, &[])
}

pub fn matches_terms(host: &HostItem, query: &str, groups: &[GroupItem]) -> bool {
    let query = query.to_lowercase();
    let terms = compile(&query, groups);
    accepts(
        host,
        &terms,
        &HostActivity::default(),
        &QueryIndex::default(),
    )
}

/// Session and log data belong to the owning window. Never infer a live
/// session from an unfinished log entry (there may have been a crash).
#[derive(Default, Debug)]
pub struct HostActivity {
    pub live: HashMap<Uuid, usize>,
    pub last: HashMap<Uuid, SystemTime>,
}

#[derive(Default)]
struct QueryIndex<'a> {
    groups: HashMap<Uuid, &'a Value>,
    duplicates: HashSet<Uuid>,
}

fn ssh_fields<'a>(
    host: &'a HostItem,
    index: &'a QueryIndex<'a>,
) -> impl Iterator<Item = &'a Value> {
    std::iter::once(&host.data)
        .chain(
            host.path
                .iter()
                .rev()
                .filter_map(|id| index.groups.get(id).copied()),
        )
        .filter_map(|data| data.get("ssh"))
}

fn linked<'a>(host: &'a HostItem, index: &'a QueryIndex<'a>, key: &str) -> Option<&'a str> {
    ssh_fields(host, index).find_map(|ssh| ssh.get(key)?.as_str())
}

fn has_credential(host: &HostItem, index: &QueryIndex<'_>) -> bool {
    host.secrets_set.iter().any(|key| key == "ssh.password")
        || [
            "identity_id",
            "key_id",
            "certificate_key_id",
            "fido2_key_id",
        ]
        .iter()
        .any(|key| linked(host, index, key).is_some())
}

/// One bucket per endpoint and authentication binding. Never construct
/// all n*(n-1)/2 pairs for a vault imported more than once.
pub fn duplicate_groups(hosts: &[HostItem], groups: &[GroupItem]) -> Vec<Vec<usize>> {
    let index = QueryIndex {
        groups: groups.iter().map(|g| (g.record_id, &g.data)).collect(),
        ..Default::default()
    };
    duplicate_buckets(hosts, &index)
}

fn duplicate_buckets(hosts: &[HostItem], index: &QueryIndex<'_>) -> Vec<Vec<usize>> {
    let mut seen = HashMap::new();
    let mut result: Vec<Vec<usize>> = Vec::new();
    for (ix, host) in hosts.iter().enumerate() {
        let telnet = host.primary_telnet();
        let endpoint = host
            .address
            .trim()
            .trim_end_matches('.')
            .to_ascii_lowercase();
        let port = host.primary_port();
        let user = host.primary_username();
        let credentials = [
            "identity_id",
            "key_id",
            "certificate_key_id",
            "fido2_key_id",
        ]
        .map(|key| {
            if telnet {
                None
            } else {
                linked(host, index, key)
            }
        });
        let key = (host.vault_id, endpoint, telnet, port, user, credentials);
        let (first, bucket) = seen.entry(key).or_insert((ix, None));
        if ix != *first {
            let at = *bucket.get_or_insert_with(|| {
                result.push(vec![*first]);
                result.len() - 1
            });
            result[at].push(ix);
        }
    }
    result
}

enum Term<'a> {
    Group(HashSet<Uuid>),
    Port(Option<u16>),
    Text(&'a str, &'a str),
    Since(Option<SystemTime>),
    Before(Option<SystemTime>),
    Recent(SystemTime),
    New(SystemTime),
}

struct Clause<'a> {
    exclude: bool,
    any: Vec<Term<'a>>,
}

pub fn structured(text: &str) -> bool {
    let ssh = text
        .split_whitespace()
        .next()
        .is_some_and(|word| word.eq_ignore_ascii_case("ssh"));
    text.split_whitespace().any(|term| {
        let raw = term.strip_prefix('-').unwrap_or(term);
        let ssh_option = ssh && (term.starts_with("-p") || term.starts_with("-l"));
        (term != raw && !ssh_option)
            || raw.split_once(':').is_some_and(|(key, _)| {
                matches!(
                    key.to_ascii_lowercase().as_str(),
                    "tag"
                        | "port"
                        | "group"
                        | "user"
                        | "note"
                        | "os"
                        | "is"
                        | "since"
                        | "before"
                        | "protocol"
                        | "address"
                )
            })
    })
}

fn compile<'a>(query: &'a str, groups: &[GroupItem]) -> Vec<Clause<'a>> {
    query
        .split_whitespace()
        .map(|term| {
            let raw = term.strip_prefix('-').unwrap_or(term);
            let (key, value) = match raw.split_once(':') {
                Some((key, value)) if structured(raw) => (key, value),
                _ => ("", raw),
            };
            let date = |v: &str| {
                if v.len() != 10 {
                    return None;
                }
                let date =
                    time::Date::parse(v, time::macros::format_description!("[year]-[month]-[day]"))
                        .ok()?;
                Some(date.midnight().assume_utc().into())
            };
            let age = |days: u64| {
                SystemTime::now()
                    .checked_sub(Duration::from_secs(days * 86400))
                    .unwrap_or(SystemTime::UNIX_EPOCH)
            };
            let any = if key.is_empty() {
                vec![Term::Text("", raw)]
            } else {
                value
                    .split(',')
                    .filter(|v| !v.is_empty())
                    .map(|v| match key {
                        "port" => Term::Port(v.parse().ok()),
                        "group" => Term::Group(
                            groups
                                .iter()
                                .filter(|g| g.name.to_lowercase().contains(v))
                                .map(|g| g.record_id)
                                .collect(),
                        ),
                        "since" => Term::Since(date(v)),
                        "before" => Term::Before(date(v)),
                        "is" if v == "new" => Term::New(age(7)),
                        "is" if v == "recent" => Term::Recent(age(30)),
                        _ => Term::Text(key, v),
                    })
                    .collect()
            };
            Clause {
                exclude: term != raw,
                any,
            }
        })
        .collect()
}

fn accepts(
    host: &HostItem,
    clauses: &[Clause<'_>],
    activity: &HostActivity,
    index: &QueryIndex<'_>,
) -> bool {
    clauses.iter().all(|clause| {
        !clause.any.is_empty()
            && clause.exclude
                != clause.any.iter().any(|term| {
                    let (key, value) = match term {
                        Term::Group(ids) => return host.path.iter().any(|id| ids.contains(id)),
                        Term::Port(port) => return *port == Some(host.primary_port()),
                        Term::Since(Some(time)) | Term::Recent(time) => {
                            return activity
                                .last
                                .get(&host.record_id)
                                .is_some_and(|last| last >= time);
                        }
                        Term::Before(Some(time)) => {
                            return activity
                                .last
                                .get(&host.record_id)
                                .is_some_and(|last| last < time);
                        }
                        Term::Before(None) | Term::Since(None) => return false,
                        Term::New(time) => {
                            return time::OffsetDateTime::parse(
                                &host.created_at,
                                &time::format_description::well_known::Rfc3339,
                            )
                            .ok()
                            .map(SystemTime::from)
                            .is_some_and(|created| created >= *time);
                        }
                        Term::Text(k, v) => (*k, *v),
                    };
                    let contains =
                        |field: &str| !value.is_empty() && (contains_folded(field, value));
                    match key {
                        "user" => host.primary_username().is_some_and(contains),
                        "address" => contains(&host.address),
                        "protocol" => {
                            value
                                == if host.primary_telnet() {
                                    "telnet"
                                } else {
                                    "ssh"
                                }
                        }
                        "is" => match value {
                            "all" => true,
                            "favorite" => {
                                host.tags.iter().any(|t| t.eq_ignore_ascii_case("Favorite"))
                            }
                            "ungrouped" => host.group_id.is_none(),
                            "connected" => {
                                activity.live.get(&host.record_id).is_some_and(|n| *n > 0)
                            }
                            "duplicate" => index.duplicates.contains(&host.record_id),
                            "unconfigured" => {
                                !host.primary_telnet() && !has_credential(host, index)
                            }
                            _ => false,
                        },
                        "tag" => host.tags.iter().any(|tag| same_tag(tag, value)),
                        "os" => {
                            host.os_family.as_deref().is_some_and(contains)
                                || host
                                    .data
                                    .pointer("/os/distro")
                                    .and_then(Value::as_str)
                                    .is_some_and(contains)
                        }
                        "note" => host
                            .data
                            .get("notes")
                            .and_then(serde_json::Value::as_str)
                            .is_some_and(contains),
                        _ => [
                            host.label.as_deref(),
                            Some(&host.address),
                            host.primary_username(),
                        ]
                        .into_iter()
                        .flatten()
                        .chain(host.tags.iter().map(String::as_str))
                        .any(contains),
                    }
                })
    })
}
