"""A JSON client for Metabase's and Superset's HTTP APIs."""

from __future__ import annotations

import http.cookiejar
import json
import time
import urllib.error
import urllib.request
from typing import Any


class Api:
    """Calls the API at `base`, keeping its cookies and sending `headers` with each call."""

    def __init__(self, base: str) -> None:
        self.base = base.rstrip("/")
        self.headers: dict[str, str] = {}
        self.opener = urllib.request.build_opener(
            urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar())
        )

    def call(self, method: str, path: str, body: object = None) -> tuple[int, Any]:
        """The status and the JSON (else the text) the API answers `method path` with."""
        data = None if body is None else json.dumps(body).encode()
        headers = {"Content-Type": "application/json", "Referer": self.base, **self.headers}
        request = urllib.request.Request(self.base + path, data, headers, method=method)
        try:
            with self.opener.open(request, timeout=300) as response:
                return response.status, parsed(response.read())
        except urllib.error.HTTPError as error:
            return error.code, parsed(error.read())

    def expect(self, method: str, path: str, body: object = None) -> Any:
        """The JSON the API answers `method path` with; raises when it answers with an error."""
        status, answer = self.call(method, path, body)
        if status >= 300:
            raise RuntimeError(f"{method} {path} answered {status}: {str(answer)[:1000]}")
        return answer

    def wait_for(self, path: str, seconds: int) -> None:
        """Wait until `path` answers 200, for at most `seconds`."""
        deadline = time.monotonic() + seconds
        while True:
            try:
                if self.call("GET", path)[0] == 200:
                    return
            except OSError:
                pass
            if time.monotonic() > deadline:
                raise TimeoutError(f"{self.base}{path} did not answer within {seconds} seconds")
            time.sleep(5)


def parsed(raw: bytes) -> Any:
    """`raw` as JSON, or as text when it is not JSON."""
    try:
        return json.loads(raw)
    except ValueError:
        return raw.decode(errors="replace")
