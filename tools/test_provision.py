#!/usr/bin/env python3
"""Unit tests for tools/provision.py (no serial hardware required)."""

from __future__ import annotations

import os
import select
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import provision as prov  # noqa: E402


def minimal_der() -> bytes:
    return bytes([0x30, 0x00])


class ProvisionScriptTests(unittest.TestCase):
    def test_parse_env_file(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / ".env"
            path.write_text(
                "# comment\nWIFI_SSID='home wifi'\n"
                "WIFI_PASSWORD=\"secret pass\"\n"
                "QUIC_SERVER_ADDR=192.0.2.1:14434\n"
                "export QUIC_SERVER_CERT_PATH=/tmp/cert.der\n",
                encoding="utf-8",
            )
            values = prov.parse_env_file(path)
            self.assertEqual(values["WIFI_SSID"], "home wifi")
            self.assertEqual(values["WIFI_PASSWORD"], "secret pass")
            self.assertEqual(values["QUIC_SERVER_ADDR"], "192.0.2.1:14434")
            self.assertEqual(values["QUIC_SERVER_CERT_PATH"], "/tmp/cert.der")

    def test_build_commands_and_validation(self):
        commands = prov.build_commands(
            "home wifi", "secret pass", "192.0.2.1:14434", minimal_der()
        )
        self.assertEqual(
            commands,
            [
                ("set ssid home wifi", "MOQUMOQU_OK ssid set"),
                ("set password secret pass", "MOQUMOQU_OK password set"),
                ("set relay 192.0.2.1:14434", "MOQUMOQU_OK relay set"),
                ("set cert 3000", "MOQUMOQU_OK cert set"),
                ("set delivery_mode subgroup", "MOQUMOQU_OK delivery_mode set"),
                ("set audio_only 0", "MOQUMOQU_OK audio_only set"),
                ("set video_filter next", "MOQUMOQU_OK video_filter set"),
                ("set auth_token", "MOQUMOQU_OK auth_token set"),
                ("commit", "MOQUMOQU_COMMITTED"),
            ],
        )
        with self.assertRaises(prov.ProvisionError):
            prov.build_commands("bad\nssid", "pass", "192.0.2.1:14434", minimal_der())
        with self.assertRaises(prov.ProvisionError):
            prov.build_commands("ssid", "bad\npassword", "192.0.2.1:14434", minimal_der())
        with self.assertRaises(prov.ProvisionError):
            prov.build_commands("x" * 33, "pass", "192.0.2.1:14434", minimal_der())
        with self.assertRaises(prov.ProvisionError):
            prov.build_commands("ssid", "x" * 65, "192.0.2.1:14434", minimal_der())
        with self.assertRaises(prov.ProvisionError):
            prov.build_commands("ssid", "pass", "192.0.2.1:14434", b"")
        with self.assertRaises(prov.ProvisionError):
            prov.build_commands("ssid", "pass", "192.0.2.1:14434", b"\x30\x05\x00")
        with self.assertRaises(prov.ProvisionError):
            prov.build_commands("ssid", "pass", "bad address", minimal_der())

    def test_runtime_options_and_commands(self):
        runtime = prov.RuntimeOptions(
            delivery_mode="datagram",
            audio_only=True,
            video_filter="range",
            start_group=1,
            start_object=2,
            end_group=3,
            end_object=4,
        )
        commands = prov.build_commands(
            "home wifi", "secret pass", "192.0.2.1:14434", minimal_der(), runtime
        )
        self.assertEqual(
            commands[4:7],
            [
                ("set delivery_mode datagram", "MOQUMOQU_OK delivery_mode set"),
                ("set audio_only 1", "MOQUMOQU_OK audio_only set"),
                (
                    "set video_filter range 1 2 3 4",
                    "MOQUMOQU_OK video_filter set",
                ),
            ],
        )
        self.assertEqual(runtime.filter_display(), "range(1,2,3,4)")

        with_token = prov.build_commands(
            "home wifi",
            "secret pass",
            "192.0.2.1:14434",
            minimal_der(),
            runtime,
            "relay-token-01234567",
        )
        self.assertEqual(
            with_token[7],
            (
                "set auth_token relay-token-01234567",
                "MOQUMOQU_OK auth_token set",
            ),
        )
        self.assertEqual(with_token[8], ("commit", "MOQUMOQU_COMMITTED"))
        for bad_token in (
            "short-token",
            "bad token",
            "bad\ntoken",
            "tökén",
            "x" * 257,
        ):
            with self.subTest(bad_token=bad_token):
                with self.assertRaises(prov.ProvisionError):
                    prov.build_commands(
                        "ssid", "pass", "192.0.2.1:14434", minimal_der(), auth_token=bad_token
                    )

        cases = [
            ("next", (), "next"),
            ("none", (), "none"),
            ("relative", (7,), "relative(7)"),
            ("absolute", (2, 3), "absolute(2,3)"),
            ("group-end", (2, 3, 4), "group-end(2,3,4)"),
            ("range", (2, 3, 2, 3), "range(2,3,2,3)"),
        ]
        for kind, args, display in cases:
            options = prov.parse_runtime_options(
                {
                    "QUIC_VIDEO_FILTER": kind,
                    **dict(
                        zip(
                            (
                                "QUIC_VIDEO_START_GROUP",
                                "QUIC_VIDEO_START_OBJECT",
                                "QUIC_VIDEO_END_GROUP",
                                "QUIC_VIDEO_END_OBJECT",
                            ),
                            (str(value) for value in (*args, 0, 0, 0, 0)),
                        )
                    ),
                }
            )
            self.assertEqual(options.video_filter, kind)
            self.assertEqual(options.filter_display(), display)
            self.assertEqual(
                options.filter_command_value().split(),
                [kind, *(str(value) for value in args)],
            )

        for env, error in [
            ({"QUIC_DELIVERY_MODE": "carrier"}, "delivery_mode"),
            ({"QUIC_AUDIO_ONLY": "yes"}, "audio_only"),
            ({"QUIC_VIDEO_FILTER": "sideways"}, "video_filter"),
            ({"QUIC_VIDEO_START_GROUP": "-1"}, "video_start_group"),
            ({"QUIC_VIDEO_START_GROUP": "1.5"}, "video_start_group"),
            ({"QUIC_VIDEO_START_GROUP": "18446744073709551616"}, "video_start_group"),
            ({"QUIC_VIDEO_START_OBJECT": "+1"}, "video_start_object"),
            (
                {
                    "QUIC_VIDEO_FILTER": "group-end",
                    "QUIC_VIDEO_START_GROUP": "5",
                    "QUIC_VIDEO_END_GROUP": "4",
                },
                "before start",
            ),
            (
                {
                    "QUIC_VIDEO_FILTER": "range",
                    "QUIC_VIDEO_START_GROUP": "5",
                    "QUIC_VIDEO_START_OBJECT": "5",
                    "QUIC_VIDEO_END_GROUP": "5",
                    "QUIC_VIDEO_END_OBJECT": "4",
                },
                "before start",
            ),
        ]:
            with self.subTest(env=env):
                with self.assertRaisesRegex(prov.ProvisionError, error):
                    prov.parse_runtime_options(env)

    def test_validate_long_form_der(self):
        der = bytes([0x30, 0x82, 0x01, 0x00]) + bytes(256)
        prov.validate_cert_der(der)
        with self.assertRaises(prov.ProvisionError):
            prov.validate_cert_der(der + b"\x00")

    def test_resolve_values_precedence_and_missing(self):
        with tempfile.TemporaryDirectory() as tmp:
            env_path = Path(tmp) / ".env"
            cert_path = Path(tmp) / "cert.der"
            cert_path.write_bytes(minimal_der())
            env_path.write_text(
                f"WIFI_SSID='from-file'\nWIFI_PASSWORD='pw'\n"
                f"QUIC_SERVER_ADDR=192.0.2.1:1\nQUIC_SERVER_CERT_PATH={cert_path}\n"
                f"QUIC_DELIVERY_MODE=datagram\nQUIC_AUDIO_ONLY=1\n"
                f"QUIC_VIDEO_FILTER=range\nQUIC_VIDEO_START_GROUP=2\n"
                f"QUIC_VIDEO_END_GROUP=3\nQUIC_AUTH_TOKEN=token-from-file-0123\n",
                encoding="utf-8",
            )
            # Token in the file is overridden by the CLI below.

            class Args:
                pass

            args = Args()
            args.env_file = str(env_path)
            args.ssid = "from-cli"
            args.password = None
            args.relay = None
            args.cert = None
            args.delivery_mode = "subgroup"
            args.audio_only = False
            args.video_filter = None
            args.video_start_group = None
            args.video_start_object = "4"
            args.video_end_group = None
            args.video_end_object = None
            args.auth_token = "token-from-cli-01234"
            values = prov.resolve_values(args)
            self.assertEqual(
                (values.ssid, values.password, values.relay),
                ("from-cli", "pw", "192.0.2.1:1"),
            )
            self.assertEqual(values.cert_der, minimal_der())
            self.assertEqual(values.runtime.delivery_mode, "subgroup")
            self.assertEqual(values.runtime.audio_only, False)
            self.assertEqual(
                values.runtime.filter_display(), "range(2,4,3,0)"
            )
            self.assertEqual(values.auth_token, "token-from-cli-01234")

            args.env_file = None
            args.ssid = None
            args.delivery_mode = None
            args.audio_only = None
            args.video_start_object = None
            args.auth_token = None
            saved = {
                key: os.environ.pop(key, None)
                for key in (
                    "WIFI_SSID",
                    "WIFI_PASSWORD",
                    "QUIC_SERVER_ADDR",
                    "QUIC_SERVER_CERT_PATH",
                    "QUIC_DELIVERY_MODE",
                    "QUIC_AUDIO_ONLY",
                    "QUIC_VIDEO_FILTER",
                    "QUIC_VIDEO_START_GROUP",
                    "QUIC_VIDEO_START_OBJECT",
                    "QUIC_VIDEO_END_GROUP",
                    "QUIC_VIDEO_END_OBJECT",
                    "QUIC_AUTH_TOKEN",
                )
            }
            try:
                with self.assertRaises(prov.ProvisionError):
                    prov.resolve_values(args)
            finally:
                for key, value in saved.items():
                    if value is not None:
                        os.environ[key] = value

    def test_serial_protocol_with_pty(self):
        import pty

        master, slave = pty.openpty()
        slave_name = os.ttyname(slave)
        os.close(slave)
        fd = prov.open_serial(slave_name, 115200)
        try:
            session = prov.SerialSession(fd)
            session.write_line("status")
            readable, _, _ = select.select([master], [], [], 1.0)
            self.assertTrue(readable)
            self.assertEqual(os.read(master, 64), b"status\n")
            os.write(master, b"boot log\r\nMOQUMOQU_PROVISION_READY\r\n")
            os.write(master, b"MOQUMOQU_OK status ssid=unset password=unset relay=unset cert=unset\r\n")
            self.assertEqual(session.read_line(1.0), "boot log")
            self.assertEqual(session.read_line(1.0), "MOQUMOQU_PROVISION_READY")
            self.assertTrue(session.read_line(1.0).startswith("MOQUMOQU_OK status"))
            os.write(master, b"MOQUMOQU_OK ssid set (4 bytes)\r\n")
            self.assertEqual(
                session.wait_for("MOQUMOQU_OK ssid set", 1.0),
                "MOQUMOQU_OK ssid set (4 bytes)",
            )
            os.write(master, b"MOQUMOQU_ERR bad value\r\n")
            with self.assertRaisesRegex(prov.ProvisionError, "bad value"):
                session.wait_for("MOQUMOQU_OK relay set", 1.0)
            os.write(master, b"MOQUMOQU_OK stale status\r\nMOQUMOQU_ERR expected failure\r\n")
            self.assertEqual(
                session.wait_for_error(1.0), "MOQUMOQU_ERR expected failure"
            )
            self.assertIn("stale status", "\n".join(session.output))
        finally:
            os.close(fd)
            os.close(master)


if __name__ == "__main__":
    unittest.main()
