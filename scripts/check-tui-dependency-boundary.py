"""Verify the headless and native renderer dependency graphs for this host."""
import os
from pathlib import Path
import subprocess


ROOT = Path(__file__).resolve().parents[1]


def packages(manifest, package, *feature_args):
    graph = subprocess.run(
        [
            "cargo",
            "tree",
            "--locked",
            "--manifest-path",
            str(ROOT / manifest),
            "--package",
            package,
            "--edges",
            "normal,build",
            "--prefix",
            "none",
            "--format",
            "{p}",
            "--color",
            "never",
            *feature_args,
        ],
        check=True,
        stdout=subprocess.PIPE,
        text=True,
        encoding="utf-8",
    ).stdout
    return {line.split(maxsplit=1)[0] for line in graph.splitlines() if line.strip()}


def main():
    def removed_graph(name):
        return name == "ratatui" or name.startswith("ratatui-")

    def windows_input(name):
        return name == "crossterm" or name.startswith("crossterm_")

    def native(name):
        return name == "opentui" or name.startswith("opentui-")

    for features in ((), ("--all-features",)):
        cli = packages("Cargo.toml", "rejentt", *features)
        if "rejentt" not in cli or any(removed_graph(n) or windows_input(n) or native(n) for n in cli):
            raise SystemExit("The root CLI and App Server must stay renderer-free")

    shell = packages("examples/opentui-shell/Cargo.toml", "rejentt-opentui-shell",
                     "--features", "runtime-host")
    if "opentui" not in shell or any(removed_graph(n) for n in shell):
        raise SystemExit("The TUI companion must use OpenTUI without Ratatui")
    if (os.name == "nt") != ("crossterm" in shell):
        raise SystemExit("Only the Windows companion may link the Crossterm keyboard decoder")
    print("CLI is renderer-free; companion uses OpenTUI and only Windows uses the input decoder.")


if __name__ == "__main__":
    main()
