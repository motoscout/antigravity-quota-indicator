#!/usr/bin/env python3
"""Zero-dependency stdio MCP App server for Antigravity Quota Indicator."""

from __future__ import annotations

import argparse
import dataclasses
import datetime
import json
import os
import sys
import threading
import time
import urllib.error
import urllib.request
from typing import Any

VERSION = "0.2.0"
APP_URI = "ui://antigravity-quota-indicator/app.html"
MIME_TYPE = "text/html;profile=mcp-app"
DEFAULT_POLL_INTERVAL_SECS = 15
LOG_PATH = "/tmp/antigravity_quota_indicator.log"
RPC_PATH = "/exa.language_server_pb.LanguageServerService/RetrieveUserQuotaSummary"


def now_unix() -> int:
    return int(time.time())


def log_event(msg: str) -> None:
    ts_ms = int(time.time() * 1000)
    try:
        with open(LOG_PATH, "a", encoding="utf-8") as f:
            f.write(f"[{ts_ms}] {msg}\n")
    except OSError:
        pass


def format_title(pips: str) -> str:
    return f"Quotas: {pips}"


def ratio_to_pip_and_state(ratio: float) -> tuple[str, str]:
    if ratio <= 0.0:
        return "⬛", "exhausted"
    if ratio > 0.5:
        return "🟩", "healthy"
    if ratio > 0.2:
        return "🟨", "warning"
    return "🟥", "low"


def _parse_reset_time(raw: Any) -> int:
    if isinstance(raw, dict):
        secs = raw.get("seconds", 0)
        try:
            return int(secs)
        except (TypeError, ValueError):
            return 0
    if isinstance(raw, str) and raw.strip():
        text = raw.strip()
        if text.endswith("Z"):
            text = text[:-1] + "+00:00"
        try:
            dt = datetime.datetime.fromisoformat(text)
            if dt.tzinfo is None:
                dt = dt.replace(tzinfo=datetime.timezone.utc)
            return int(dt.timestamp())
        except ValueError:
            return 0
    if isinstance(raw, (int, float)):
        return int(raw)
    return 0


def _extract_groups(payload: dict[str, Any]) -> list[dict[str, Any]]:
    raw_groups = payload.get("groups")
    if isinstance(raw_groups, list):
        return [g for g in raw_groups if isinstance(g, dict)]
    if isinstance(raw_groups, dict):
        nested = raw_groups.get("groups")
        if isinstance(nested, list):
            return [g for g in nested if isinstance(g, dict)]
    return []


def _get_str(obj: dict[str, Any], *keys: str) -> str:
    for k in keys:
        v = obj.get(k)
        if isinstance(v, str):
            return v
    return ""


def _get_ratio(bucket: dict[str, Any]) -> float:
    for k in ("remainingRatio", "remaining_ratio"):
        if k in bucket and bucket[k] is not None:
            try:
                return max(0.0, min(1.0, float(bucket[k])))
            except (TypeError, ValueError):
                return 0.0
    return 0.0


def find_bucket(
    payload: dict[str, Any], is_gemini: bool, is_weekly: bool
) -> tuple[dict[str, Any], str] | None:
    for group in _extract_groups(payload):
        g_name = _get_str(group, "displayName", "display_name").lower()
        match_gemini = "gemini" in g_name or "primary" in g_name
        if match_gemini != is_gemini:
            continue
        buckets = group.get("buckets")
        if not isinstance(buckets, list):
            continue
        for bucket in buckets:
            if not isinstance(bucket, dict):
                continue
            b_id = _get_str(bucket, "bucketId", "bucket_id").lower()
            b_period = _get_str(bucket, "period").lower()
            match_weekly = (
                "weekly" in b_id
                or "week" in b_id
                or "weekly" in b_period
                or "week" in b_period
            )
            if match_weekly == is_weekly:
                return bucket, _get_str(group, "displayName", "display_name")
    return None


