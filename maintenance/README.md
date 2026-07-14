# Veritasium maintenance tool

The maintenance tool keeps the fork's complete distribution attached to an
exact Bevy release tag. It uses only Python's standard library and `git`.

From the fork checkout:

```sh
python3 maintenance/maintain.py verify
python3 maintenance/maintain.py discover --json
python3 maintenance/maintain.py prepare v0.20.0
python3 maintenance/maintain.py report --output-dir maintenance-artifacts
python3 maintenance/maintain.py promote-plan ../veritasium-candidate-0.20.0
```

`verify` is the CI gate. `discover` is read-only. `prepare` creates an isolated
candidate worktree and stops on any conflict. `promote-plan` only prints the
archive-tag and `--force-with-lease` commands; it never pushes. Promotion must
be performed by a maintainer after the candidate and the parent consumer are
green.

The manifest in `stack.json` is the source of truth for the upstream release,
ordered logical layers, path allowlists, and validation commands. Do not infer
the stack from `trunk~N`.
