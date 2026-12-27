"""A minimal PostgreSQL wire client: replays one statement on sqlmetric dev the way a tool sent
it, as a simple query or as a prepared statement with text parameters, and reads dev's outcome."""

from __future__ import annotations

import socket
import struct

from scripts.bi_flows.models import DESCRIBE, NULL, SIMPLE, Outcome, Statement

# The protocol version 3.0 startup code.
PROTOCOL = 196_608


def replayed_outcome(host: str, port: int, statement: Statement) -> Outcome:
    """What dev at `host:port` does with `statement`, on a new connection so no earlier
    statement's session or transaction state carries over."""
    with socket.create_connection((host, port), timeout=120) as connection:
        startup = b"".join(text(part) for part in ("user", "analyst", "database", "sqlmetric"))
        body = struct.pack("!i", PROTOCOL) + startup + b"\0"
        connection.sendall(struct.pack("!i", len(body) + 4) + body)
        refusal = outcome(messages(connection)).error
        if refusal is not None:
            raise ConnectionError(f"dev refused the connection with {refusal}")
        connection.sendall(requests(statement))
        return outcome(messages(connection))


def requests(statement: Statement) -> bytes:
    """The messages sending `statement`: a Query; Parse, Bind, Describe, Execute and Sync for one
    the tool ran; or Parse, Describe of the statement and Sync for one it only described."""
    if statement.step == SIMPLE:
        return message(b"Q", text(statement.sql))
    parse = message(b"P", text("") + text(statement.sql) + struct.pack("!h", 0))
    if statement.step == DESCRIBE:
        return b"".join((parse, message(b"D", b"S" + text("")), message(b"S", b"")))
    values = b"".join(
        struct.pack("!i", -1)
        if value is None
        else struct.pack("!i", len(value.encode())) + value.encode()
        for value in statement.params
    )
    bind = text("") + text("") + struct.pack("!hh", 0, len(statement.params)) + values
    return b"".join(
        (
            parse,
            message(b"B", bind + struct.pack("!h", 0)),
            message(b"D", b"P" + text("")),
            message(b"E", text("") + struct.pack("!i", 0)),
            message(b"S", b""),
        )
    )


def outcome(answer: list[tuple[bytes, bytes]]) -> Outcome:
    """The columns and text rows `answer` holds, or the SQLSTATE and message of its first error."""
    for kind, body in answer:
        if kind == b"E":
            fields = {
                part[:1]: part[1:].decode(errors="replace") for part in body.split(b"\0") if part
            }
            return Outcome(error=fields.get(b"C", ""), message=fields.get(b"M", ""))
    columns: tuple[str, ...] = ()
    rows: list[tuple[str, ...]] = []
    for kind, body in answer:
        if kind == b"T":
            columns = column_names(body)
        elif kind == b"D":
            rows.append(row_values(body))
    return Outcome(columns=columns, rows=tuple(rows))


def column_names(body: bytes) -> tuple[str, ...]:
    """The column names in a RowDescription."""
    (count,) = struct.unpack_from("!h", body)
    offset, names = 2, []
    for _ in range(count):
        end = body.index(b"\0", offset)
        names.append(body[offset:end].decode())
        offset = end + 1 + 18
    return tuple(names)


def row_values(body: bytes) -> tuple[str, ...]:
    """The values in a DataRow as text, a NULL as `\\N`."""
    (count,) = struct.unpack_from("!h", body)
    offset, values = 2, []
    for _ in range(count):
        (length,) = struct.unpack_from("!i", body, offset)
        offset += 4
        if length < 0:
            values.append(NULL)
            continue
        values.append(body[offset : offset + length].decode(errors="replace"))
        offset += length
    return tuple(values)


def messages(connection: socket.socket) -> list[tuple[bytes, bytes]]:
    """The messages dev sends until it is ready for the next query, each as its kind and body."""
    received: list[tuple[bytes, bytes]] = []
    while True:
        head = exactly(connection, 5)
        (length,) = struct.unpack("!i", head[1:])
        received.append((head[:1], exactly(connection, length - 4)))
        if head[:1] == b"Z":
            return received


def exactly(connection: socket.socket, size: int) -> bytes:
    """The next `size` bytes from `connection`."""
    data = b""
    while len(data) < size:
        chunk = connection.recv(size - len(data))
        if not chunk:
            raise ConnectionError("dev closed the connection")
        data += chunk
    return data


def message(kind: bytes, body: bytes) -> bytes:
    """A frontend message of `kind` with `body`."""
    return kind + struct.pack("!i", len(body) + 4) + body


def text(value: str) -> bytes:
    """`value` as a NUL-terminated string."""
    return value.encode() + b"\0"
