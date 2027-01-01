#!/usr/bin/env python3
"""Create a new Shell++ Compose installation. See README.ru.md."""

import argparse
import base64
import ipaddress
import json
import os
from pathlib import Path
import re
import secrets
import shlex
import shutil
import subprocess
import sys
import time

sys.dont_write_bytecode = True
from deploy.status import docker, snapshot

HERE = Path(__file__).resolve().parent
TEMPLATES = HERE / "deploy"
FROM_SOURCE = (HERE / "Dockerfile").is_file() and (HERE.parent / "Cargo.toml").is_file()
ROOT = HERE.parent if FROM_SOURCE else HERE


def options(argv=None):
    parser = argparse.ArgumentParser(description="Новая установка Shell++ через Docker Compose")
    parser.add_argument("url", help="адрес клиентов, например https://sync.example.com")
    parser.add_argument("--recipient", required=True, help="публичный ключ age1… для копий")
    parser.add_argument("--dir", type=Path, default=Path.home() / "shellpp-server",
                        help="новый каталог вне репозитория (по умолчанию ~/shellpp-server)")
    parser.add_argument("--caddy", choices=["internal", "public", "external"], default="external",
                        help="локальный CA, публичный HTTPS или свой прокси (по умолчанию)")
    parser.add_argument("--listen", help="IPv4 интерфейса для internal (по умолчанию 127.0.0.1)")
    parser.add_argument("--port", type=int, default=8080, help="локальный порт API")
    parser.add_argument("--project", default="shellpp", help="новый проект Compose")
    parser.add_argument("--subnet", default="172.16.88.0/24", help="свободная частная сеть /24")
    parser.add_argument("--image", required=not FROM_SOURCE,
                        help="локальный образ сервера, обязателен при установке из архива")
    args = parser.parse_args(argv)
    args.dir = args.dir.expanduser().absolute()
    if args.dir.resolve().is_relative_to(ROOT):
        parser.error("Выберите каталог вне репозитория.")
    if not re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,39}", args.project):
        parser.error("Укажите простое имя проекта из строчных букв и цифр.")
    if not re.fullmatch(r"age1[a-z0-9]{58}", args.recipient):
        parser.error("Нужен только публичный ключ age1… от age-keygen.")
    if args.image and not re.fullmatch(r"[a-z0-9][a-z0-9._/-]*(?::[\w.-]+)?", args.image, re.ASCII):
        parser.error("Укажите локальное имя образа с необязательным тегом.")
    origin = re.fullmatch(r"https://([a-z0-9.-]{1,253})(?::([0-9]{1,5}))?/?", args.url)
    if not origin or any(not re.fullmatch(r"[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?", label)
                         for label in origin[1].split(".")):
        parser.error("Нужен HTTPS-адрес без пути, например https://sync.example.com")
    args.host = origin[1]
    args.https = int(origin[2] or 443)
    if not 1 <= args.https <= 65535 or not 1 <= args.port <= 65535 or args.https == args.port:
        parser.error("Порты API и HTTPS должны различаться и быть в диапазоне 1–65535.")
    args.url = "https://" + args.host + (f":{args.https}" if args.https != 443 else "")
    if args.caddy == "public" and (args.https != 443 or args.port == 80
                                   or "." not in args.host or args.host.rsplit(".", 1)[1].isdigit()):
        parser.error("Для public нужен домен и свободные порты 80 и 443.")
    if args.listen and args.caddy != "internal":
        parser.error("--listen применяется только с --caddy internal.")
    try:
        args.listen = ipaddress.IPv4Address(args.listen or "127.0.0.1")
        args.subnet = ipaddress.IPv4Network(args.subnet)
    except ValueError:
        parser.error("Проверьте адрес IPv4 и сеть /24.")
    if not (args.listen.is_private or args.listen in ipaddress.IPv4Network("100.64.0.0/10")) \
            or args.listen.is_unspecified or args.listen.is_reserved or args.listen.is_multicast:
        parser.error("Укажите конкретный локальный адрес LAN или VPN.")
    if args.subnet.prefixlen != 24 or not any(args.subnet.subnet_of(ipaddress.IPv4Network(net))
                                              for net in ("10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16")):
        parser.error("Для Docker нужна отдельная частная сеть /24.")
    return args


def check_new(args):
    if args.dir.exists() or args.dir.is_symlink():
        raise RuntimeError(f"Каталог {args.dir} уже существует. Установка остановлена.")
    docker(ROOT, "compose", "version", quiet=True)
    label = "label=com.docker.compose.project=" + args.project
    for cmd in (["ps", "-aq"], ["volume", "ls", "-q"], ["network", "ls", "-q"]):
        if docker(ROOT, *cmd, "--filter", label, quiet=True).strip():
            raise RuntimeError("У проекта уже есть контейнеры, тома или сеть. Выберите другой --project.")
    volumes = docker(ROOT, "volume", "ls", "-q", quiet=True).decode().splitlines()
    if any(f"{args.project}_{name}" in volumes for name in ("postgres", "caddy_data", "caddy_config")):
        raise RuntimeError("Том уже существует. Установщик не будет его использовать.")


