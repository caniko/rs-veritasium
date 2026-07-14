#!/usr/bin/env python3
"""Deterministic Veritasium release maintenance.

The normal path uses only Python's standard library and git.  It deliberately
does not resolve conflicts, edit source files, or call an LLM.  A candidate
with a semantic conflict is left in an inspectable worktree and classified for
human review.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import subprocess
import sys
import urllib.request
from pathlib import Path
from typing import Any, Iterable


ROOT = Path(__file__).resolve().parents[1]
MANIFEST_PATH = ROOT / "maintenance" / "stack.json"
RELEASES_URL = os.environ.get(
    "VERITASIUM_RELEASES_URL",
    "https://api.github.com/repos/bevyengine/bevy/releases?per_page=30",
)
SEMVER = re.compile(r"^v(\d+)\.(\d+)\.(\d+)$")
CONFLICT_MARKER = re.compile(r"^(<<<<<<<|=======|>>>>>>>)( |$)", re.MULTILINE)


class MaintenanceError(RuntimeError):
    """A deterministic precondition or validation failed."""


def git(*args: str, cwd: Path = ROOT, check: bool = True) -> str:
    proc = subprocess.run(
        ["git", *args],
        cwd=cwd,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    if check and proc.returncode:
        detail = proc.stderr.strip() or proc.stdout.strip()
        raise MaintenanceError(f"git {' '.join(args)} failed: {detail}")
    if proc.returncode and not check:
        return proc.stdout
    return proc.stdout.strip()


def load_manifest(path: Path = MANIFEST_PATH) -> dict[str, Any]:
    try:
        manifest = json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError as exc:
        raise MaintenanceError(f"missing maintenance manifest: {path}") from exc
    except json.JSONDecodeError as exc:
        raise MaintenanceError(f"invalid maintenance manifest: {exc}") from exc
    if manifest.get("schema") != 1:
        raise MaintenanceError("unsupported maintenance manifest schema")
    if not manifest.get("layers"):
        raise MaintenanceError("maintenance manifest has no layers")
    return manifest


def version(tag: str) -> tuple[int, int, int]:
    match = SEMVER.fullmatch(tag)
    if not match:
        raise MaintenanceError(f"not a stable Bevy release tag: {tag}")
    return tuple(int(part) for part in match.groups())


def current_head(manifest: dict[str, Any]) -> str:
    return git("rev-parse", manifest["branch"])


def base_commit(manifest: dict[str, Any], tag: str | None = None) -> str:
    selected = tag or manifest["upstream"]["tag"]
    return git("rev-parse", f"{selected}^{{commit}}")


def dirty_paths(cwd: Path = ROOT) -> list[str]:
    return [line for line in git("status", "--porcelain", cwd=cwd).splitlines() if line]


def ensure_clean(cwd: Path = ROOT, allow_dirty: bool = False) -> None:
    if not allow_dirty and dirty_paths(cwd):
        raise MaintenanceError(
            "worktree is dirty; commit or move changes before maintenance: "
            + ", ".join(dirty_paths(cwd))
        )


def commit_rows(base: str, head: str, cwd: Path = ROOT) -> list[tuple[str, list[str]]]:
    raw = git("rev-list", "--reverse", "--parents", f"{base}..{head}", cwd=cwd)
    rows: list[tuple[str, list[str]]] = []
    for line in raw.splitlines():
        parts = line.split()
        if len(parts) != 2:
            raise MaintenanceError(
                f"non-linear fork history at {parts[0] if parts else '<empty>'}; "
                "resolve the history before promotion"
            )
        rows.append((parts[0], parts[1:]))
    if not rows:
        raise MaintenanceError(f"no fork-owned commits found above upstream base {base}")
    return rows


def commit_subject(commit: str, cwd: Path = ROOT) -> str:
    return git("show", "-s", "--format=%s", commit, cwd=cwd)


def commit_body(commit: str, cwd: Path = ROOT) -> str:
    return git("show", "-s", "--format=%B", commit, cwd=cwd)


def commit_files(commit: str, cwd: Path = ROOT) -> list[str]:
    output = git("diff-tree", "--no-commit-id", "--name-only", "-r", commit, cwd=cwd)
    return [line for line in output.splitlines() if line]


def trailer_values(commit: str, cwd: Path = ROOT) -> set[str]:
    values: set[str] = set()
    for line in commit_body(commit, cwd=cwd).splitlines():
        match = re.match(r"^Veritasium-Layer:\s*(\S+)\s*$", line)
        if match:
            values.add(match.group(1))
    return values


def path_matches(path: str, prefix: str) -> bool:
    if prefix.endswith("/"):
        return path.startswith(prefix)
    return path == prefix or path.startswith(prefix)


def selector_matches(selector: dict[str, str], commit: str, files: list[str], cwd: Path) -> bool:
    kind = selector["kind"]
    value = selector["value"]
    if kind == "commit":
        return commit == value or commit.startswith(value)
    if kind == "trailer":
        return value in trailer_values(commit, cwd=cwd)
    if kind == "subject-prefix":
        return commit_subject(commit, cwd=cwd).startswith(value)
    if kind == "path-prefix":
        return any(path_matches(path, value) for path in files)
    raise MaintenanceError(f"unknown selector kind: {kind}")


def layer_matches(layer: dict[str, Any], commit: str, files: list[str], cwd: Path) -> bool:
    return any(selector_matches(selector, commit, files, cwd) for selector in layer["selectors"])


def classify_commit(
    commit: str, manifest: dict[str, Any], cwd: Path = ROOT
) -> tuple[dict[str, Any], list[str]]:
    files = commit_files(commit, cwd=cwd)
    matches = [
        layer for layer in manifest["layers"] if layer_matches(layer, commit, files, cwd)
    ]
    if not matches:
        raise MaintenanceError(
            f"undeclared fork commit {commit} ({commit_subject(commit, cwd=cwd)}); "
            "add a reviewed layer selector before promotion"
        )
    if len(matches) > 1:
        ids = ", ".join(layer["id"] for layer in matches)
        raise MaintenanceError(f"commit {commit} matches multiple layers: {ids}")
    layer = matches[0]
    invalid = [
        path
        for path in files
        if not any(path_matches(path, prefix) for prefix in layer["paths"])
    ]
    if invalid:
        raise MaintenanceError(
            f"commit {commit} ({layer['id']}) touches paths outside its allowlist: "
            + ", ".join(invalid)
        )
    return layer, files


def verify(
    manifest: dict[str, Any],
    *,
    cwd: Path = ROOT,
    head: str | None = None,
    base_tag: str | None = None,
    allow_dirty: bool = False,
) -> dict[str, Any]:
    ensure_clean(cwd, allow_dirty=allow_dirty)
    selected_tag = base_tag or manifest["upstream"]["tag"]
    if selected_tag in {"main", "master", "trunk"}:
        raise MaintenanceError("fork base must be a release tag, never an upstream branch")
    selected_version = version(selected_tag)
    selected_base = base_commit(manifest, selected_tag)
    expected_base = manifest["upstream"].get("commit")
    if base_tag is None and expected_base and selected_base != expected_base:
        raise MaintenanceError(
            f"manifest base SHA mismatch: {selected_tag} resolves to {selected_base}, "
            f"manifest records {expected_base}"
        )
    selected_head = git("rev-parse", head or manifest["branch"], cwd=cwd)
    proc = subprocess.run(
        ["git", "merge-base", "--is-ancestor", selected_base, selected_head],
        cwd=cwd,
    )
    if proc.returncode:
        raise MaintenanceError(f"{selected_head} is not based on {selected_tag}")
    rows = commit_rows(selected_base, selected_head, cwd=cwd)
    seen_required: set[str] = set()
    classified: list[dict[str, Any]] = []
    for commit, _parents in rows:
        layer, files = classify_commit(commit, manifest, cwd=cwd)
        seen_required.add(layer["id"])
        classified.append(
            {
                "commit": commit,
                "subject": commit_subject(commit, cwd=cwd),
                "layer": layer["id"],
                "kind": layer["kind"],
                "files": files,
            }
        )
    missing = [
        layer["id"]
        for layer in manifest["layers"]
        if layer.get("required", False) and layer["id"] not in seen_required
    ]
    if missing:
        raise MaintenanceError("required fork layers are missing: " + ", ".join(missing))
    markers = []
    changed_files = sorted({path for item in classified for path in item["files"]})
    for relative in changed_files:
        path = cwd / relative
        try:
            text = path.read_text(encoding="utf-8")
        except (UnicodeDecodeError, OSError):
            continue
        if CONFLICT_MARKER.search(text):
            markers.append(relative)
    if markers:
        raise MaintenanceError("conflict markers remain in: " + ", ".join(markers))
    return {
        "state": "green",
        "base": {"tag": selected_tag, "version": selected_version, "commit": selected_base},
        "head": selected_head,
        "commits": classified,
        "layers": sorted(seen_required),
    }


def fetch_releases(url: str = RELEASES_URL) -> list[dict[str, Any]]:
    request = urllib.request.Request(
        url,
        headers={"Accept": "application/vnd.github+json", "User-Agent": "veritasium-maintain"},
    )
    try:
        with urllib.request.urlopen(request, timeout=20) as response:
            payload = json.loads(response.read().decode("utf-8"))
    except Exception as exc:  # noqa: BLE001 - turn network errors into one clear CLI error
        raise MaintenanceError(f"release discovery failed: {exc}") from exc
    if not isinstance(payload, list):
        raise MaintenanceError("release API returned an unexpected payload")
    return payload


def discover(manifest: dict[str, Any], *, url: str = RELEASES_URL) -> dict[str, Any]:
    current_tag = manifest["upstream"]["tag"]
    current_version = version(current_tag)
    candidates = []
    for release in fetch_releases(url):
        tag = release.get("tag_name")
        if not isinstance(tag, str) or release.get("draft") or release.get("prerelease"):
            continue
        try:
            parsed = version(tag)
        except MaintenanceError:
            continue
        candidates.append((parsed, tag, release))
    if not candidates:
        raise MaintenanceError("release API returned no stable Bevy releases")
    parsed, tag, release = max(candidates)
    return {
        "state": "release-detected" if parsed > current_version else "up-to-date",
        "current": {"tag": current_tag, "version": current_version},
        "latest": {
            "tag": tag,
            "version": parsed,
            "published_at": release.get("published_at"),
            "url": release.get("html_url"),
        },
        "update_available": parsed > current_version,
    }


def write_json(path: Path, value: Any) -> None:
    path.write_text(json.dumps(value, indent=2, sort_keys=False) + "\n", encoding="utf-8")


def replay_commit(worktree: Path, commit: str, layer_id: str) -> None:
    git("cherry-pick", "--no-commit", "-x", commit, cwd=worktree)
    git(
        "commit",
        "-C",
        commit,
        "--trailer",
        f"Veritasium-Layer: {layer_id}",
        "--no-verify",
        cwd=worktree,
    )


def prepare(manifest: dict[str, Any], tag: str, *, keep_worktree: bool = True) -> dict[str, Any]:
    ensure_clean(ROOT)
    target_version = version(tag)
    current_version = version(manifest["upstream"]["tag"])
    if target_version <= current_version:
        raise MaintenanceError(f"target {tag} is not newer than {manifest['upstream']['tag']}")
    git("fetch", manifest["upstream"]["remote"], tag)
    target_base = base_commit(manifest, tag)
    current_base = base_commit(manifest)
    old_head = current_head(manifest)
    rows = commit_rows(current_base, old_head)
    worktree = ROOT.parent / f"veritasium-candidate-{tag.lstrip('v')}"
    if worktree.exists():
        raise MaintenanceError(f"candidate worktree already exists: {worktree}")
    git("worktree", "add", "--detach", str(worktree), target_base)
    try:
        for commit, _parents in rows:
            layer, _files = classify_commit(commit, manifest)
            replay_commit(worktree, commit, layer["id"])
        candidate_manifest = load_manifest(worktree / "maintenance" / "stack.json")
        candidate_manifest["upstream"]["tag"] = tag
        candidate_manifest["upstream"]["commit"] = target_base
        write_json(worktree / "maintenance" / "stack.json", candidate_manifest)
        git(
            "add",
            "maintenance/stack.json",
            cwd=worktree,
        )
        git(
            "commit",
            "-m",
            f"chore: record Bevy {tag} as the fork base",
            "--trailer",
            "Veritasium-Layer: maintenance-tool-v1",
            "--no-verify",
            cwd=worktree,
        )
        result = verify(candidate_manifest, cwd=worktree, head="HEAD")
        result["candidate"] = {"path": str(worktree), "tag": tag}
        return result
    except Exception:
        if not keep_worktree:
            git("worktree", "remove", "--force", str(worktree), cwd=ROOT)
        raise


def markdown_report(result: dict[str, Any]) -> str:
    lines = [
        "# Veritasium maintenance result",
        "",
        f"- State: `{result.get('state', 'unknown')}`",
        f"- Base: `{result.get('base', {}).get('tag', 'unknown')}`",
        f"- Base SHA: `{result.get('base', {}).get('commit', 'unknown')}`",
        f"- Head: `{result.get('head', 'unknown')}`",
        "",
        "## Replay",
        "",
        "| Commit | Layer | Kind | Subject |",
        "|---|---|---|---|",
    ]
    for item in result.get("commits", []):
        subject = item["subject"].replace("|", "\\|")
        lines.append(
            f"| `{item['commit'][:12]}` | `{item['layer']}` | "
            f"`{item['kind']}` | {subject} |"
        )
    if result.get("error"):
        lines.extend(["", "## Error", "", f"```text\n{result['error']}\n```"])
    return "\n".join(lines) + "\n"


def write_report(result: dict[str, Any], output_dir: Path) -> None:
    output_dir.mkdir(parents=True, exist_ok=True)
    write_json(output_dir / "maintenance-result.json", result)
    (output_dir / "maintenance-report.md").write_text(
        markdown_report(result), encoding="utf-8"
    )


def promote_plan(manifest: dict[str, Any], candidate: Path) -> dict[str, Any]:
    candidate_manifest = load_manifest(candidate / "maintenance" / "stack.json")
    result = verify(candidate_manifest, cwd=candidate, head="HEAD")
    old_head = current_head(manifest)
    old_tag = manifest["upstream"]["tag"].lstrip("v")
    archive_tag = manifest["archive_tag"].format(version=old_tag)
    if git("rev-parse", "--verify", archive_tag, cwd=ROOT, check=False):
        raise MaintenanceError(f"archive tag already exists locally: {archive_tag}")
    candidate_head = result["head"]
    result["promotion"] = {
        "old_head": old_head,
        "candidate_head": candidate_head,
        "archive_tag": archive_tag,
        "commands": [
            f"git tag -a {archive_tag} {old_head} -m 'Archive Bevy {old_tag} distribution'",
            f"git push origin {archive_tag}",
            f"git push origin {candidate_head}:refs/heads/{manifest['branch']} "
            f"--force-with-lease=refs/heads/{manifest['branch']}:{old_head}",
        ],
    }
    return result


def parser() -> argparse.ArgumentParser:
    root = argparse.ArgumentParser(description=__doc__)
    sub = root.add_subparsers(dest="command", required=True)
    verify_parser = sub.add_parser("verify", help="verify the complete fork stack")
    verify_parser.add_argument("--head", help="ref or SHA to verify instead of trunk")
    verify_parser.add_argument("--base", help="release tag to use for a candidate")
    verify_parser.add_argument("--allow-dirty", action="store_true")
    verify_parser.add_argument("--json", action="store_true")
    discover_parser = sub.add_parser("discover", help="find the newest stable Bevy release")
    discover_parser.add_argument("--url", default=RELEASES_URL)
    discover_parser.add_argument("--json", action="store_true")
    prepare_parser = sub.add_parser("prepare", help="replay the stack onto a release tag")
    prepare_parser.add_argument("tag", help="stable Bevy release tag, e.g. v0.20.0")
    prepare_parser.add_argument("--remove-on-error", action="store_true")
    report_parser = sub.add_parser("report", help="write a structured verification report")
    report_parser.add_argument("--output-dir", default="maintenance-artifacts")
    report_parser.add_argument("--head", help="ref or SHA to verify instead of trunk")
    report_parser.add_argument("--base", help="release tag to use for a candidate")
    report_parser.add_argument("--allow-dirty", action="store_true")
    promote_parser = sub.add_parser(
        "promote-plan", help="show the archive and force-with-lease promotion plan"
    )
    promote_parser.add_argument("candidate", type=Path)
    return root


def main(argv: Iterable[str] | None = None) -> int:
    args = parser().parse_args(list(argv) if argv is not None else None)
    try:
        manifest = load_manifest()
        if args.command == "verify":
            result = verify(
                manifest,
                head=args.head,
                base_tag=args.base,
                allow_dirty=args.allow_dirty,
            )
            print(json.dumps(result, indent=2) if args.json else f"green: {result['head']} ({len(result['commits'])} fork commits)")
        elif args.command == "discover":
            result = discover(manifest, url=args.url)
            print(json.dumps(result, indent=2) if args.json else f"{result['state']}: {result['latest']['tag']}")
        elif args.command == "prepare":
            result = prepare(manifest, args.tag, keep_worktree=not args.remove_on_error)
            print(json.dumps(result, indent=2))
        elif args.command == "report":
            try:
                result = verify(
                    manifest,
                    head=args.head,
                    base_tag=args.base,
                    allow_dirty=args.allow_dirty,
                )
            except MaintenanceError as exc:
                result = {"state": "blocked", "error": str(exc)}
                write_report(result, Path(args.output_dir))
                print(json.dumps(result, indent=2))
                return 2
            write_report(result, Path(args.output_dir))
            print(json.dumps(result, indent=2))
        elif args.command == "promote-plan":
            result = promote_plan(manifest, args.candidate.resolve())
            print(json.dumps(result, indent=2))
        return 0
    except MaintenanceError as exc:
        print(f"maintenance blocked: {exc}", file=sys.stderr)
        return 2
    except subprocess.CalledProcessError as exc:
        print(f"maintenance command failed: {exc}", file=sys.stderr)
        return 3


if __name__ == "__main__":
    raise SystemExit(main())
