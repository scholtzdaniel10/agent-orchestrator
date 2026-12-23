# Rattle toolchain smoke test: passed

22 Dec 2026, Windows 11 laptop (i7-13620H), WSL2 distro `cms-sandbox` (Ubuntu 24.04, kernel 6.6.87.2, 16 threads, 15 GiB RAM).

## Toolchain
- Release: mikamika06/rattleup `rattle-3237c1496`, asset `rattle-x86_64-linux.tar.gz` (unofficial build)
- Upstream commit: `3237c1496bb7566637d2bacf51c67d8c984d4e56`
- Archive SHA-256: `fd8940895869c128ae6f43b01366ef292168f139a247633582601b729179fcca` (matches the brief and the release's checksum file)
- Compiler SHA-256: `f33002fbf311d44a0c1d4df229dbcbed5bdb06e401a992fb12f615fdc35747e0` (the other two candidate releases publish the same hash)
- Installed at `~/rattlr/toolchain/rattle-x86_64-linux` in `cms-sandbox`. Download took 279 s; 3.7 GB unpacked.

Chosen because it includes recorded proofs of the standard library. The rattle-toolchain release notes put a cold library proof at about 17 GB of RAM, more than WSL has here. The Abreto build has no cached proofs.

## Results
Every build used an empty per-program proof cache. Times are from the last full run. Memory is the largest single process.

| Program | Expected | Result | Time | Peak memory |
|---|---|---|---|---|
| hello (3 runs) | verifies, exit 0 | as expected | 8.4 to 13.1 s | 1.15 GiB |
| width, has contracts (3 runs) | verifies, exit 6 | as expected | 6.6 to 9.2 s | 0.89 GiB |
| width with a handwritten proof | verifies, exit 6 | as expected | 17.2 s | 0.88 GiB |
| wrong contract | refused | refused | 2.3 s | 0.59 GiB |
| wrong code | refused | refused | 5.6 s | 0.59 GiB |
| `requires` removed | refused | refused | 5.7 s | 0.59 GiB |
| proof with a hole `?` | refused | refused | 5.8 s | 0.64 GiB |
| proof using its own axiom | refused | refused | 8.2 s | 0.63 GiB |
| endless loop, false contract | verifies, never finishes | as expected | 17.8 s | 0.89 GiB |
| same loop with `#![total]` | refused | refused | 2.7 s | 0.56 GiB |

The very first build took 25.3 s. Logs: `~/rattlr/logs/` in the distro. Rerun with `smoke.sh`.

## Changes needed to the verdict rules
1. **Require `#![total]` in every template, and also run each program against tests with a timeout.** A function that never returns verifies against a false contract. Even a total program can verify and then abort by overflowing its stack, per upstream's threat model, so the run is needed as well.
2. **Replace "recheck with `--no-cache`".** That flag belongs to `antt check`; the `rattle` command has no such option. The equivalent here is a second build with an empty cache, which `smoke.sh` does.
3. **State that library proofs are taken on trust.** Verdicts reuse the recorded proofs in the archive.

## Not covered
- Bazel builds. `rattle-run` runs the compiler's own bodies, theorem and verdict steps for a single crate on the standard library. It does not prove a crate's `#[test]` functions, and programs with several crates need Bazel.
- Rechecking the library proofs from scratch.
- Harder programs. These examples are tiny, so real tasks may need more time and memory.
