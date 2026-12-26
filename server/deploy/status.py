#!/usr/bin/env python3
"""Local checks for the Shell++ Compose deployment. Requires Python 3.9+."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import time


def docker(directory, *args, quiet=False, timeout=None):
    # Compose gives ambient variables precedence over the installation's .env.
    env = {k: v for k, v in os.environ.items()
           if not k.startswith(("COMPOSE_", "SHELLPP_", "BACKUP_", "POSTGRES_"))}
    return subprocess.run(
        ["docker", *args], cwd=directory, env=env, check=True, timeout=timeout,
        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE if quiet else None,
    ).stdout


def compose(directory, *args):
    return docker(directory, "compose", *args, quiet=True, timeout=20).decode("utf-8")


def fetch(directory, path, port=8080):
    return compose(directory, "exec", "-T", "server", "wget", "-T", "12", "-qO-",
                   f"http://127.0.0.1:{port}/{path}")


def snapshot(directory, previous=None):
    services = set(compose(directory, "ps", "--status", "running", "--services").split())
    expected = set(compose(directory, "config", "--services").split()) - {"migrate"}
    missing = expected - services
    if missing:
        raise RuntimeError("Остановлены сервисы " + ", ".join(sorted(missing)))
    for path in ("healthz", "readyz"):
        if json.loads(fetch(directory, path)).get("status") != "ok":
            raise RuntimeError(f"Ошибка проверки /{path}")
    info = json.loads(fetch(directory, "v1/server"))
    if info["registration"] != "invite":
        raise RuntimeError("Внимание! Регистрация без приглашений или неизвестный режим.")
    latest = compose(directory, "exec", "-T", "backup", "sh", "-ec",
                     'find /backups -maxdepth 1 -type f -name "shellpp-*.sql.age" '
                     '-size +0c -exec stat -c %Y {} \\; | sort -rn | head -1').strip()
    if not latest or time.time() - int(latest) > 36 * 3600:
        raise RuntimeError("Нет готовой резервной копии за последние 36 часов.")
    raw = fetch(directory, "metrics", 9090)
    metrics = {k.removeprefix("shellpp_"): int(v) for k, v in
               (line.split() for line in raw.splitlines() if line.startswith("shellpp_"))}
    print(time.strftime("%Y-%m-%d %H:%M:%S"),
          f"Shell++ {info['version']}  API и БД OK  регистрация по приглашениям",
          f"копия {(time.time() - int(latest)) / 3600:.1f} ч назад")
    print("  БД занято {db_active}, в очереди {db_waiting}, "
          "push {push_active}, ожидают Argon2 {argon2_waiting}".format(**metrics))
    print("  С запуска  HTTP {http_requests_total}, 429 {http_429_total}, "
          "503 {http_503_total}, 5xx {http_5xx_total}, ошибки БД {db_errors_total}, "
          "очередь заполнена {db_queue_full_total}, таймауты {db_queue_timeouts_total}, "
          "отклонено push {push_rejected_total}".format(**metrics), flush=True)
    if previous:
        for name in ("http_429_total", "http_5xx_total", "db_errors_total"):
            if metrics[name] > previous[name]:
                print(f"  ВНИМАНИЕ  {name} +{metrics[name] - previous[name]}", flush=True)
    return metrics


def main():
    parser = argparse.ArgumentParser(description="Состояние локальной установки Shell++")
    parser.add_argument("--watch", type=int, help="интервал проверок в секундах (от 5)")
    args = parser.parse_args()
    if args.watch is not None and args.watch < 5:
        parser.error("--watch должен быть не меньше 5")
    previous = None
    while True:
        try:
            previous = snapshot(Path(__file__).resolve().parent, previous)
        except (OSError, ValueError, KeyError, RuntimeError, subprocess.SubprocessError) as error:
            print(f"Сбой проверки. {error}", file=sys.stderr)
            if args.watch is None:
                return 1
        if args.watch is None:
            return 0
        time.sleep(args.watch)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except KeyboardInterrupt:
        pass
