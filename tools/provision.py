#!/usr/bin/env python3
"""Provision Wi-Fi, relay address and pinned relay certificate over serial.

The firmware reads these values from NVS at boot. If no complete config is
stored (for example after flashing new firmware or `--reset`), it waits in
serial provisioning mode and prints `MOQUMOQU_PROVISION_READY`.

Examples:
  ./tools/provision.py --env-file firmware/.env
  ./tools/provision.py --port /dev/ttyACM0 --ssid home --password secret \
      --relay 192.168.1.100:14434 --cert relay-identity/relay-cert.der
  ./tools/provision.py --env-file firmware/.env --reset

`--reset` erases the NVS region (0x9000, 0x6000) through espflash before
provisioning, which clears stored device config (and Wi-Fi calibration).
Passwords are never printed. On Linux/macOS without serial permission the
script re-executes itself through `sg dialout` when available.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass
import os
import select
import shlex
import shutil
import subprocess
import sys
import termios
import time
import tty
from pathlib import Path

READY_PREFIX = "MOQUMOQU_"
OK_PREFIX = "MOQUMOQU_OK"
COMMITTED_PREFIX = "MOQUMOQU_COMMITTED"
ERR_PREFIX = "MOQUMOQU_ERR"
NVS_OFFSET = "0x9000"
NVS_SIZE = "0x6000"
MAX_CERT_DER = 4096
MIN_AUTH_TOKEN = 16
MAX_AUTH_TOKEN = 256
MAX_U64 = (1 << 64) - 1
VIDEO_FILTER_KINDS = ("next", "none", "relative", "absolute", "group-end", "range")
RUNTIME_ENV_KEYS = (
    "QUIC_DELIVERY_MODE",
    "QUIC_AUDIO_ONLY",
    "QUIC_VIDEO_FILTER",
    "QUIC_VIDEO_START_GROUP",
    "QUIC_VIDEO_START_OBJECT",
    "QUIC_VIDEO_END_GROUP",
    "QUIC_VIDEO_END_OBJECT",
    "QUIC_AUTH_TOKEN",
)


class ProvisionError(RuntimeError):
    pass


@dataclass(frozen=True)
class RuntimeOptions:
    """Runtime behavior provisioned into NVS alongside the credentials."""

    delivery_mode: str = "subgroup"
    audio_only: bool = False
    video_filter: str = "next"
    start_group: int = 0
    start_object: int = 0
    end_group: int = 0
    end_object: int = 0

    def validate(self) -> None:
        if self.delivery_mode not in ("subgroup", "datagram"):
            raise ProvisionError("delivery_mode must be subgroup or datagram")
        if self.video_filter not in VIDEO_FILTER_KINDS:
            raise ProvisionError(
                "video_filter must be next, none, relative, absolute, group-end or range"
            )
        for label, value in (
            ("video_start_group", self.start_group),
            ("video_start_object", self.start_object),
            ("video_end_group", self.end_group),
            ("video_end_object", self.end_object),
        ):
            if (
                not isinstance(value, int)
                or isinstance(value, bool)
                or not 0 <= value <= MAX_U64
            ):
                raise ProvisionError(f"{label} must be an unsigned 64-bit integer")
        if self.video_filter in ("group-end", "range") and self.end_group < self.start_group:
            raise ProvisionError("video filter end range is before start")
        if (
            self.video_filter == "range"
            and self.end_group == self.start_group
            and self.end_object < self.start_object
        ):
            raise ProvisionError("video filter end range is before start")

    def filter_args(self) -> list[int]:
        return {
            "next": [],
            "none": [],
            "relative": [self.start_group],
            "absolute": [self.start_group, self.start_object],
            "group-end": [self.start_group, self.start_object, self.end_group],
            "range": [
                self.start_group,
                self.start_object,
                self.end_group,
                self.end_object,
            ],
        }[self.video_filter]

    def filter_command_value(self) -> str:
        args = self.filter_args()
        return " ".join([self.video_filter, *(str(value) for value in args)])

    def filter_display(self) -> str:
        args = self.filter_args()
        if not args:
            return self.video_filter
        return f"{self.video_filter}({','.join(str(value) for value in args)})"


@dataclass(frozen=True)
class ProvisionValues:
    ssid: str
    password: str
    relay: str
    cert_der: bytes
    runtime: RuntimeOptions
    auth_token: str


def validate_auth_token(token: str) -> None:
    if token and not (MIN_AUTH_TOKEN <= len(token) <= MAX_AUTH_TOKEN):
        raise ProvisionError(
            f"auth_token must be empty or {MIN_AUTH_TOKEN}-{MAX_AUTH_TOKEN} characters"
        )
    if any(not (0x21 <= ord(character) <= 0x7E) for character in token):
        raise ProvisionError(
            "auth_token must contain only visible non-whitespace ASCII"
        )


def parse_u64(label: str, value: str) -> int:
    text = str(value).strip()
    if not text.isascii() or not text.isdigit():
        raise ProvisionError(f"{label} must be an unsigned 64-bit integer")
    number = int(text, 10)
    if number > MAX_U64:
        raise ProvisionError(f"{label} must be an unsigned 64-bit integer")
    return number


def parse_audio_only(value: str) -> bool:
    text = str(value).strip()
    if text not in ("0", "1"):
        raise ProvisionError("audio_only must be 0 or 1")
    return text == "1"


def parse_runtime_options(values: dict[str, str]) -> RuntimeOptions:
    runtime = RuntimeOptions(
        delivery_mode=values.get("QUIC_DELIVERY_MODE", "subgroup"),
        audio_only=parse_audio_only(values.get("QUIC_AUDIO_ONLY", "0")),
        video_filter=values.get("QUIC_VIDEO_FILTER", "next"),
        start_group=parse_u64(
            "video_start_group", values.get("QUIC_VIDEO_START_GROUP", "0")
        ),
        start_object=parse_u64(
            "video_start_object", values.get("QUIC_VIDEO_START_OBJECT", "0")
        ),
        end_group=parse_u64("video_end_group", values.get("QUIC_VIDEO_END_GROUP", "0")),
        end_object=parse_u64(
            "video_end_object", values.get("QUIC_VIDEO_END_OBJECT", "0")
        ),
    )
    runtime.validate()
    return runtime


def parse_env_file(path: str | Path) -> dict[str, str]:
    values: dict[str, str] = {}
    for line in Path(path).read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        if line.startswith("export "):
            line = line[len("export ") :].strip()
        if "=" not in line:
            continue
        key, value = line.split("=", 1)
        key = key.strip()
        value = value.strip()
        if len(value) >= 2 and value[0] == value[-1] and value[0] in "'\"":
            value = value[1:-1]
        values[key] = value
    return values


def validate_text(label: str, value: str, max_bytes: int, allow_empty: bool) -> None:
    if not allow_empty and not value:
        raise ProvisionError(f"{label} must not be empty")
    encoded = value.encode("utf-8")
    if len(encoded) > max_bytes:
        raise ProvisionError(f"{label} exceeds {max_bytes} bytes")
    if any(byte < 0x20 or byte == 0x7F for byte in encoded):
        raise ProvisionError(f"{label} contains control characters")


def validate_cert_der(der: bytes) -> None:
    if not der:
        raise ProvisionError("certificate file is empty")
    if len(der) > MAX_CERT_DER:
        raise ProvisionError(f"certificate exceeds {MAX_CERT_DER} DER bytes")
    if der[0] != 0x30 or len(der) < 2:
        raise ProvisionError("certificate is not a DER sequence")
    first = der[1]
    if first < 0x80:
        end = 2 + first
    else:
        count = first & 0x7F
        if count == 0 or count > 4 or len(der) < 2 + count:
            raise ProvisionError("certificate has invalid DER length")
        length = 0
        for byte in der[2 : 2 + count]:
            length = (length << 8) | byte
        end = 2 + count + length
    if end != len(der):
        raise ProvisionError("certificate DER length does not match file")


def build_commands(
    ssid: str,
    password: str,
    relay: str,
    cert_der: bytes,
    runtime: RuntimeOptions | None = None,
    auth_token: str = "",
) -> list[tuple[str, str]]:
    runtime = runtime or RuntimeOptions()
    validate_text("ssid", ssid, 32, allow_empty=False)
    validate_text("password", password, 64, allow_empty=True)
    validate_text("relay", relay, 64, allow_empty=False)
    if any(character.isspace() for character in relay):
        raise ProvisionError("relay must not contain whitespace")
    validate_cert_der(cert_der)
    runtime.validate()
    validate_auth_token(auth_token)
    cert_hex = cert_der.hex()
    auth_command = f"set auth_token {auth_token}" if auth_token else "set auth_token"
    return [
        (f"set ssid {ssid}", f"{OK_PREFIX} ssid set"),
        (f"set password {password}", f"{OK_PREFIX} password set"),
        (f"set relay {relay}", f"{OK_PREFIX} relay set"),
        (f"set cert {cert_hex}", f"{OK_PREFIX} cert set"),
        (
            f"set delivery_mode {runtime.delivery_mode}",
            f"{OK_PREFIX} delivery_mode set",
        ),
        (
            f"set audio_only {int(runtime.audio_only)}",
            f"{OK_PREFIX} audio_only set",
        ),
        (
            f"set video_filter {runtime.filter_command_value()}",
            f"{OK_PREFIX} video_filter set",
        ),
        (auth_command, f"{OK_PREFIX} auth_token set"),
        ("commit", COMMITTED_PREFIX),
    ]


def resolve_values(args) -> ProvisionValues:
    values: dict[str, str] = {}
    if args.env_file:
        values.update(parse_env_file(args.env_file))
    for key in (
        "WIFI_SSID",
        "WIFI_PASSWORD",
        "QUIC_SERVER_ADDR",
        "QUIC_SERVER_CERT_PATH",
        *RUNTIME_ENV_KEYS,
    ):
        if key in os.environ:
            values[key] = os.environ[key]
    overrides = {
        "WIFI_SSID": args.ssid,
        "WIFI_PASSWORD": args.password,
        "QUIC_SERVER_ADDR": args.relay,
        "QUIC_SERVER_CERT_PATH": args.cert,
        "QUIC_DELIVERY_MODE": getattr(args, "delivery_mode", None),
        "QUIC_VIDEO_FILTER": getattr(args, "video_filter", None),
        "QUIC_AUTH_TOKEN": getattr(args, "auth_token", None),
    }
    for key, value in overrides.items():
        if value is not None:
            values[key] = value
    audio_only = getattr(args, "audio_only", None)
    if audio_only is not None:
        values["QUIC_AUDIO_ONLY"] = "1" if audio_only else "0"
    for key, attr in (
        ("QUIC_VIDEO_START_GROUP", "video_start_group"),
        ("QUIC_VIDEO_START_OBJECT", "video_start_object"),
        ("QUIC_VIDEO_END_GROUP", "video_end_group"),
        ("QUIC_VIDEO_END_OBJECT", "video_end_object"),
    ):
        value = getattr(args, attr, None)
        if value is not None:
            values[key] = str(value)
    missing = [
        name
        for name, key in [
            ("ssid", "WIFI_SSID"),
            ("password", "WIFI_PASSWORD"),
            ("relay", "QUIC_SERVER_ADDR"),
            ("cert", "QUIC_SERVER_CERT_PATH"),
        ]
        if key not in values
    ]
    if missing:
        raise ProvisionError(
            "missing provisioning values: "
            + ", ".join(missing)
            + " (use --env-file, environment, or flags)"
        )
    cert_path = Path(values["QUIC_SERVER_CERT_PATH"])
    try:
        cert_der = cert_path.read_bytes()
    except OSError as error:
        raise ProvisionError(f"cannot read certificate {cert_path}: {error}") from error
    auth_token = values.get("QUIC_AUTH_TOKEN", "")
    validate_auth_token(auth_token)
    return ProvisionValues(
        ssid=values["WIFI_SSID"],
        password=values["WIFI_PASSWORD"],
        relay=values["QUIC_SERVER_ADDR"],
        cert_der=cert_der,
        runtime=parse_runtime_options(values),
        auth_token=auth_token,
    )


def maybe_reexec_sg(
    port: str, script: str | None = None, argv: list[str] | None = None
) -> None:
    if os.environ.get("MOQUMOQU_PROVISION_SG") == "1":
        return
    if not os.path.exists(port):
        return
    try:
        fd = os.open(port, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
        os.close(fd)
    except PermissionError:
        if not shutil.which("sg"):
            return
        script = os.path.abspath(script or __file__)
        argv = sys.argv[1:] if argv is None else argv
        command = shlex.join([sys.executable, script, *argv])
        environment = os.environ.copy()
        environment["MOQUMOQU_PROVISION_SG"] = "1"
        os.execvpe("sg", ["sg", "dialout", "-c", command], environment)


def erase_nvs(port: str, baud: int) -> None:
    espflash = shutil.which("espflash")
    if not espflash:
        raise ProvisionError("--reset requires espflash in PATH")
    command = [
        espflash,
        "erase-region",
        NVS_OFFSET,
        NVS_SIZE,
        "--non-interactive",
        "-p",
        port,
        "--baud",
        str(baud),
    ]
    result = subprocess.run(command, capture_output=True, text=True)
    if result.returncode != 0:
        tail = (result.stderr or result.stdout).strip().splitlines()[-5:]
        raise ProvisionError("espflash erase-region failed: " + " | ".join(tail))


def open_serial(port: str, baud: int) -> int:
    try:
        fd = os.open(port, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
    except OSError as error:
        raise ProvisionError(f"cannot open serial port {port}: {error}") from error
    tty.setraw(fd)
    speed = getattr(termios, f"B{baud}", None)
    if speed is None:
        os.close(fd)
        raise ProvisionError(f"unsupported baud rate: {baud}")
    attributes = termios.tcgetattr(fd)
    attributes[4] = speed
    attributes[5] = speed
    termios.tcsetattr(fd, termios.TCSANOW, attributes)
    return fd


def write_all(fd: int, data: bytes) -> None:
    view = memoryview(data)
    while view:
        try:
            written = os.write(fd, view)
        except BlockingIOError:
            select.select([], [fd], [], 0.5)
            continue
        if written <= 0:
            raise ProvisionError("serial write returned no progress")
        view = view[written:]


class SerialSession:
    def __init__(self, fd: int, verbose: bool = False):
        self.fd = fd
        self.buffer = bytearray()
        self.verbose = verbose
        self.recent: list[str] = []
        self.output: list[str] = []

    def write_line(self, line: str) -> None:
        write_all(self.fd, (line + "\n").encode("utf-8"))

    def read_line(self, timeout: float) -> str | None:
        deadline = time.monotonic() + timeout
        while True:
            newline = self.buffer.find(b"\n")
            if newline >= 0:
                raw = bytes(self.buffer[:newline])
                del self.buffer[: newline + 1]
                line = raw.decode("utf-8", "replace").replace("\r", "")
                if self.verbose:
                    print(f"device: {line}", file=sys.stderr)
                self.output.append(line)
                if line.startswith(READY_PREFIX):
                    self.recent = (self.recent + [line])[-5:]
                return line
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                return None
            readable, _, _ = select.select([self.fd], [], [], min(remaining, 0.2))
            if not readable:
                continue
            try:
                chunk = os.read(self.fd, 256)
            except BlockingIOError:
                continue
            if chunk:
                self.buffer.extend(chunk)

    def wait_for(self, expected_prefix: str, timeout: float) -> str:
        deadline = time.monotonic() + timeout
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                recent = f"; recent device lines: {self.recent}" if self.recent else ""
                raise ProvisionError(
                    f"timed out waiting for {expected_prefix!r}{recent}"
                )
            line = self.read_line(remaining)
            if line is None:
                continue
            if line.startswith(ERR_PREFIX):
                raise ProvisionError(f"device rejected request: {line}")
            if line.startswith(READY_PREFIX) and not line.startswith(expected_prefix):
                continue
            if line.startswith(expected_prefix):
                return line
            if line.startswith(OK_PREFIX) and expected_prefix != OK_PREFIX:
                continue

    def wait_for_error(self, timeout: float) -> str:
        deadline = time.monotonic() + timeout
        while True:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise ProvisionError(
                    f"timed out waiting for {ERR_PREFIX!r}; recent: {self.recent}"
                )
            line = self.read_line(remaining)
            if line is None:
                continue
            if line.startswith(ERR_PREFIX):
                return line
            if line.startswith(READY_PREFIX):
                continue

    def wait_ready(self, timeout: float) -> None:
        deadline = time.monotonic() + timeout
        last_probe = 0.0
        while time.monotonic() < deadline:
            now = time.monotonic()
            if now - last_probe >= 0.5:
                self.write_line("status")
                last_probe = now
            line = self.read_line(min(0.25, max(0.01, deadline - time.monotonic())))
            if line is None:
                continue
            if line.startswith(ERR_PREFIX):
                raise ProvisionError(f"device rejected status probe: {line}")
            if line.startswith(f"{OK_PREFIX} status"):
                return
        raise ProvisionError(
            "device did not answer provisioning status probes; is the bench/app firmware "
            "flashed and waiting in provisioning mode? (use --reset to erase NVS)"
        )


def provision(
    fd: int, commands: list[tuple[str, str]], timeout: float, verbose: bool = False
) -> None:
    session = SerialSession(fd, verbose=verbose)
    session.wait_ready(timeout)
    for command, expected in commands:
        session.write_line(command)
        session.wait_for(expected, timeout)


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--port", default=os.environ.get("SERIAL", "/dev/ttyACM0"))
    parser.add_argument("--baud", type=int, default=115200)
    parser.add_argument("--env-file")
    parser.add_argument("--ssid")
    parser.add_argument("--password")
    parser.add_argument("--relay")
    parser.add_argument("--cert")
    parser.add_argument(
        "--delivery-mode", choices=("subgroup", "datagram"), default=None
    )
    parser.add_argument(
        "--audio-only", action=argparse.BooleanOptionalAction, default=None
    )
    parser.add_argument("--video-filter", choices=VIDEO_FILTER_KINDS, default=None)
    parser.add_argument("--video-start-group", default=None)
    parser.add_argument("--video-start-object", default=None)
    parser.add_argument("--video-end-group", default=None)
    parser.add_argument("--video-end-object", default=None)
    parser.add_argument("--auth-token", default=None)
    parser.add_argument("--timeout", type=float, default=15.0)
    parser.add_argument("--verbose", action="store_true")
    parser.add_argument(
        "--reset",
        action="store_true",
        help="erase NVS region with espflash before provisioning",
    )
    args = parser.parse_args(argv)

    try:
        maybe_reexec_sg(args.port)
        values = resolve_values(args)
        commands = build_commands(
            values.ssid,
            values.password,
            values.relay,
            values.cert_der,
            values.runtime,
            values.auth_token,
        )
        if args.reset:
            erase_nvs(args.port, args.baud)
            time.sleep(0.5)
        fd = open_serial(args.port, args.baud)
        try:
            provision(fd, commands, args.timeout, verbose=args.verbose)
        finally:
            os.close(fd)
    except (ProvisionError, OSError, ValueError) as error:
        print(f"error: {error}", file=sys.stderr)
        return 1
    print(
        f"provisioned {args.port}: ssid={values.ssid!r}, relay={values.relay}, "
        f"cert={len(values.cert_der)} DER bytes, "
        f"delivery_mode={values.runtime.delivery_mode}, "
        f"audio_only={int(values.runtime.audio_only)}, "
        f"video_filter={values.runtime.filter_display()}, "
        f"auth_token={'set' if values.auth_token else 'unset'} (secrets not shown)"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