@dataclasses.dataclass
class BucketSnapshot:
    id: str
    label: str
    pip: str
    state: str
    remaining_ratio: float | None
    reset_time_unix: int
    refresh_message: str

    def to_dict(self) -> dict[str, Any]:
        if self.state == "disabled":
            status_text = "Inactive"
        elif self.state == "exhausted":
            status_text = "0%"
        elif self.state == "missing" or self.remaining_ratio is None:
            status_text = "Unavailable"
        else:
            pct = max(0.0, min(1.0, self.remaining_ratio)) * 100.0
            status_text = f"{pct:.1f}%"
        return {
            "id": self.id,
            "label": self.label,
            "pip": self.pip,
            "state": self.state,
            "status": status_text,
            "remainingRatio": self.remaining_ratio,
            "resetTimeUnix": self.reset_time_unix,
            "refreshMessage": self.refresh_message,
        }


def _build_weekly_bucket(
    bucket_id: str, label: str, info: tuple[dict[str, Any], str] | None
) -> BucketSnapshot:
    if info is None:
        return BucketSnapshot(
            id=bucket_id,
            label=label,
            pip="⬜",
            state="missing",
            remaining_ratio=None,
            reset_time_unix=0,
            refresh_message="No active weekly quota group returned.",
        )
    bucket, _ = info
    ratio = _get_ratio(bucket)
    pip, state = ratio_to_pip_and_state(ratio)
    return BucketSnapshot(
        id=bucket_id,
        label=label,
        pip=pip,
        state=state,
        remaining_ratio=ratio,
        reset_time_unix=_parse_reset_time(
            bucket.get("resetTime", bucket.get("reset_time"))
        ),
        refresh_message=_get_str(bucket, "refreshMessage", "refresh_message"),
    )


def _build_5h_bucket(
    bucket_id: str,
    label: str,
    info: tuple[dict[str, Any], str] | None,
    parent_weekly: BucketSnapshot,
) -> BucketSnapshot:
    parent_exhausted_or_missing = (
        parent_weekly.remaining_ratio is None or parent_weekly.remaining_ratio <= 0.0
    )
    if parent_exhausted_or_missing:
        msg = "Inactive because weekly quota is exhausted"
        reset_unix = 0
        if info is not None:
            bucket, _ = info
            raw_msg = _get_str(bucket, "refreshMessage", "refresh_message")
            if raw_msg:
                msg = raw_msg
            reset_unix = _parse_reset_time(
                bucket.get("resetTime", bucket.get("reset_time"))
            )
        return BucketSnapshot(
            id=bucket_id,
            label=label,
            pip="🟦",
            state="disabled",
            remaining_ratio=None,
            reset_time_unix=reset_unix,
            refresh_message=msg,
        )

    if info is None:
        return BucketSnapshot(
            id=bucket_id,
            label=label,
            pip="🟦",
            state="disabled",
            remaining_ratio=None,
            reset_time_unix=0,
            refresh_message="Inactive because weekly quota is exhausted",
        )

    bucket, _ = info
    ratio = _get_ratio(bucket)
    pip, state = ratio_to_pip_and_state(ratio)
    return BucketSnapshot(
        id=bucket_id,
        label=label,
        pip=pip,
        state=state,
        remaining_ratio=ratio,
        reset_time_unix=_parse_reset_time(
            bucket.get("resetTime", bucket.get("reset_time"))
        ),
        refresh_message=_get_str(bucket, "refreshMessage", "refresh_message"),
    )