def add_caddy(args, address):
    public = args.caddy == "public"
    template = "Caddyfile.example" if public else "Caddyfile.internal.example"
    site = "sync.example.com" if public else "sync.home.arpa"
    config = (TEMPLATES / template).read_text(encoding="utf-8")
    config = config.replace(site + " {", args.host + " {").replace("127.0.0.1:8080", "server:8080")
    (args.dir / "Caddyfile").write_text(config, encoding="utf-8")
    proxy = {
        "image": "caddy:2.10-alpine@sha256:4c6e91c6ed0e2fa03efd5b44747b625fec79bc9cd06ac5235a779726618e530d",
        "restart": "unless-stopped",
        "depends_on": ["server"],
        "volumes": ["./Caddyfile:/etc/caddy/Caddyfile:ro", "caddy_data:/data", "caddy_config:/config"],
        "ports": ["80:80", "443:443"] if public else [f"{args.listen}:{args.https}:443"],
        "networks": {"default": {"ipv4_address": str(address)}},
    }
    override = {"services": {"caddy": proxy}, "volumes": {"caddy_data": {}, "caddy_config": {}}}
    (args.dir / "docker-compose.override.yml").write_text(json.dumps(override, indent=2) + "\n")


def install(args):
    check_new(args)
    project = args.project
    backup = f"shellpp-backup:{project}"
    image = args.image or f"shellpp-server:{project}"
    docker(TEMPLATES, "build", "-t", backup, "-f", "backup.Dockerfile", ".")
    # Verify the recipient with the same age as the scheduled backup, before
    # creating the installation. stdin is empty, the encrypted output discarded.
    docker(ROOT, "run", "--rm", "--network", "none", "--entrypoint", "age",
           backup, "-r", args.recipient, quiet=True)
    if args.image:
        docker(ROOT, "image", "inspect", image, quiet=True)
    else:
        docker(ROOT, "build", "-t", image, "-f", "server/Dockerfile", ".")
    check_new(args)
    args.dir.mkdir(mode=0o700, parents=True, exist_ok=False)
    for name in ("docker-compose.yml", "backup.Dockerfile", "backup.sh", ".dockerignore", "status.py"):
        shutil.copyfile(TEMPLATES / name, args.dir / name)
    gateway = args.subnet[1]
    proxy = gateway
    if args.caddy != "external":
        proxy = args.subnet[-2]
        add_caddy(args, proxy)
    env = {
        "COMPOSE_PROJECT_NAME": project, "POSTGRES_PASSWORD": secrets.token_hex(32),
        "SHELLPP_IMAGE": image, "SHELLPP_BACKUP_IMAGE": backup,
        "SHELLPP_PUBLIC_URL": args.url, "SHELLPP_HTTP_PORT": args.port,
        "SHELLPP_REGISTRATION": "invite", "SHELLPP_TRUSTED_PROXIES": f"{proxy}/32",
        "SHELLPP_GATEWAY": gateway, "SHELLPP_SUBNET": args.subnet,
        "BACKUP_AGE_RECIPIENT": args.recipient, "BACKUP_RETENTION_DAYS": 30,
    }
    (args.dir / ".env").write_text("".join(f"{k}={v}\n" for k, v in env.items()), encoding="ascii")
    secret = args.dir / "secrets" / "server_secret"
    secret.parent.mkdir(mode=0o700)
    (args.dir / "backups").mkdir(mode=0o700)
    secret.write_bytes(base64.b64encode(secrets.token_bytes(48)) + b"\n")
    if os.name == "posix":
        secret.chmod(0o400)
        docker(args.dir, "run", "--rm", "--network", "none", "-v", f"{secret}:/secret",
               "--entrypoint", "chown", backup, "10001:10001", "/secret")
    docker(args.dir, "compose", "config", "--quiet")
    docker(args.dir, "compose", "up", "-d", "--no-build", timeout=600)
    until = time.monotonic() + 120
    while True:
        try:
            snapshot(args.dir)
            break
        except (RuntimeError, subprocess.SubprocessError):
            if time.monotonic() >= until:
                raise
            time.sleep(3)
    print(f"\nЛокальные проверки пройдены. Проверьте с клиентского устройства {args.url}/readyz")
    if args.caddy == "external":
        print(f"Настройте свой HTTPS-прокси на 127.0.0.1:{args.port}.")
    print(f"cd {shlex.quote(str(args.dir))}")
    if args.caddy == "internal":
        print("docker compose cp caddy:/data/caddy/pki/authorities/local/root.crt ./shellpp-ca.crt")
    print("python3 status.py")
    print("docker compose exec server shellpp-server admin user invite --uses 1 --days 7")
    print("Сохраните secrets/server_secret отдельно и регулярно выносите копии с этого сервера.")


if __name__ == "__main__":
    os.umask(0o077)
    try:
        install(options())
    except (OSError, ValueError, KeyError, RuntimeError, subprocess.SubprocessError) as error:
        sys.exit(f"Установка остановлена. {error}\nСуществующие данные не удалены. См. {HERE / 'README.ru.md'}.")
