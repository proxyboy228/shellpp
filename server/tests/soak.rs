//! Two client cores, a separate server container and a private PostgreSQL.
//! See server/README.md. Only the API has a port, on loopback.

mod support;

use std::io::Write;
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::json;
use shellpp_core::service::dto::RecordType;
use shellpp_core::service::{SignInInput, SignInOutcome};
use support::*;

struct Fixture {
    network: String,
    containers: Vec<String>,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for id in self.containers.iter().rev() {
            let _ = Command::new("docker").args(["rm", "-fv", id]).output();
        }
        let _ = Command::new("docker")
            .args(["network", "rm", &self.network])
            .output();
    }
}

fn docker(command: &mut Command) -> String {
    let result = command.output().expect("Docker CLI");
    // Arguments and output of a failed command may contain test secrets.
    assert!(
        result.status.success(),
        "Docker command failed: {}",
        result.status
    );
    String::from_utf8_lossy(&result.stdout).trim().to_owned()
}

impl Fixture {
    fn start() -> (Self, String) {
        let labels = ["--label", "shellpp-test=soak", "--label", run_label()];
        let network = format!("shellpp-soak-{}", random_hex(6));
        docker(
            Command::new("docker")
                .args(["network", "create"])
                .args(labels)
                .arg(&network),
        );
        let mut fixture = Self {
            network,
            containers: Vec::new(),
        };
        let run = || {
            let mut cmd = Command::new("docker");
            cmd.arg("run")
                .args(labels)
                .args(["--network", &fixture.network]);
            cmd
        };
        let password = random_hex(24);
        let db = docker(run().env("POSTGRES_PASSWORD", &password).args([
            "-d",
            "--network-alias",
            "db",
            "-e",
            "POSTGRES_PASSWORD",
            "postgres:17-alpine",
        ]));
        fixture.containers.push(db.clone());
        let until = Instant::now() + Duration::from_secs(90);
        while !Command::new("docker")
            .args([
                "exec",
                &db,
                "pg_isready",
                "-h",
                "127.0.0.1",
                "-U",
                "postgres",
            ])
            .output()
            .unwrap()
            .status
            .success()
        {
            assert!(Instant::now() < until, "PostgreSQL readiness");
            std::thread::sleep(Duration::from_millis(500));
        }
        let api = || {
            let mut cmd = run();
            cmd.env(
                "SHELLPP_DATABASE_URL",
                format!("postgres://postgres:{password}@db/postgres"),
            )
            .args(["-e", "SHELLPP_DATABASE_URL"]);
            cmd
        };
        let image =
            std::env::var("SHELLPP_SOAK_IMAGE").unwrap_or_else(|_| "shellpp-server:test".into());
        docker(api().args(["--rm", &image, "migrate"]));
        let secret = data_encoding::BASE64.encode(&shellpp_server::secrets::random_bytes::<48>());
        let server = docker(api().env("SHELLPP_SERVER_SECRET", secret).args([
            "-d",
            "-p",
            "127.0.0.1::8080",
            "-e",
            "SHELLPP_SERVER_SECRET",
            "-e",
            "SHELLPP_PUBLIC_URL=http://127.0.0.1",
            "-e",
            "SHELLPP_REGISTRATION=open",
            "-e",
            "SHELLPP_METRICS_PORT=9090",
            &image,
            "serve",
        ]));
        fixture.containers.push(server.clone());
        let addr = docker(Command::new("docker").args(["port", &server, "8080/tcp"]));
        assert!(addr.starts_with("127.0.0.1:"));
        let origin = format!("http://{addr}");
        let until = Instant::now() + Duration::from_secs(60);
        while !Command::new("docker")
            .args([
                "exec",
                &server,
                "wget",
                "-qO-",
                "http://127.0.0.1:8080/readyz",
            ])
            .output()
            .unwrap()
            .status
            .success()
        {
            assert!(Instant::now() < until, "server readiness");
            std::thread::sleep(Duration::from_millis(500));
        }
        (fixture, origin)
    }

    fn sample(&self, file: &mut std::fs::File, start: Instant, rounds: usize, edits: usize) {
        let clients = client_kib();
        let mem = |id: &str| {
            // Resident anonymous pages, excluding the filesystem page cache.
            let stats = docker(Command::new("docker").args([
                "exec",
                id,
                "cat",
                "/sys/fs/cgroup/memory.stat",
            ]));
            let bytes: u64 = stats
                .lines()
                .find_map(|line| line.strip_prefix("anon "))
                .expect("cgroup v2")
                .parse()
                .unwrap();
            bytes / 1024
        };
        let pg = mem(&self.containers[0]);
        let server = mem(&self.containers[1]);
        let metrics = docker(Command::new("docker").args([
            "exec",
            &self.containers[1],
            "wget",
            "-qO-",
            "http://127.0.0.1:9090/metrics",
        ]));
        for key in ["http_429", "http_5xx", "db_errors"] {
            assert!(
                metrics
                    .lines()
                    .any(|l| l == format!("shellpp_{key}_total 0")),
                "{metrics}"
            );
        }
        let line = format!(
            "{},{rounds},{edits},{server},{pg},{clients}",
            start.elapsed().as_secs()
        );
        writeln!(file, "{line}").unwrap();
        file.flush().unwrap();
        println!("SOAK {line}");
    }
}

