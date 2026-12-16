"""Compare offline context retrieval against pinned Rust repository checkouts."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import statistics
import subprocess
import tarfile
import tempfile
import time


PINNED_REVISIONS = {
    "product": "78a6d5dc36b398b19101f5d962fc81bf65683257",
    "serde": "0233d417233589e5429d6235cacdb93d738d543a",
    "tokio": "c0187b1b035d88c25f42d1fc3e60011791ad8196",
    "ripgrep": "3e85c6c148fdce38a99ceeb9d2780dc7b03b4a4f",
    "openai-codex": "74d685f14c11ba00b6e2b53e727348cf23be168d",
}

CASES = [
    (
        "serde",
        "Locate Serde derive AST container representation",
        "serde_derive/src/internals/ast.rs",
    ),
    (
        "serde",
        "Locate Serialize for Vec and slice collections",
        "serde_core/src/ser/impls.rs",
    ),
    (
        "tokio",
        "Locate runtime builder and scheduler configuration",
        "tokio/src/runtime/mod.rs",
    ),
    (
        "tokio",
        "Locate task spawning and JoinHandle APIs",
        "tokio/src/task/mod.rs",
    ),
    (
        "ripgrep",
        "Parse option flags and arguments",
        "crates/core/flags/parse.rs",
    ),
    (
        "ripgrep",
        "Flag definitions default values",
        "crates/core/flags/defs.rs",
    ),
    (
        "openai-codex",
        "Locate session startup and input preparation",
        "core/src/session/startup.rs",
    ),
    (
        "openai-codex",
        "Locate session daemon recovery",
        "core/src/session/daemon_recovery.rs",
    ),
]


def git_environment():
    environment = {
        key: value for key, value in os.environ.items() if not key.startswith("GIT_")
    }
    environment.update(
        {
            "GIT_ATTR_NOSYSTEM": "1",
            "GIT_CONFIG_GLOBAL": os.devnull,
            "GIT_CONFIG_NOSYSTEM": "1",
            "GIT_NO_REPLACE_OBJECTS": "1",
        }
    )
    return environment


def tree_blobs(name, root):
    if not root.is_dir():
        raise ValueError(f"{name} Git root is not a directory")
    result = subprocess.run(
        [
            "git",
            "--no-replace-objects",
            "-C",
            str(root),
            "-c",
            f"core.attributesFile={os.devnull}",
            "ls-tree",
            "-r",
            "-z",
            "--full-tree",
            PINNED_REVISIONS[name],
        ],
        check=False,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        env=git_environment(),
    )
    if result.returncode != 0:
        raise ValueError(f"{name} pinned commit is unavailable in the supplied Git root")

    blobs = {}
    for record in result.stdout.split(b"\0"):
        if not record:
            continue
        metadata, raw_path = record.split(b"\t", 1)
        mode, object_type, object_id = metadata.split()
        if object_type == b"commit" or mode == b"160000":
            raise ValueError(f"{name} pinned tree contains an unsupported submodule")
        if object_type != b"blob":
            raise ValueError(f"{name} pinned tree contains an unsupported object")
        blobs[os.fsdecode(raw_path)] = (mode, object_id.decode("ascii"))
    return blobs


def git_blob_digest(data, object_id):
    algorithm = "sha1" if len(object_id) == 40 else "sha256"
    digest = hashlib.new(algorithm)
    digest.update(f"blob {len(data)}\0".encode("ascii"))
    digest.update(data)
    return digest.hexdigest()


def snapshot_repository(name, root, destination):
    blobs = tree_blobs(name, root)
    destination.mkdir(parents=True)
    with tempfile.TemporaryFile() as archive_file:
        result = subprocess.run(
            [
                "git",
                "--no-replace-objects",
                "-C",
                str(root),
                "-c",
                f"core.attributesFile={os.devnull}",
                "archive",
                "--format=tar",
                PINNED_REVISIONS[name],
            ],
            check=False,
            stdout=archive_file,
            stderr=subprocess.PIPE,
            env=git_environment(),
        )
        if result.returncode != 0:
            raise ValueError(f"{name} pinned commit could not be archived")

        archive_file.seek(0)
        with tarfile.open(fileobj=archive_file, mode="r:") as archive:
            members = archive.getmembers()
            files = [member for member in members if member.isfile() or member.issym()]
            archived_paths = {member.name for member in files}
            if archived_paths != set(blobs):
                raise ValueError(f"{name} archive omitted or added tracked paths")

            for member in files:
                if member.issym():
                    content = os.fsencode(member.linkname)
                else:
                    source = archive.extractfile(member)
                    if source is None:
                        raise ValueError(f"{name} archive contains an unreadable file")
                    content = source.read()
                if git_blob_digest(content, blobs[member.name][1]) != blobs[member.name][1]:
                    raise ValueError(f"{name} archive changed a pinned file")

            archive.extractall(path=destination, filter="data")
    return destination


def invoke(binary, home, workspace, goal, expected, map_mode):
    args = [str(binary), "context", "--workspace", str(workspace), "--goal", goal]
    if map_mode:
        args.append("--repository-map")

    mode = "map" if map_mode else "search"
    started = time.perf_counter_ns()
    try:
        result = subprocess.run(
            args,
            check=False,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            env={"HOME": str(home), "PATH": os.defpath},
            timeout=180,
        )
    except subprocess.TimeoutExpired:
        return {
            "mode": mode,
            "available": False,
            "error": "timeout",
            "elapsed_us": (time.perf_counter_ns() - started) // 1000,
        }
    elapsed_us = (time.perf_counter_ns() - started) // 1000
    if result.returncode != 0:
        stderr = result.stderr.decode("utf-8", errors="replace")
        error = "non_utf8_search_error" if "not valid UTF-8" in stderr else f"exit_{result.returncode}"
        return {"mode": mode, "available": False, "error": error, "elapsed_us": elapsed_us}

    output = json.loads(result.stdout)
    field = "modules" if map_mode else "snippets"
    entries = output[field]
    entry_bytes = len(
        json.dumps(entries, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
    )
    if entry_bytes != output["bytes"]:
        raise ValueError(f"{mode} serialized byte count does not match the CLI counter")

    if map_mode:
        hit = any(
            module.get("conventional_path_candidates")
            and expected in module["conventional_path_candidates"]
            for module in entries
        )
    else:
        hit = any(snippet["path"] == expected for snippet in entries)

    return {
        "mode": mode,
        "available": True,
        "hit": hit,
        "entry_bytes": output["bytes"],
        "result_json_bytes": len(
            json.dumps(output, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
        ),
        "elapsed_us": elapsed_us,
        "stale_skipped": output["stale_skipped"],
        "oversized_skipped": output["oversized_skipped"],
        "truncated": output["truncated"],
        "files_examined": output.get("files_examined", 0),
        "source_bytes_read": output.get("source_bytes_read", 0),
    }


def summarize(runs):
    available = [run for run in runs if run["available"]]
    return {
        "hits": sum(run.get("hit", False) for run in available) if available else None,
        "repeats": len(runs),
        "available_runs": len(available),
        "failed_runs": len(runs) - len(available),
        "errors": sorted({run["error"] for run in runs if not run["available"]}),
        "avg_entry_bytes": round(statistics.mean(run["entry_bytes"] for run in available))
        if available
        else None,
        "avg_result_json_bytes": round(
            statistics.mean(run["result_json_bytes"] for run in available)
        )
        if available
        else None,
        "median_cli_us": round(statistics.median(run["elapsed_us"] for run in runs)),
        "avg_stale_skipped": statistics.mean(run["stale_skipped"] for run in available)
        if available
        else None,
        "avg_oversized_skipped": statistics.mean(
            run["oversized_skipped"] for run in available
        )
        if available
        else None,
        "truncated_runs": sum(run["truncated"] for run in available),
        "avg_files_examined": round(
            statistics.mean(run["files_examined"] for run in available), 1
        )
        if available
        else None,
        "avg_source_bytes_read": round(
            statistics.mean(run["source_bytes_read"] for run in available)
        )
        if available
        else None,
    }


def build_environment(temp_root, product_source):
    cargo = shutil.which("cargo")
    rustc = shutil.which("rustc")
    if cargo is None or rustc is None:
        raise ValueError("cargo and rustc must be available on PATH")

    cargo_home_source = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo"))
    cargo_home = temp_root / "cargo-home"
    cargo_home.mkdir()
    for cache in ("registry", "git"):
        source = cargo_home_source / cache
        if source.exists():
            (cargo_home / cache).symlink_to(source.resolve(), target_is_directory=True)

    home = temp_root / "home"
    home.mkdir()
    environment = {
        "HOME": str(home),
        "CARGO_HOME": str(cargo_home),
        "CARGO_NET_OFFLINE": "true",
        "PATH": os.defpath,
        "RUSTC": rustc,
    }
    rustup_home = Path(os.environ.get("RUSTUP_HOME", Path.home() / ".rustup"))
    if rustup_home.is_dir():
        environment["RUSTUP_HOME"] = str(rustup_home.resolve())

    cargo_version = subprocess.check_output(
        [cargo, "--version"], text=True, env=environment, cwd=product_source
    ).strip()
    rustc_version = subprocess.check_output(
        [rustc, "--version"], text=True, env=environment, cwd=product_source
    ).strip()
    return cargo, rustc, environment, cargo_version, rustc_version


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--product-root", type=Path, required=True)
    parser.add_argument("--target-dir", type=Path, required=True, help="Cargo target directory")
    parser.add_argument("--serde-root", type=Path, required=True)
    parser.add_argument("--tokio-root", type=Path, required=True)
    parser.add_argument("--ripgrep-root", type=Path, required=True)
    parser.add_argument("--codex-root", type=Path, required=True, help="Codex repository root")
    parser.add_argument("--repeats", type=int, default=3)
    args = parser.parse_args()

    if args.repeats < 1:
        parser.error("--repeats must be at least one")
    git_roots = {
        "product": args.product_root.resolve(),
        "serde": args.serde_root.resolve(),
        "tokio": args.tokio_root.resolve(),
        "ripgrep": args.ripgrep_root.resolve(),
        "openai-codex": args.codex_root.resolve(),
    }
    target_dir = args.target_dir.resolve()
    if target_dir.exists() and any(target_dir.iterdir()):
        parser.error("Cargo target directory must be empty")
    if any(
        target_dir == root or target_dir.is_relative_to(root)
        for root in git_roots.values()
    ):
        parser.error("Cargo target directory must be outside all source repositories")

    with tempfile.TemporaryDirectory(prefix="rejentt-context-eval-") as temporary:
        temporary_root = Path(temporary)
        snapshots = {}
        for name, root in git_roots.items():
            try:
                snapshots[name] = snapshot_repository(name, root, temporary_root / name)
            except (OSError, subprocess.CalledProcessError, tarfile.TarError, ValueError) as error:
                parser.error(str(error))

        if target_dir.is_relative_to(temporary_root):
            parser.error("Cargo target directory must be outside the temporary source snapshots")

        product_source = snapshots["product"]
        try:
            cargo, rustc, build_env, cargo_version, rustc_version = build_environment(
                temporary_root, product_source
            )
        except (OSError, subprocess.CalledProcessError, ValueError) as error:
            parser.error(str(error))

        build = subprocess.run(
            [
                cargo,
                "build",
                "--manifest-path",
                str(product_source / "Cargo.toml"),
                "--locked",
                "--offline",
                "--bin",
                "rejentt",
                "--target-dir",
                str(target_dir),
            ],
            check=False,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            env=build_env,
            cwd=product_source,
        )
        if build.returncode != 0:
            parser.error(f"pinned offline cargo build failed with exit code {build.returncode}")

        binary = target_dir / "debug" / "rejentt"
        if not binary.is_file():
            parser.error("Cargo did not produce the expected CLI binary")
        binary_sha256 = hashlib.sha256(binary.read_bytes()).hexdigest()

        workspaces = {name: root for name, root in snapshots.items()}
        workspaces["openai-codex"] = snapshots["openai-codex"] / "codex-rs"
        for name, goal, expected in CASES:
            if not (workspaces[name] / expected).is_file():
                parser.error(f"expected path does not exist in {name}: {expected}")

        context_home = temporary_root / "context-home"
        context_home.mkdir()
        runs = []
        for case_index, (name, goal, expected) in enumerate(CASES):
            for repeat in range(args.repeats):
                modes = (False, True) if (case_index + repeat) % 2 == 0 else (True, False)
                for map_mode in modes:
                    run = invoke(
                        binary,
                        context_home,
                        workspaces[name],
                        goal,
                        expected,
                        map_mode,
                    )
                    run.update(
                        {
                            "repository": name,
                            "goal": goal,
                            "expected_path": expected,
                            "repeat": repeat + 1,
                        }
                    )
                    runs.append(run)

    grouped = {}
    for name, goal, expected in CASES:
        for mode in ("search", "map"):
            selected = [
                run
                for run in runs
                if run["repository"] == name
                and run["goal"] == goal
                and run["expected_path"] == expected
                and run["mode"] == mode
            ]
            grouped[(name, goal, expected, mode)] = summarize(selected)

    summary = []
    for (name, goal, expected, mode), result in grouped.items():
        summary.append(
            {
                "repository": name,
                "goal": goal,
                "expected_path": expected,
                "mode": mode,
                **result,
            }
        )

    output = {
        "provenance": {
            "product_revision": PINNED_REVISIONS["product"],
            "source_revisions": {
                name: revision
                for name, revision in PINNED_REVISIONS.items()
                if name != "product"
            },
            "binary_sha256": binary_sha256,
            "harness_sha256": hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
            "cargo_version": cargo_version,
            "rustc_version": rustc_version,
            "python_version": platform.python_version(),
            "platform": platform.platform(),
            "build_environment": "isolated HOME/CARGO_HOME; cached registry and Git sources only; user Cargo config and build flags unset",
        },
        "repeats": args.repeats,
        "pair_order": "alternated by case and repeat",
        "runs": runs,
        "summary": summary,
    }
    print(json.dumps(output, indent=2, ensure_ascii=False))


if __name__ == "__main__":
    main()
