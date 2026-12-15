#!/usr/bin/env python3
"""Drive the Brainz avatar's Dot inbox with local, synthetic work only."""

import argparse
import json
import os
import tempfile
import time
import uuid
from datetime import datetime, timezone
from pathlib import Path


def timestamp():
    return datetime.now(timezone.utc).isoformat(timespec="milliseconds")


def check_demo(snapshot):
    if snapshot.exists():
        previous = json.loads(snapshot.read_text())
        if previous.get("mode") != "demo" or previous.get("version") != 1:
            raise SystemExit("Refusing to replace a non-demo or unsupported inbox.")
        return previous


def write_snapshot(root, items):
    root.mkdir(mode=0o700, parents=True, exist_ok=True)
    with tempfile.NamedTemporaryFile(mode="w", dir=root, delete=False) as output:
        temporary = Path(output.name)
        json.dump({"version": 1, "mode": "demo", "heartbeat_at": timestamp(), "items": list(items.values())}, output)
    try:
        check_demo(root / "inbox.json")
        os.replace(temporary, root / "inbox.json")
    finally:
        temporary.unlink(missing_ok=True)


def initial_items():
    items = {}
    for project, title, worker, status, milestone in [
        ("growth", "Planning follow-ups", "Meeting follow-up", "working", "Found two promises. Checking what’s already done."),
        ("global-agent", "Onboarding brief", "Ticket draft", "needs_you", "The draft is ready. Choose the target project."),
        ("brainz", "Review shortcuts", "Keyboard review", "working", "Checked the sample key map. Found two conflicts."),
        ("global-agent", "Rollout checklist", "Planning", "working", "Grouped sample issues by rollout date."),
        ("growth", "Welcome screen", "Research", "ready", "Try a short checklist first. A guided tour takes longer, and a blank screen gives too little direction."),
    ]:
        task_id = str(uuid.uuid4())
        items[task_id] = {
            "id": task_id, "project_id": project, "title": title, "worker": worker, "status": status,
            "milestone": milestone, "updated_at": timestamp(),
        }
        if status == "needs_you":
            items[task_id].update(
                decision="Which rollout date should the brief use?",
                reason="The date determines which steps go into the first release.",
            )
    return items


def apply(items, request):
    if request.get("version") != 1:
        return
    action = request["action"]
    task_id = request["id"] if action == "start" else request.get("task_id")
    if action == "start":
        if task_id in items:
            return
        items[task_id] = {
            "id": task_id, "title": request["instruction"][:100],
            "worker": "Demo worker", "project_id": request.get("project_id"), "status": "working",
            "milestone": "Read the request. Preparing a sample result.",
            "updated_at": timestamp(),
        }
    elif task_id in items and items[task_id]["status"] in {"queued", "working", "needs_you"}:
        if action == "steer":
            items[task_id].update(status="working", milestone="Direction received. Updating sample work.")
        elif action == "stop":
            items[task_id].update(status="stopped", milestone="Sample worker stopped.")
        else:
            return
        items[task_id]["updated_at"] = timestamp()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", required=True, type=Path, help="Brainz application data directory plus /dot-work")
    args = parser.parse_args()
    root = args.root
    snapshot = root / "inbox.json"
    previous = check_demo(snapshot)
    if previous:
        items = {item["id"]: item for item in previous["items"]}
    else:
        items = initial_items()
    write_snapshot(root, items)
    print("Demo inbox ready. Open the Brainz avatar and expand Dot work.", flush=True)
    scheduled = {
        task_id: time.monotonic() + 30
        for task_id, item in items.items()
        if item.get("worker") == "Demo worker" and item["status"] == "working"
    }
    last_write = time.monotonic()
    while True:
        changed = False
        processed = []
        for pending in sorted((root / "demo-outbox").glob("*.json"), key=lambda file: file.stat().st_mtime_ns):
            request = json.loads(pending.read_text())
            if request.get("version") != 1:
                continue
            apply(items, request)
            task_id = request["id"] if request["action"] == "start" else request.get("task_id")
            if items.get(task_id, {}).get("status") == "working":
                scheduled[task_id] = time.monotonic() + 30
            processed.append(pending)
            changed = True
        for task_id, due in list(scheduled.items()):
            if time.monotonic() >= due:
                del scheduled[task_id]
                if items[task_id]["status"] == "working":
                    items[task_id].update(status="ready", milestone="Sample result is ready. No external actions were taken.", updated_at=timestamp())
                    changed = True
        if changed or time.monotonic() - last_write >= 10:
            last_write = time.monotonic()
            write_snapshot(root, items)
            for pending in processed:
                pending.unlink()
        time.sleep(0.4)


if __name__ == "__main__":
    main()
