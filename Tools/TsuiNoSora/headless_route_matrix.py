"""Route input contract helpers for TsuiNoSora native story generation."""

from __future__ import annotations

import hashlib
import json
from dataclasses import dataclass
from pathlib import Path

INPUT_SCHEMA = "roukaku.user_input_sequence.v1"


class RouteMatrixError(RuntimeError):
    pass


@dataclass(frozen=True)
class RouteContract:
    route_id: str
    terminal_id: str
    terminal_route_node_id: str
    choice_ids: tuple[str, ...]
    choice_sequence: tuple[str, ...]
    input_path: Path
    message_count: int
    input_sequence_hash: str


def _json_hash(value: object) -> str:
    encoded = json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":")).encode(
        "utf-8"
    )
    return f"sha256:{hashlib.sha256(encoded).hexdigest()}"


def _input_sequence_hash(rows: list[dict]) -> str:
    digest = hashlib.sha256()
    for row in rows:
        digest.update(
            json.dumps(row, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
        )
        digest.update(b"\n")
    return f"sha256:{digest.hexdigest()}"


def _load_jsonl(path: Path) -> list[dict]:
    try:
        lines = path.read_text(encoding="utf-8").splitlines()
    except OSError as error:
        raise RouteMatrixError("input sequence is unreadable") from error
    rows = []
    for line_number, line in enumerate(lines, start=1):
        if not line.strip():
            continue
        try:
            row = json.loads(line)
        except json.JSONDecodeError as error:
            raise RouteMatrixError(
                f"input sequence has invalid JSON at {path.name}:{line_number}: {error.msg}"
            ) from error
        if not isinstance(row, dict):
            raise RouteMatrixError(f"input sequence row is not an object at {path.name}:{line_number}")
        rows.append(row)
    if not rows:
        raise RouteMatrixError(f"input sequence is empty: {path.name}")
    return rows


def _validate_route_input(
    path: Path,
    route: dict,
    *,
    rows: list[dict] | None = None,
) -> RouteContract:
    route_id = route.get("route_id")
    terminal_id = route.get("terminal_id")
    terminal_route_node_id = route.get("terminal_route_node_id")
    choice_ids = route.get("choice_ids")
    choice_sequence = route.get("choice_sequence")
    if not isinstance(route_id, str) or not route_id.startswith("route.coverage."):
        raise RouteMatrixError("route IR has an invalid route_id")
    if not isinstance(terminal_id, str) or not terminal_id:
        raise RouteMatrixError(f"{route_id} has an invalid terminal_id")
    if terminal_route_node_id != f"state.{terminal_id}":
        raise RouteMatrixError(f"{route_id} has an invalid terminal_route_node_id")
    if not isinstance(choice_ids, list) or not all(isinstance(item, str) for item in choice_ids):
        raise RouteMatrixError(f"{route_id} has an invalid choice signature")
    if len(choice_ids) != len(set(choice_ids)):
        raise RouteMatrixError(f"{route_id} has duplicate choice ids")
    if (
        not isinstance(choice_sequence, list)
        or not all(isinstance(item, str) for item in choice_sequence)
        or list(dict.fromkeys(choice_sequence)) != choice_ids
    ):
        raise RouteMatrixError(f"{route_id} has an invalid ordered choice sequence")

    rows = _load_jsonl(path) if rows is None else rows
    expected_session = f"tsui.{route_id}"
    for expected_sequence, row in enumerate(rows, start=1):
        if row.get("schema") != INPUT_SCHEMA:
            raise RouteMatrixError(f"{route_id} input row has an invalid schema")
        if row.get("session") != expected_session:
            raise RouteMatrixError(f"{route_id} input rows do not share the expected session")
        if row.get("sequence") != expected_sequence:
            raise RouteMatrixError(f"{route_id} input sequence is not contiguous")

    events = [row.get("event") for row in rows]
    expected_terminal_hash = _json_hash([terminal_route_node_id])
    terminal_flag_evidence = any(
        isinstance(event, dict)
        and event.get("type") == "await"
        and event.get("observation")
        == {
            "kind": "equals",
            "key": "vn.route_terminal",
            "value_hash": _json_hash(True),
        }
        and event.get("continue_at_match") is True
        for event in events
    )
    terminal_evidence = any(
        isinstance(event, dict)
        and event.get("type") == "await"
        and event.get("observation")
        == {
            "kind": "equals",
            "key": "vn.terminal_routes",
            "value_hash": expected_terminal_hash,
        }
        and event.get("continue_at_match") is True
        for event in events
    )
    if not terminal_evidence:
        raise RouteMatrixError(f"{route_id} does not assert its terminal route observation")
    if not terminal_flag_evidence:
        raise RouteMatrixError(f"{route_id} does not assert a completed terminal route state")
    if events[-2] != {"type": "checkpoint", "id": f"checkpoint.{route_id}"}:
        raise RouteMatrixError(f"{route_id} does not end at its required checkpoint")
    if events[-1] != {"type": "shutdown"}:
        raise RouteMatrixError(f"{route_id} does not end with shutdown")
    return RouteContract(
        route_id,
        terminal_id,
        terminal_route_node_id,
        tuple(choice_ids),
        tuple(choice_sequence),
        path,
        len(rows),
        _input_sequence_hash(rows),
    )
