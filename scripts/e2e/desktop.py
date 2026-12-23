"""Integración de escritorio por el D-Bus privado de la sesión: MPRIS y bandeja.

- `Bus` es un cliente mínimo (jeepney): nombres, propiedades y llamadas.
- `Mpris` envuelve `org.mpris.MediaPlayer2.syncify`, lo mismo que usan las
  teclas multimedia y los applets del escritorio.
- `run_watcher()` hace de StatusNotifierWatcher (lo que en KDE es plasmashell):
  apunta cada icono de bandeja que se registra en un JSON. `Tray` lee las
  propiedades del icono y su menú (com.canonical.dbusmenu) y pulsa entradas
  como lo haría el usuario.

El watcher se lanza como proceso aparte antes que la app
(`python -m e2e.desktop watcher …`): libayatana solo crea el icono si ya hay
un watcher con un host registrado.
"""

from __future__ import annotations

import argparse
import json
import sys
import time
from pathlib import Path
from typing import Any

try:  # dependencia solo de los escenarios de escritorio (scripts/e2e/requirements.in)
    from jeepney import (DBusAddress, HeaderFields, MessageType, Properties, new_error, new_method_call,
                         new_method_return)
    from jeepney.bus_messages import message_bus
    from jeepney.io.blocking import open_dbus_connection
except ImportError:  # el runner importa todos los escenarios aunque no se ejecuten
    open_dbus_connection = None

MPRIS_NAME = "org.mpris.MediaPlayer2.syncify"
MPRIS_PATH = "/org/mpris/MediaPlayer2"
PLAYER = "org.mpris.MediaPlayer2.Player"
WATCHER_NAME = "org.kde.StatusNotifierWatcher"
WATCHER_PATH = "/StatusNotifierWatcher"
ITEM_IFACE = "org.kde.StatusNotifierItem"
DBUSMENU = "com.canonical.dbusmenu"
# Error de libdbusmenu al pulsar un id de un menú que ya se rehízo.
STALE_MENU_ID = "does not refer to a menu item we have"


def _require_jeepney() -> None:
    if open_dbus_connection is None:
        raise RuntimeError("falta jeepney: pip install -r scripts/e2e/requirements.in")


class Bus:
    def __init__(self, address: str) -> None:
        _require_jeepney()
        self.conn = open_dbus_connection(bus=address)

    def close(self) -> None:
        self.conn.close()

    def names(self) -> list[str]:
        return list(self.conn.send_and_get_reply(message_bus.ListNames()).body[0])

    def get(self, name: str, path: str, iface: str, prop: str) -> Any:
        reply = self.conn.send_and_get_reply(Properties(DBusAddress(path, name, iface)).get(prop))
        if reply.header.message_type == MessageType.error:
            raise RuntimeError(f"{iface}.{prop}: {reply.body}")
        return unwrap(reply.body[0])

    def call(self, name: str, path: str, iface: str, method: str, signature: str | None = None, body: tuple = ()) -> tuple:
        msg = new_method_call(DBusAddress(path, name, iface), method, signature, body)
        reply = self.conn.send_and_get_reply(msg)
        if reply.header.message_type == MessageType.error:
            raise RuntimeError(f"{iface}.{method}: {reply.body}")
        return reply.body


def unwrap(value: Any) -> Any:
    """Quita las variantes (firma, valor) de jeepney, recursivamente."""
    if isinstance(value, tuple) and len(value) == 2 and isinstance(value[0], str) and value[0] and \
            all(c in "sibdnqxtuyvoghaa{}()" for c in value[0]):
        return unwrap(value[1])
    if isinstance(value, dict):
        return {k: unwrap(v) for k, v in value.items()}
    if isinstance(value, list):
        return [unwrap(v) for v in value]
    if isinstance(value, tuple):
        return tuple(unwrap(v) for v in value)
    return value


class Mpris:
    def __init__(self, bus: Bus) -> None:
        self.bus = bus

    def present(self) -> bool:
        return MPRIS_NAME in self.bus.names()

    def prop(self, name: str) -> Any:
        return self.bus.get(MPRIS_NAME, MPRIS_PATH, PLAYER, name)

    def status(self) -> str:
        return self.prop("PlaybackStatus")

    def title(self) -> str | None:
        return (self.prop("Metadata") or {}).get("xesam:title")

    def command(self, method: str) -> None:
        self.bus.call(MPRIS_NAME, MPRIS_PATH, PLAYER, method)


# -- bandeja -----------------------------------------------------------------