@dataclasses.dataclass
class QuotaSnapshot:
    mode: str
    connected: bool
    error: str | None
    title: str
    pips: str
    gemini_5h: BucketSnapshot
    gemini_weekly: BucketSnapshot
    other_5h: BucketSnapshot
    other_weekly: BucketSnapshot
    fetched_at_unix: int

    @classmethod
    def from_connect_json(cls, payload: dict[str, Any]) -> QuotaSnapshot:
        gemini_weekly = _build_weekly_bucket(
            "gemini_weekly", "Gemini (Weekly)", find_bucket(payload, True, True)
        )
        gemini_5h = _build_5h_bucket(
            "gemini_5h",
            "Gemini (5h)",
            find_bucket(payload, True, False),
            gemini_weekly,
        )
        other_weekly = _build_weekly_bucket(
            "other_weekly", "3P Models (Weekly)", find_bucket(payload, False, True)
        )
        other_5h = _build_5h_bucket(
            "other_5h",
            "3P Models (5h)",
            find_bucket(payload, False, False),
            other_weekly,
        )
        pips = f"{gemini_5h.pip}{gemini_weekly.pip}{other_5h.pip}{other_weekly.pip}"
        return cls(
            mode="live",
            connected=True,
            error=None,
            title=format_title(pips),
            pips=pips,
            gemini_5h=gemini_5h,
            gemini_weekly=gemini_weekly,
            other_5h=other_5h,
            other_weekly=other_weekly,
            fetched_at_unix=now_unix(),
        )

    @classmethod
    def disconnected(cls, error_msg: str) -> QuotaSnapshot:
        def missing(bucket_id: str, label: str) -> BucketSnapshot:
            return BucketSnapshot(
                id=bucket_id,
                label=label,
                pip="⬜",
                state="missing",
                remaining_ratio=None,
                reset_time_unix=0,
                refresh_message=error_msg,
            )

        pips = "⬜⬜⬜⬜"
        return cls(
            mode="live",
            connected=False,
            error=error_msg,
            title=format_title(pips),
            pips=pips,
            gemini_5h=missing("gemini_5h", "Gemini (5h)"),
            gemini_weekly=missing("gemini_weekly", "Gemini (Weekly)"),
            other_5h=missing("other_5h", "3P Models (5h)"),
            other_weekly=missing("other_weekly", "3P Models (Weekly)"),
            fetched_at_unix=now_unix(),
        )

    @classmethod
    def mock_state(cls, index: int) -> QuotaSnapshot:
        now = now_unix()
        ratios = [
            (0.92, 0.80, 0.85, 0.70),
            (0.88, 0.42, 0.65, 0.12),
            (0.74, 0.18, None, 0.0),
            (None, 0.0, None, 0.0),
        ][index % 4]

        def make(
            bucket_id: str,
            label: str,
            ratio: float | None,
            reset_offset: int,
            msg: str,
        ) -> BucketSnapshot:
            if ratio is None:
                return BucketSnapshot(
                    id=bucket_id,
                    label=label,
                    pip="🟦",
                    state="disabled",
                    remaining_ratio=None,
                    reset_time_unix=0,
                    refresh_message="Inactive because weekly quota is exhausted",
                )
            pip, state = ratio_to_pip_and_state(ratio)
            return BucketSnapshot(
                id=bucket_id,
                label=label,
                pip=pip,
                state=state,
                remaining_ratio=ratio,
                reset_time_unix=now + reset_offset,
                refresh_message=msg,
            )

        g5 = make("gemini_5h", "Gemini (5h)", ratios[0], 3 * 3600, "Mock 5-hour Gemini window.")
        gw = make("gemini_weekly", "Gemini (Weekly)", ratios[1], 4 * 86400, "Mock weekly Gemini window.")
        o5 = make("other_5h", "3P Models (5h)", ratios[2], 2 * 3600, "Mock 5-hour 3P window.")
        ow = make("other_weekly", "3P Models (Weekly)", ratios[3], 5 * 86400, "Mock weekly 3P window.")
        pips = f"{g5.pip}{gw.pip}{o5.pip}{ow.pip}"
        return cls(
            mode="mock",
            connected=True,
            error=None,
            title=format_title(pips),
            pips=pips,
            gemini_5h=g5,
            gemini_weekly=gw,
            other_5h=o5,
            other_weekly=ow,
            fetched_at_unix=now,
        )

    def summary_text(self) -> str:
        def fmt(b: BucketSnapshot) -> str:
            if b.state == "disabled":
                return f"{b.pip} {b.label}: Inactive"
            if b.state == "exhausted":
                return f"{b.pip} {b.label}: 0% (Exhausted)"
            if b.state == "missing" or b.remaining_ratio is None:
                return f"{b.pip} {b.label}: Unavailable"
            return f"{b.pip} {b.label}: {b.remaining_ratio * 100.0:.1f}%"

        lines = [
            self.title,
            fmt(self.gemini_5h),
            fmt(self.gemini_weekly),
            fmt(self.other_5h),
            fmt(self.other_weekly),
        ]
        if self.error:
            lines.append(f"Error: {self.error}")
        return "\n".join(lines)

    def to_dict(self, list_changed_count: int, poll_interval_secs: int) -> dict[str, Any]:
        return {
            "mode": self.mode,
            "connected": self.connected,
            "error": self.error,
            "title": self.title,
            "pips": self.pips,
            "buckets": [
                self.gemini_5h.to_dict(),
                self.gemini_weekly.to_dict(),
                self.other_5h.to_dict(),
                self.other_weekly.to_dict(),
            ],
            "fetchedAtUnix": self.fetched_at_unix,
            "listChangedCount": list_changed_count,
            "pollIntervalSecs": poll_interval_secs,
        }


