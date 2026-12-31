"""Tests for antigravity-quota-indicator MCP App server."""

from __future__ import annotations

import http.server
import json
import os
import subprocess
import sys
import threading
import unittest

REPO_ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, REPO_ROOT)

import server  # noqa: E402


class QuotaLogicTests(unittest.TestCase):
    def test_title_format_and_bucket_order_camel_case(self) -> None:
        payload = {
            "groups": {
                "groups": [
                    {
                        "displayName": "Gemini Models",
                        "buckets": [
                            {
                                "bucketId": "gemini-weekly",
                                "period": "weekly",
                                "remainingRatio": 0.35,
                                "resetTime": "2027-01-10T12:00:00Z",
                                "refreshMessage": "Weekly ok",
                            },
                            {
                                "bucketId": "gemini-5h",
                                "period": "5h",
                                "remainingRatio": 0.90,
                                "resetTime": "2027-01-01T05:00:00Z",
                                "refreshMessage": "5h ok",
                            },
                        ],
                    },
                    {
                        "displayName": "Claude and GPT models",
                        "buckets": [
                            {
                                "bucketId": "3p-weekly",
                                "period": "weekly",
                                "remainingRatio": 0.75,
                                "refreshMessage": "Weekly ok",
                            },
                            {
                                "bucketId": "3p-5h",
                                "period": "5h",
                                "remainingRatio": 0.10,
                                "refreshMessage": "5h low",
                            },
                        ],
                    },
                ]
            }
        }
        snap = server.QuotaSnapshot.from_connect_json(payload)
        self.assertEqual(snap.title, "Quotas: 🟩🟨🟥🟩")
        self.assertEqual(snap.gemini_5h.pip, "🟩")
        self.assertEqual(snap.gemini_weekly.pip, "🟨")
        self.assertGreater(snap.gemini_weekly.reset_time_unix, 0)
        self.assertEqual(snap.other_5h.pip, "🟥")
        self.assertEqual(snap.other_weekly.pip, "🟩")

    def test_flat_groups_and_snake_case_with_seconds_timestamp(self) -> None:
        payload = {
            "groups": [
                {
                    "display_name": "Gemini Models",
                    "buckets": [
                        {
                            "bucket_id": "gemini-weekly",
                            "period": "weekly",
                            "remaining_ratio": 0.15,
                            "reset_time": {"seconds": 1800000000},
                            "refresh_message": "Low weekly",
                        },
                        {
                            "bucket_id": "gemini-5h",
                            "period": "5h",
                            "remaining_ratio": 0.80,
                            "refresh_message": "Active 5h",
                        },
                    ],
                },
                {
                    "display_name": "Claude and GPT models",
                    "buckets": [
                        {
                            "bucket_id": "3p-weekly",
                            "period": "weekly",
                            "remaining_ratio": 0.0,
                            "refresh_message": "Exhausted",
                        },
                        {
                            "bucket_id": "3p-5h",
                            "period": "5h",
                            "remaining_ratio": 1.0,
                            "refresh_message": "Does not apply",
                        },
                    ],
                },
            ]
        }
        snap = server.QuotaSnapshot.from_connect_json(payload)
        self.assertEqual(snap.title, "Quotas: 🟩🟥🟦⬛")
        self.assertEqual(snap.gemini_5h.state, "healthy")
        self.assertEqual(snap.gemini_weekly.state, "low")
        self.assertEqual(snap.gemini_weekly.reset_time_unix, 1800000000)
        self.assertEqual(snap.other_5h.state, "disabled")
        self.assertEqual(snap.other_weekly.state, "exhausted")

    def test_exhausted_weekly_disables_missing_or_full_5h(self) -> None:
        payload = {
            "groups": {
                "groups": [
                    {
                        "displayName": "Gemini Models",
                        "buckets": [
                            {
                                "bucketId": "gemini-weekly",
                                "period": "weekly",
                                "remainingRatio": 0.0,
                            },
                            {
                                "bucketId": "gemini-5h",
                                "period": "5h",
                                "remainingRatio": 1.0,
                            },
                        ],
                    },
                    {
                        "displayName": "Claude and GPT models",
                        "buckets": [
                            {
                                "bucketId": "3p-weekly",
                                "period": "weekly",
                                "remainingRatio": 0.0,
                            }
                        ],
                    },
                ]
            }
        }
        snap = server.QuotaSnapshot.from_connect_json(payload)
        self.assertEqual(snap.title, "Quotas: 🟦⬛🟦⬛")
        self.assertEqual(snap.gemini_5h.state, "disabled")
        self.assertEqual(snap.other_5h.state, "disabled")
        self.assertEqual(
            snap.other_5h.refresh_message,
            "Inactive because weekly quota is exhausted",
        )

    def test_disconnected_uses_white_pips(self) -> None:
        snap = server.QuotaSnapshot.disconnected("connection refused")
        self.assertFalse(snap.connected)
        self.assertEqual(snap.title, "Quotas: ⬜⬜⬜⬜")
        self.assertEqual(snap.gemini_5h.state, "missing")
        self.assertEqual(snap.other_weekly.state, "missing")


