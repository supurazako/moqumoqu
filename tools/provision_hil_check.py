#!/usr/bin/env python3
"""Hardware-in-the-loop negative tests for serial provisioning.

WARNING: this erases the device's NVS region and reprovisions it from the
provided values/env file. It is intended for a connected test device.

Covers malformed commands/values, invalid UTF-8, overlong lines, rejected
partial commits, status masking (no password echo), split serial writes,
closing/reopening the serial port while staged, and a final successful commit.
"""

from __future__ import annotations

import argparse
import os
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import provision as prov  # noqa: E402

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
    parser.add_argument(
        "--video-filter",
        choices=("next", "none", "relative", "absolute", "group-end", "range"),
        default=None,
    )
    parser.add_argument("--video-start-group", default=None)
    parser.add_argument("--video-start-object", default=None)
    parser.add_argument("--video-end-group", default=None)
    parser.add_argument("--video-end-object", default=None)
    parser.add_argument("--auth-token", default=None)
    parser.add_argument("--timeout", type=float, default=15.0)
    parser.add_argument("--verbose", action="store_true")
    args = parser.parse_args(argv)

    transcript: list[str] = []
    fd = -1
    try:
        prov.maybe_reexec_sg(args.port, os.path.abspath(__file__), sys.argv[1:])
        values = prov.resolve_values(args)
        ssid, password, relay, cert_der = (
            values.ssid,
            values.password,
            values.relay,
            values.cert_der,
        )
        valid_commands = prov.build_commands(
            ssid, password, relay, cert_der, values.runtime, values.auth_token
        )

        print(f"erasing NVS and starting HIL provisioning checks on {args.port}")
        prov.erase_nvs(args.port, args.baud)
        time.sleep(0.5)
        fd = prov.open_serial(args.port, args.baud)
        session = prov.SerialSession(fd, verbose=args.verbose)
        session.wait_ready(args.timeout)

        def expect_error(command: str, needle: str) -> None:
            session.write_line(command)
            line = session.wait_for_error(args.timeout)
            if needle not in line:
                raise prov.ProvisionError(
                    f"expected {needle!r} for {command[:32]!r}, got: {line!r}"
                )

        expect_error("unknown-command", "unknown command")
        expect_error("set ssid", "ssid must not be empty")
        expect_error("set ssid " + "x" * 33, "ssid exceeds 32 bytes")
        expect_error("set password " + "x" * 65, "password exceeds 64 bytes")
        expect_error("set relay not-an-address", "relay must be an ip:port")
        expect_error("set relay 192.0.2.1:0", "relay must be an ip:port")
        expect_error("set cert zz", "hex is malformed")
        expect_error("set cert 3100", "DER certificate sequence")
        expect_error("set delivery_mode carrier", "delivery_mode must be")
        expect_error("set audio_only yes", "audio_only must be 0 or 1")
        expect_error("set video_filter sideways", "video_filter must be")
        expect_error("set video_filter range 0 0 1", "video_filter must be")
        expect_error("set video_filter range 0 x 1 0", "video_filter must be")
        expect_error("set video_filter range 5 0 4 0", "before start")
        expect_error("set video_filter group-end 5 0 4", "before start")
        expect_error("set auth_token has space", "auth_token")
        expect_error("set auth_token short", "auth_token")
        expect_error("set ssid bad\tname", "control characters")
        expect_error("commit", "missing required field: ssid")

        # Invalid UTF-8 line is rejected without replacing staged state.
        prov.write_all(fd, b"set ssid \xff\xfe\n")
        line = session.wait_for_error(args.timeout)
        if "invalid UTF-8" not in line:
            raise prov.ProvisionError(f"unexpected invalid UTF-8 response: {line!r}")

        # A line longer than the firmware's MAX_LINE_BYTES is drained and rejected.
        prov.write_all(fd, b"x" * 8300 + b"\n")
        line = session.wait_for_error(args.timeout)
        if "line too long" not in line:
            raise prov.ProvisionError(f"unexpected overlong-line response: {line!r}")

        session.write_line("status")
        status = session.wait_for("MOQUMOQU_OK status", args.timeout)
        expected = (
            "MOQUMOQU_OK status ssid=unset password=unset relay=unset cert=unset "
            "delivery_mode=unset audio_only=unset video_filter=unset auth_token=unset"
        )
        if status != expected:
            raise prov.ProvisionError(f"unexpected initial status: {status!r}")

        # Stage ssid, then close/reopen the serial port. Device state persists
        # and the new host session can continue from status probes.
        session.write_line(valid_commands[0][0])
        session.wait_for(valid_commands[0][1], args.timeout)
        transcript.extend(session.output)
        os.close(fd)
        fd = -1
        time.sleep(0.2)
        fd = prov.open_serial(args.port, args.baud)
        session = prov.SerialSession(fd, verbose=args.verbose)
        session.wait_ready(args.timeout)

        session.write_line("status")
        status = session.wait_for("MOQUMOQU_OK status", args.timeout)
        if "ssid=set" not in status or "password=unset" not in status:
            raise prov.ProvisionError(f"staged state lost across reopen: {status!r}")

        session.write_line(valid_commands[1][0])
        session.wait_for(valid_commands[1][1], args.timeout)
        session.write_line("commit")
        line = session.wait_for_error(args.timeout)
        if "missing required field: relay" not in line:
            raise prov.ProvisionError(f"expected missing relay, got {line!r}")

        # Split write across two chunks.
        relay_command = (valid_commands[2][0] + "\n").encode("utf-8")
        midpoint = len(relay_command) // 2
        prov.write_all(fd, relay_command[:midpoint])
        time.sleep(0.05)
        prov.write_all(fd, relay_command[midpoint:])
        session.wait_for(valid_commands[2][1], args.timeout)

        session.write_line(valid_commands[3][0])
        session.wait_for(valid_commands[3][1], args.timeout)
        session.write_line(valid_commands[4][0])
        session.wait_for(valid_commands[4][1], args.timeout)
        session.write_line(valid_commands[5][0])
        session.wait_for(valid_commands[5][1], args.timeout)
        session.write_line(valid_commands[6][0])
        session.wait_for(valid_commands[6][1], args.timeout)
        session.write_line(valid_commands[7][0])
        session.wait_for(valid_commands[7][1], args.timeout)

        runtime = values.runtime
        auth_status = "set" if values.auth_token else "unset"
        session.write_line("status")
        status = session.wait_for("MOQUMOQU_OK status", args.timeout)
        expected_status = (
            f"MOQUMOQU_OK status ssid=set password=set relay={relay} "
            f"cert={len(cert_der)} bytes "
            f"delivery_mode={runtime.delivery_mode} "
            f"audio_only={int(runtime.audio_only)} "
            f"video_filter={runtime.filter_display()} "
            f"auth_token={auth_status}"
        )
        if status != expected_status:
            raise prov.ProvisionError(
                f"staged fields incomplete before commit: {status!r} "
                f"(expected {expected_status!r})"
            )

        session.write_line("commit")
        committed = session.wait_for("MOQUMOQU_COMMITTED", args.timeout)
        if committed != "MOQUMOQU_COMMITTED":
            raise prov.ProvisionError(f"unexpected commit response: {committed!r}")
        transcript.extend(session.output)
        serial_text = "\n".join(transcript)
        if password and password in serial_text:
            raise prov.ProvisionError("password was echoed on the serial console")
        if values.auth_token and values.auth_token in serial_text:
            raise prov.ProvisionError("auth_token was echoed on the serial console")
    except (prov.ProvisionError, OSError, ValueError) as error:
        print(f"HIL FAIL: {error}", file=sys.stderr)
        return 1
    finally:
        if fd >= 0:
            os.close(fd)

    print(
        f"HIL PASS: malformed inputs rejected, runtime options staged, "
        f"staged state survived serial reopen, secrets not echoed, "
        f"commit saved ({len(cert_der)} DER bytes, "
        f"delivery_mode={values.runtime.delivery_mode}, "
        f"video_filter={values.runtime.filter_display()}, "
        f"auth_token={'set' if values.auth_token else 'unset'})"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