def fetch_quota_summary(
    ls_address: str, csrf_token: str, timeout: float = 2.0
) -> dict[str, Any]:
    addr = ls_address.strip().rstrip("/")
    if not addr.startswith(("http://", "https://")):
        addr = f"http://{addr}"
    url = f"{addr}{RPC_PATH}"
    req = urllib.request.Request(
        url,
        data=b"{}",
        method="POST",
        headers={
            "Content-Type": "application/json",
            "Connect-Protocol-Version": "1",
            "x-codeium-csrf-token": csrf_token,
        },
    )
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(req, timeout=timeout) as resp:
        raw = resp.read().decode("utf-8")
    data = json.loads(raw) if raw.strip() else {}
    if not isinstance(data, dict):
        raise ValueError("Expected JSON object from RetrieveUserQuotaSummary")
    return data


def build_tools_list(title: str) -> dict[str, Any]:
    return {
        "tools": [
            {
                "name": "open_quota_indicator",
                "title": title,
                "description": "Open the Antigravity Quota Indicator detail view.",
                "inputSchema": {"type": "object", "properties": {}},
                "_meta": {
                    "ui": {"resourceUri": APP_URI},
                    "com.google.antigravity/ui": {
                        "entrypoints": [
                            {"type": "global", "title": title},
                            {"type": "aux_pane", "title": title},
                        ]
                    },
                },
            },
            {
                "name": "refresh_quota",
                "title": "Refresh Quota",
                "description": "Force an immediate quota poll and update the indicator.",
                "inputSchema": {"type": "object", "properties": {}},
                "_meta": {"ui": {"visibility": ["app"]}},
            },
        ]
    }


def build_tool_result(
    snap: QuotaSnapshot, list_changed_count: int, poll_interval_secs: int
) -> dict[str, Any]:
    return {
        "content": [{"type": "text", "text": snap.summary_text()}],
        "structuredContent": snap.to_dict(list_changed_count, poll_interval_secs),
    }