class Tray:
    """Icono registrado en el watcher falso: propiedades y menú."""

    def __init__(self, bus: Bus, registration: dict) -> None:
        self.bus = bus
        self.name = registration["sender"]
        arg = registration["service"]
        self.path = arg if arg.startswith("/") else "/StatusNotifierItem"
        if not arg.startswith("/"):
            self.name = arg

    def prop(self, name: str) -> Any:
        return self.bus.get(self.name, self.path, ITEM_IFACE, name)

    def menu(self) -> list[dict]:
        """Entradas del menú: [{id, label, enabled, visible, toggle_state}] en orden."""
        menu_path = self.prop("Menu")
        _, layout = self.bus.call(self.name, menu_path, DBUSMENU, "GetLayout", "iias", (0, -1, []))
        items: list[dict] = []

        def walk(node):
            node_id, props, children = node
            props = unwrap(props)
            if node_id != 0 and props.get("type") != "separator":
                items.append({"id": node_id, "label": props.get("label", "").replace("_", ""),
                              "enabled": props.get("enabled", True), "visible": props.get("visible", True),
                              "toggle_state": props.get("toggle-state")})
            for child in children:
                walk(unwrap(child))

        walk(layout)
        return items

    def click(self, label: str, attempts: int = 5) -> dict:
        """Pulsa una entrada por su etiqueta.

        La app rehace el menú cuando cambia su estado (`tray::update_tray_menu`),
        y los ids son nuevos cada vez. Si eso pasa entre leer el menú y pulsar,
        el id leído ya no existe y el clic no llega: se vuelve a leer, lo mismo
        que hace un escritorio al recibir `LayoutUpdated`.
        """
        menu_path = self.prop("Menu")
        for attempt in range(1, attempts + 1):
            items = self.menu()
            item = next((i for i in items if label in i["label"]), None)
            if item is None:
                raise AssertionError(f"no hay entrada «{label}» en el menú de la bandeja: {[i['label'] for i in items]}")
            try:
                self.bus.call(self.name, menu_path, DBUSMENU, "Event", "isvu",
                              (item["id"], "clicked", ("s", ""), int(time.time()) & 0xFFFFFFFF))
                return item
            except RuntimeError as err:
                if STALE_MENU_ID not in str(err) or attempt == attempts:
                    raise
                time.sleep(0.1)
        raise AssertionError("sin intentos")


def wait_registration(path: Path, timeout: float = 15.0) -> dict:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if path.exists():
            data = json.loads(path.read_text(encoding="utf-8") or "[]")
            if data:
                return data[-1]
        time.sleep(0.2)
    raise AssertionError("ningún icono se registró en el StatusNotifierWatcher")


# -- watcher falso ------------------------------------------------------------

def run_watcher(address: str, out: Path) -> None:
    _require_jeepney()
    conn = open_dbus_connection(bus=address)
    reply = conn.send_and_get_reply(message_bus.RequestName(WATCHER_NAME))
    if reply.body[0] != 1:
        raise SystemExit(f"no se pudo tomar {WATCHER_NAME}: {reply.body}")
    items: list[dict] = []
    out.write_text("[]", encoding="utf-8")
    props = {
        "IsStatusNotifierHostRegistered": ("b", True),
        "ProtocolVersion": ("i", 0),
    }
    while True:
        msg = conn.receive()
        if msg.header.message_type != MessageType.method_call:
            continue
        iface = msg.header.fields.get(HeaderFields.interface)
        member = msg.header.fields.get(HeaderFields.member)
        sender = msg.header.fields.get(HeaderFields.sender)
        if member == "RegisterStatusNotifierItem":
            items.append({"sender": sender, "service": msg.body[0], "at": time.time()})
            out.write_text(json.dumps(items), encoding="utf-8")
            conn.send(new_method_return(msg))
        elif member == "RegisterStatusNotifierHost":
            conn.send(new_method_return(msg))
        elif iface == "org.freedesktop.DBus.Properties" and member == "Get":
            name = msg.body[1]
            if name == "RegisteredStatusNotifierItems":
                conn.send(new_method_return(msg, "v", (("as", [i["service"] for i in items]),)))
            elif name in props:
                conn.send(new_method_return(msg, "v", (props[name],)))
            else:
                conn.send(new_error(msg, "org.freedesktop.DBus.Error.UnknownProperty"))
        elif iface == "org.freedesktop.DBus.Properties" and member == "GetAll":
            all_props = {**props, "RegisteredStatusNotifierItems": ("as", [i["service"] for i in items])}
            conn.send(new_method_return(msg, "a{sv}", (all_props,)))
        elif iface == "org.freedesktop.DBus.Introspectable":
            conn.send(new_method_return(msg, "s", ("<node/>",)))
        else:
            conn.send(new_error(msg, "org.freedesktop.DBus.Error.UnknownMethod"))


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="cmd", required=True)
    watcher = sub.add_parser("watcher", help="StatusNotifierWatcher falso")
    watcher.add_argument("--address", required=True)
    watcher.add_argument("--out", type=Path, required=True)
    args = parser.parse_args(argv)
    if args.cmd == "watcher":
        run_watcher(args.address, args.out)
    return 0


if __name__ == "__main__":
    sys.exit(main())
