"""
file     Moqumoqu
time     2026-12-24
author
email
license  MIT License
"""

try:
    import ujson
except ImportError:
    import json as ujson
import requests2


class Moqumoqu:
    """
    note:
        en: 'MOQT publish/subscribe over the local vpl-bridge HTTP endpoint'
    details:
        color: '#C084FC'
        link: https://github.com/supurazako/moqumoqu
        image: ''
        category: Custom
    example: ''
    """

    def __init__(self, host: str = "192.168.1.100", port: int = 9002, token: str = ""):
        """
        label:
            en: '%1 connect bridge %2 port %3 token %4'
        params:
            host:
                name: host
                type: str
                default: '192.168.1.100'
            port:
                name: port
                type: int
                default: '9002'
                field: number
            token:
                name: token
                type: str
                default: ''
        """
        self._base = "http://%s:%d" % (host, int(port))
        self._token = token

    def _headers(self):
        headers = {"Content-Type": "application/json"}
        if self._token:
            headers["Authorization"] = "Bearer " + self._token
        return headers

    def _post(self, path, payload):
        body = ujson.dumps(payload)
        response = requests2.post(
            self._base + path,
            data=body,
            headers=self._headers(),
            timeout=5,
        )
        try:
            status = response.status_code
            text = response.text
        finally:
            response.close()
        if status != 200:
            raise OSError("Moqumoqu bridge error %d: %s" % (status, text))
        return ujson.loads(text)

    def publish(self, namespace: str = "demo", track: str = "chat", text: str = "hello"):
        """
        label:
            en: '%1 publish namespace %2 track %3 text %4'
        params:
            namespace:
                name: namespace
                type: str
                default: 'demo'
            track:
                name: track
                type: str
                default: 'chat'
            text:
                name: text
                type: str
                default: 'hello'
        """
        self._post(
            "/publish",
            {"namespace": namespace, "track": track, "text": text},
        )

    def subscribe(self, namespace: str = "demo", track: str = "chat"):
        """
        label:
            en: '%1 subscribe namespace %2 track %3'
        params:
            namespace:
                name: namespace
                type: str
                default: 'demo'
            track:
                name: track
                type: str
                default: 'chat'
        """
        self._post("/subscribe", {"namespace": namespace, "track": track})

    def receive(self, namespace: str = "demo", track: str = "chat") -> str:
        """
        label:
            en: '%1 receive namespace %2 track %3'
        params:
            namespace:
                name: namespace
                type: str
                default: 'demo'
            track:
                name: track
                type: str
                default: 'chat'
        """
        result = self._post("/poll", {"namespace": namespace, "track": track})
        return "\n".join(result.get("messages", []))

    def event(self, name: str = "button_a", value: str = ""):
        """
        label:
            en: '%1 send event %2 value %3'
        params:
            name:
                name: name
                type: str
                default: 'button_a'
            value:
                name: value
                type: str
                default: ''
        """
        payload = {"name": name}
        if value:
            payload["value"] = value
        self._post("/event", payload)

    def status(self) -> str:
        """
        label:
            en: '%1 bridge status'
        """
        response = requests2.get(
            self._base + "/status", headers=self._headers(), timeout=5
        )
        try:
            status = response.status_code
            text = response.text
        finally:
            response.close()
        if status != 200:
            raise OSError("Moqumoqu bridge error %d: %s" % (status, text))
        return text.strip()