class QuotaServer:
    def __init__(
        self,
        ls_address: str,
        csrf_token: str,
        poll_interval_secs: int,
        html_path: str,
        mock: bool,
    ) -> None:
        self.ls_address = ls_address
        self.csrf_token = csrf_token
        self.poll_interval_secs = poll_interval_secs
        self.html_path = html_path
        self.mock = mock

        initial = (
            QuotaSnapshot.mock_state(0)
            if mock
            else QuotaSnapshot.disconnected("Waiting for initial quota poll...")
        )
        self.lock = threading.Lock()
        self.stdout_lock = threading.Lock()
        self.stop_event = threading.Event()
        self.snapshot = initial
        self.initialized = False
        self.last_emitted_title = initial.title
        self.list_changed_count = 0
        self.mock_index = 0
        self.last_conn_status: tuple[bool, str | None] | None = None

    def write_json(self, obj: dict[str, Any]) -> None:
        line = json.dumps(obj, ensure_ascii=False, separators=(",", ":"))
        with self.stdout_lock:
            sys.stdout.write(line + "\n")
            sys.stdout.flush()

    def apply_snapshot(self, snap: QuotaSnapshot) -> tuple[QuotaSnapshot, int]:
        with self.lock:
            status = (snap.connected, snap.error)
            status_change = status if self.last_conn_status != status else None
            if status_change is not None:
                self.last_conn_status = status
            self.snapshot = snap
            should_emit = self.initialized and snap.title != self.last_emitted_title
            if should_emit:
                self.last_emitted_title = snap.title
                self.list_changed_count += 1
            count = self.list_changed_count

        if status_change is not None:
            connected, err = status_change
            if connected:
                log_event(f"POLL connected title={snap.title}")
            else:
                log_event(f"POLL disconnected error={err or 'unknown'}")

        if should_emit:
            log_event(
                f"OUT notifications/tools/list_changed count={count} title={snap.title}"
            )
            self.write_json(
                {"jsonrpc": "2.0", "method": "notifications/tools/list_changed"}
            )

        return snap, count

    def poll_once(self, advance_mock: bool) -> tuple[QuotaSnapshot, int]:
        if self.mock:
            with self.lock:
                if advance_mock:
                    self.mock_index = (self.mock_index + 1) % 4
                idx = self.mock_index
            return self.apply_snapshot(QuotaSnapshot.mock_state(idx))

        if not self.ls_address or not self.csrf_token:
            return self.apply_snapshot(
                QuotaSnapshot.disconnected(
                    "Missing ANTIGRAVITY_LS_ADDRESS or ANTIGRAVITY_CSRF_TOKEN."
                )
            )

        try:
            payload = fetch_quota_summary(self.ls_address, self.csrf_token)
            return self.apply_snapshot(QuotaSnapshot.from_connect_json(payload))
        except (urllib.error.URLError, TimeoutError, ValueError, OSError) as exc:
            return self.apply_snapshot(
                QuotaSnapshot.disconnected(f"Quota RPC failed: {exc}")
            )

    def _poller_loop(self) -> None:
        if self.mock:
            return
        while not self.stop_event.is_set():
            self.poll_once(False)
            if self.stop_event.wait(timeout=self.poll_interval_secs):
                break

    def _read_html(self) -> str:
        with open(self.html_path, "r", encoding="utf-8") as f:
            return f.read()

    def handle_message(self, msg: dict[str, Any]) -> None:
        method = msg.get("method")
        if not isinstance(method, str):
            return
        if "id" not in msg or msg["id"] is None:
            return
        msg_id = msg["id"]
        params = msg.get("params") if isinstance(msg.get("params"), dict) else {}

        if method == "initialize":
            proto_version = params.get("protocolVersion")
            if not isinstance(proto_version, str) or not proto_version:
                proto_version = "2025-03-26"
            self.write_json(
                {
                    "jsonrpc": "2.0",
                    "id": msg_id,
                    "result": {
                        "protocolVersion": proto_version,
                        "capabilities": {
                            "tools": {"listChanged": True},
                            "resources": {},
                        },
                        "serverInfo": {
                            "name": "antigravity-quota-indicator",
                            "version": VERSION,
                        },
                    },
                }
            )
            log_event(f"IN  initialize protocolVersion={proto_version}")
            with self.lock:
                self.initialized = True
                self.last_emitted_title = self.snapshot.title
        elif method == "ping":
            self.write_json({"jsonrpc": "2.0", "id": msg_id, "result": {}})
        elif method == "tools/list":
            with self.lock:
                title = self.snapshot.title
            log_event(f"IN  tools/list title={title}")
            self.write_json(
                {"jsonrpc": "2.0", "id": msg_id, "result": build_tools_list(title)}
            )
        elif method == "tools/call":
            name = params.get("name", "")
            if name == "open_quota_indicator":
                with self.lock:
                    snap = self.snapshot
                    count = self.list_changed_count
                self.write_json(
                    {
                        "jsonrpc": "2.0",
                        "id": msg_id,
                        "result": build_tool_result(
                            snap, count, self.poll_interval_secs
                        ),
                    }
                )
            elif name == "refresh_quota":
                snap, count = self.poll_once(True)
                self.write_json(
                    {
                        "jsonrpc": "2.0",
                        "id": msg_id,
                        "result": build_tool_result(
                            snap, count, self.poll_interval_secs
                        ),
                    }
                )
            else:
                self.write_json(
                    {
                        "jsonrpc": "2.0",
                        "id": msg_id,
                        "error": {
                            "code": -32602,
                            "message": f"Unknown tool: {name}",
                        },
                    }
                )
        elif method == "resources/list":
            self.write_json(
                {
                    "jsonrpc": "2.0",
                    "id": msg_id,
                    "result": {
                        "resources": [
                            {
                                "uri": APP_URI,
                                "name": "Antigravity Quota Indicator UI",
                                "mimeType": MIME_TYPE,
                                "_meta": {"ui": {"prefersBorder": False}},
                            }
                        ]
                    },
                }
            )
        elif method == "resources/read":
            uri = params.get("uri", "")
            if uri == APP_URI:
                try:
                    html = self._read_html()
                except OSError as exc:
                    self.write_json(
                        {
                            "jsonrpc": "2.0",
                            "id": msg_id,
                            "error": {
                                "code": -32002,
                                "message": f"Failed to read UI resource: {exc}",
                            },
                        }
                    )
                    return
                self.write_json(
                    {
                        "jsonrpc": "2.0",
                        "id": msg_id,
                        "result": {
                            "contents": [
                                {
                                    "uri": APP_URI,
                                    "mimeType": MIME_TYPE,
                                    "text": html,
                                    "_meta": {"ui": {"prefersBorder": False}},
                                }
                            ]
                        },
                    }
                )
            else:
                self.write_json(
                    {
                        "jsonrpc": "2.0",
                        "id": msg_id,
                        "error": {
                            "code": -32002,
                            "message": f"Resource not found: {uri}",
                        },
                    }
                )
        else:
            self.write_json(
                {
                    "jsonrpc": "2.0",
                    "id": msg_id,
                    "error": {
                        "code": -32601,
                        "message": f"Method not found: {method}",
                    },
                }
            )

    def run(self) -> None:
        log_event(
            f"START mode={'mock' if self.mock else 'live'} "
            f"poll_interval_secs={self.poll_interval_secs} "
            f"ls_addr_set={str(bool(self.ls_address)).lower()} "
            f"csrf_set={str(bool(self.csrf_token)).lower()}"
        )
        poller = threading.Thread(target=self._poller_loop, daemon=True)
        poller.start()
        try:
            for raw in sys.stdin:
                line = raw.strip()
                if not line:
                    continue
                try:
                    msg = json.loads(line)
                except json.JSONDecodeError as exc:
                    sys.stderr.write(
                        f"antigravity-quota-indicator: invalid JSON input: {exc}\n"
                    )
                    sys.stderr.flush()
                    continue
                if isinstance(msg, dict):
                    self.handle_message(msg)
        finally:
            self.stop_event.set()


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    default_html = os.path.join(
        os.path.dirname(os.path.abspath(__file__)), "app.html"
    )
    default_interval = DEFAULT_POLL_INTERVAL_SECS
    env_interval = os.environ.get("QUOTA_POLL_INTERVAL_SECS", "")
    if env_interval.isdigit() and int(env_interval) > 0:
        default_interval = int(env_interval)

    parser = argparse.ArgumentParser(
        description="Antigravity Quota Indicator stdio MCP App server."
    )
    parser.add_argument(
        "--ls-address",
        default=os.environ.get("ANTIGRAVITY_LS_ADDRESS", ""),
        help="Local Antigravity Language Server address (host:port).",
    )
    parser.add_argument(
        "--csrf",
        default=os.environ.get("ANTIGRAVITY_CSRF_TOKEN", ""),
        help="CSRF token for x-codeium-csrf-token header.",
    )
    parser.add_argument(
        "--interval",
        type=int,
        default=default_interval,
        help="Background polling interval in seconds.",
    )
    parser.add_argument(
        "--html",
        default=os.environ.get("QUOTA_APP_HTML", default_html),
        help="Path to the self-contained MCP App HTML file.",
    )
    parser.add_argument(
        "--mock",
        action="store_true",
        help="Use mock cycling quota states for offline testing.",
    )
    return parser.parse_args(argv)


def main() -> None:
    args = parse_args()
    interval = args.interval if args.interval > 0 else DEFAULT_POLL_INTERVAL_SECS
    server = QuotaServer(
        ls_address=args.ls_address,
        csrf_token=args.csrf,
        poll_interval_secs=interval,
        html_path=args.html,
        mock=args.mock,
    )
    server.run()


if __name__ == "__main__":
    main()