fn client_kib() -> u64 {
    if cfg!(target_os = "linux") {
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        return status
            .lines()
            .find_map(|line| line.strip_prefix("VmRSS:"))
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .parse()
            .unwrap();
    }
    let pid = std::process::id();
    let out = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
        .output()
        .unwrap();
    assert!(out.status.success());
    String::from_utf8_lossy(&out.stdout)
        .split("\",\"")
        .last()
        .unwrap()
        .chars()
        .filter(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .unwrap()
}

#[test]
#[ignore = "dedicated Docker containers, 120 minutes by default"]
fn sync_soak() {
    assert_eq!(std::env::var("SHELLPP_TEST").as_deref(), Ok("1"));
    let minutes: u64 = std::env::var("SHELLPP_SOAK_MINUTES").map_or(120, |v| v.parse().unwrap());
    assert!((1..=600).contains(&minutes));
    let (fixture, origin) = Fixture::start();
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("sync-soak-{}.csv", random_hex(6)));
    let mut file = std::fs::File::create_new(&path).unwrap();
    println!("SOAK file={} minutes={minutes}", path.display());
    writeln!(
        file,
        "seconds,rounds,edits,server_anon_kib,postgres_anon_kib,clients_rss_kib"
    )
    .unwrap();
    let password = new_password();
    let email = email();
    let sign_in = || SignInInput {
        origin: origin.clone(),
        email: email.clone(),
        password: password.clone(),
        registration_code: None,
    };
    let a = Client::local("A", &password);
    // Control run: same record count and field lengths on every edit.
    let fixed = std::env::var("SHELLPP_SOAK_FIXED").as_deref() == Ok("1");
    let ids: Vec<_> = (0..10_000)
        .map(|i| {
            let address = format!("host-{i}.example.com");
            let id = if fixed {
                a.save(
                    None,
                    RecordType::Host,
                    json!({
                        "address": address, "label": "round 00000000", "notes": "x".repeat(256)
                    }),
                )
            } else {
                a.host(&address)
            };
            a.drain_events();
            id
        })
        .collect();
    assert_eq!(a.core.sync_register(sign_in()).unwrap().pending, 0);
    a.drain_events();
    let mut b = Client::empty("B");
    assert!(matches!(
        b.core.sync_sign_in(sign_in()).unwrap(),
        SignInOutcome::Done(_)
    ));
    assert_eq!(b.views(&[RecordType::Host]).len(), ids.len());
    b.drain_events();
    let (mut rounds, mut edits) = (0usize, 0usize);
    let start = Instant::now();
    let duration = Duration::from_secs(minutes * 60);
    let mut next = Duration::ZERO;
    while start.elapsed() < duration {
        if start.elapsed() >= next {
            fixture.sample(&mut file, start, rounds, edits);
            next += Duration::from_secs(60);
        }
        rounds += 1;
        if rounds.is_multiple_of(600) {
            b = b.reopen("B");
            b.core.unlock(password.clone()).unwrap();
        }
        let (sender, receiver) = if rounds.is_multiple_of(2) {
            (&a, &b)
        } else {
            (&b, &a)
        };
        let count = if rounds.is_multiple_of(30) { 32 } else { 1 };
        let batch: Vec<_> = (0..count).map(|i| ids[(edits + i) % ids.len()]).collect();
        let label = format!("round {rounds:08}");
        for &id in &batch {
            let mut data = sender.data(id);
            data["label"] = json!(label);
            if !fixed && count > 1 {
                data["notes"] = json!("x".repeat(4096));
            }
            sender.save(Some(id), RecordType::Host, data);
        }
        for client in [sender, receiver] {
            let result = client.sync_for_load();
            assert_eq!(
                (result.failed, result.integrity_warnings, result.conflicts),
                (0, 0, 0)
            );
        }
        for &id in &batch {
            assert_eq!(receiver.data(id)["label"], label);
        }
        edits += count;
        std::thread::sleep(Duration::from_secs(if rounds.is_multiple_of(300) {
            10
        } else {
            1
        }));
    }
    fixture.sample(&mut file, start, rounds, edits);
    assert_eq!(a.views(&[RecordType::Host]).len(), ids.len());
    assert_eq!(b.views(&[RecordType::Host]).len(), ids.len());
}