class ConnectHttpClientTests(unittest.TestCase):
    def test_connect_http_json_request_and_headers(self) -> None:
        captured: dict[str, object] = {}

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_POST(self) -> None:  # noqa: N802
                captured["path"] = self.path
                captured["csrf"] = self.headers.get("x-codeium-csrf-token")
                captured["proto"] = self.headers.get("Connect-Protocol-Version")
                body = json.dumps(
                    {
                        "groups": {
                            "groups": [
                                {
                                    "displayName": "Gemini Models",
                                    "buckets": [
                                        {
                                            "bucketId": "gemini-5h",
                                            "period": "5h",
                                            "remainingRatio": 0.6,
                                        },
                                        {
                                            "bucketId": "gemini-weekly",
                                            "period": "weekly",
                                            "remainingRatio": 0.4,
                                        },
                                    ],
                                }
                            ]
                        }
                    }
                ).encode("utf-8")
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, format: str, *args: object) -> None:
                return

        httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        port = httpd.server_address[1]
        thread = threading.Thread(target=httpd.serve_forever, daemon=True)
        thread.start()
        try:
            payload = server.fetch_quota_summary(f"127.0.0.1:{port}", "test-token")
            snap = server.QuotaSnapshot.from_connect_json(payload)
            self.assertEqual(captured["path"], server.RPC_PATH)
            self.assertEqual(captured["csrf"], "test-token")
            self.assertEqual(captured["proto"], "1")
            self.assertEqual(snap.title, "Quotas: 🟩🟨🟦⬜")
        finally:
            httpd.shutdown()
            httpd.server_close()


class StdioMcpLifecycleTests(unittest.TestCase):
    def test_stdio_mock_lifecycle_and_list_changed(self) -> None:
        proc = subprocess.Popen(
            [sys.executable, os.path.join(REPO_ROOT, "server.py"), "--mock"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )
        assert proc.stdin is not None and proc.stdout is not None

        def send(obj: dict[str, object]) -> None:
            proc.stdin.write(json.dumps(obj) + "\n")
            proc.stdin.flush()

        def recv() -> dict[str, object]:
            line = proc.stdout.readline()
            self.assertTrue(line, f"Unexpected EOF from server")
            return json.loads(line)

        try:
            send(
                {
                    "jsonrpc": "2.0",
                    "id": 1,
                    "method": "initialize",
                    "params": {
                        "protocolVersion": "2025-11-25",
                        "capabilities": {},
                        "clientInfo": {"name": "test", "version": "0"},
                    },
                }
            )
            init = recv()
            caps = init["result"]["capabilities"]
            self.assertTrue(caps["tools"]["listChanged"])
            self.assertIn("resources", caps)

            send({"jsonrpc": "2.0", "method": "notifications/initialized"})

            send({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})
            tl1 = recv()
            open_tool = next(
                t
                for t in tl1["result"]["tools"]
                if t["name"] == "open_quota_indicator"
            )
            self.assertEqual(open_tool["title"], "Quotas: 🟩🟩🟩🟩")
            eps1 = {
                e["type"]: e["title"]
                for e in open_tool["_meta"]["com.google.antigravity/ui"]["entrypoints"]
            }
            self.assertEqual(
                eps1,
                {"global": "Quotas: 🟩🟩🟩🟩", "aux_pane": "Quotas: 🟩🟩🟩🟩"},
            )

            send(
                {
                    "jsonrpc": "2.0",
                    "id": 3,
                    "method": "resources/read",
                    "params": {"uri": server.APP_URI},
                }
            )
            rr = recv()
            content = rr["result"]["contents"][0]
            self.assertEqual(content["mimeType"], "text/html;profile=mcp-app")
            self.assertIn("ui/initialize", content["text"])

            send(
                {
                    "jsonrpc": "2.0",
                    "id": 4,
                    "method": "tools/call",
                    "params": {"name": "refresh_quota", "arguments": {}},
                }
            )
            m1, m2 = recv(), recv()
            msgs = [m1, m2]
            notif = next(
                m for m in msgs if m.get("method") == "notifications/tools/list_changed"
            )
            resp = next(m for m in msgs if m.get("id") == 4)
            self.assertEqual(notif["method"], "notifications/tools/list_changed")
            self.assertEqual(
                resp["result"]["structuredContent"]["title"], "Quotas: 🟩🟨🟩🟥"
            )

            send({"jsonrpc": "2.0", "id": 5, "method": "tools/list"})
            tl2 = recv()
            open_tool2 = next(
                t
                for t in tl2["result"]["tools"]
                if t["name"] == "open_quota_indicator"
            )
            eps2 = {
                e["type"]: e["title"]
                for e in open_tool2["_meta"]["com.google.antigravity/ui"]["entrypoints"]
            }
            self.assertEqual(
                eps2,
                {"global": "Quotas: 🟩🟨🟩🟥", "aux_pane": "Quotas: 🟩🟨🟩🟥"},
            )
        finally:
            if proc.stdin is not None:
                proc.stdin.close()
            if proc.stdout is not None:
                proc.stdout.close()
            if proc.stderr is not None:
                proc.stderr.close()
            proc.terminate()
            proc.wait(timeout=5)


if __name__ == "__main__":
    unittest.main()
