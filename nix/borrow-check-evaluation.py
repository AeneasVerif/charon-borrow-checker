"""Compare rustc and Charon on the UI directories listed in the evaluation document."""

import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor, as_completed
import csv
import hashlib
import importlib
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import tempfile
import time


harness = importlib.import_module("rustc-tests")
ROOT = Path(__file__).resolve().parent.parent
TRANSLATION_FLAGS = [
    "--preset", "borrow-check",
    "--error-on-warnings",
    "--reconstruct-panic-calls",
    "--no-serialize",
]
CHARON_FLAGS = [*TRANSLATION_FLAGS, "--charon-borrow-check"]
RUSTC_MODES = {
    "rustc_nll": "off",
    "rustc_polonius_next": "next",
    "rustc_polonius_legacy": "legacy",
}

# Exact paths relative to tests/ui, with `.revision` for revision-specific cases.
# Only applies when rustc reports a borrow error and Charon accepts.
# Values explain the classification and are included in the report.
SOUND_ACCEPTANCES = {
    "lifetimes/lifetime-errors/e0621-mut-ref-aliases-pointee-lifetime.rs":
        "We replace a slice with a reborrow of itself.",
    "lifetimes/refcell-in-tail-expr.rs.edition2021":
        "We correctly detect that no value that borrows the thing is left.",
    "nll/maybe-initialized-drop-with-uninitialized-fragments.rs":
        "We correctly detect that no value that borrows the thing is left.",
    "borrowck/move-error-in-promoted.rs": "We allow moving out of arrays",
    "borrowck/move-error-in-promoted-2.rs": "We allow moving out of arrays",
    "closures/issue-113087.rs": "We notice that the closure's implicit lifetime can be \
        freely subtyped, which allows more flexibility than rustc",
}
BENIGN_ACCEPTANCES = {
    "borrowck/borrowck-drop-from-guard.rs":
        "We're missing some fake control-flow to prevent this.",
    "generic-associated-types/bugs/hrtb-implied-3.rs":
        "Charon should reject `trivial_bound`'s signature but we don't currently \
        check higher-kinded proofs like this outside of borrow-checking bodies.",
    "higher-ranked/subtype/hr-subtype.rs.free_inv_x_vs_free_inv_y":
        "We correctly observe that since the value is `None`, it can freely subtype to \
        any other `Option<T>`, which does not match how rustc treats type annotations.",
    "higher-ranked/subtype/hr-subtype.rs.free_x_vs_free_y":
        "We correctly observe that since the value is `None`, it can freely subtype to \
        any other `Option<T>`, which does not match how rustc treats type annotations.",
    "lifetimes/lifetime-errors/ex3-both-anon-regions-both-are-structs-2.rs":
        "We mix up lifetimes in a value that's never used again.",
    "lifetimes/lifetime-errors/ex3-both-anon-regions-both-are-structs-3.rs":
        "We mix up lifetimes in a value that's never used again.",
    "lifetimes/lifetime-errors/ex3-both-anon-regions-both-are-structs-earlybound-regions.rs":
        "We mix up lifetimes in a value that's never used again.",
    "lifetimes/lifetime-errors/ex3-both-anon-regions-both-are-structs-latebound-regions.rs":
        "We mix up lifetimes in a value that's never used again.",
    "lifetimes/lifetime-errors/ex3-both-anon-regions-both-are-structs.rs":
        "We mix up lifetimes in a value that's never used again.",
    "lifetimes/lifetime-errors/ex3-both-anon-regions-one-is-struct-3.rs":
        "We mix up lifetimes in a value that's never used again.",
    "lifetimes/lifetime-errors/ex3-both-anon-regions-one-is-struct.rs":
        "We mix up lifetimes in a value that's never used again.",
    "nll/issue-46036.rs":
        "The local cannot satisfy 'static in rustc, but it can never be read because of the infinite loop.",
    "nll/issue-54779-anon-static-lifetime.rs": "We give the method the type that the \
        trait expects (with `&'a dyn DebugContext + 'static`) instead of the one the user \
        wrote (with `&'a dyn DebugContext + 'a`); that's a Charon translation mistake",
    "nll/issue-55401.rs":
        "Despite the annotation, we remember that the `&22` is `&'static`; mismatch in the meaning of type annotations.",
    "nll/issue-57280-1-flipped.rs":
        "Some annotation got lost along the way.",
    "nll/match-cfg-fake-edges2.rs":
        "We're missing some fake control-flow to prevent this.",
    "nll/user-annotations/issue-54124.rs":
        "Some annotation got lost along the way.",
    "nll/user-annotations/issue-55748-pat-types-constrain-bindings.rs":
        "Some annotation got lost along the way.",
    "nll/user-annotations/issue-57731-ascibed-coupled-types.rs":
        "Some annotation got lost along the way.",
    "nll/relate_tys/impl-fn-ignore-binder-via-bottom.rs":
        "Charon discards a trait obligation when doing method resolution, \
        so out borrow-checker never gets to check it.",
}

# Ownership/initialization/mutability errors from rustc_borrowck, plus lifetime
# obligations reported through rustc's shared region-error machinery. Generic
# type/trait errors (E0308/E0277), binding-mutability restrictions, and denied
# lints are deliberately not included.
RUSTC_BORROW_CODES = set("""
    E0309 E0310 E0311 E0373 E0381 E0382 E0477 E0478 E0491 E0495
    E0499 E0500 E0501 E0502 E0503 E0505 E0506 E0507 E0508 E0509 E0510
    E0515 E0521 E0524 E0594 E0596 E0597 E0621 E0623 E0626 E0712 E0713 E0716
""".split())
RUSTC_BORROW_MESSAGES = re.compile(
    r"lifetime may not live long enough|higher-ranked (?:lifetime|subtype) error|"
    r"captured variable cannot escape `FnMut` closure body|"
    r"`.*` does not live long enough|implementation of .* is not general enough|"
    r"cannot move out of value because it is borrowed|borrow of moved value|"
    r"cannot borrow value as (?:mutable|immutable).*"
)

BUCKETS = {
    "charon-failure": "Charon could not process this test (K)",
    "charon-unsupported-borrowck": "Charon unsupported borrowck feature (M)",
    "agreement": "Charon and rustc agree",
    "charon-accept-rustc-borrow": "Rustc borrow-check error; Charon accepts (unsound)",
    "charon-accept-rustc-borrow-sound": "Rustc borrow-check error; Charon accepts (sound)",
    "charon-accept-rustc-borrow-benign": "Rustc borrow-check error; Charon accepts (benign)",
    "charon-accept-rustc-other": "Rustc other error; Charon accepts",
    "charon-borrow-rustc-accept": "NLL or Polonius alpha accepts; Charon borrow-check error",
    "charon-borrow-polonius-legacy-accept": "Polonius legacy accepts; Charon and Polonius alpha borrow-check error",
    "charon-borrowck-failure": "Charon failed to run borrow-checking",
    "charon-accept-rustc-unknown": "Rustc rejection unclassified; Charon accepts",
    "rustc-failure": "Rustc crash, resource limit or inconsistent results",
}


def rustc_rejection_kind(output):
    output = re.sub(r"\x1b\[[0-9;]*m", "", output)
    kinds = set()
    for code, message in re.findall(r"^error(?:\[([^]]+)\])?: (.*)", output, re.MULTILINE):
        if message.startswith("aborting due to"):
            continue
        is_borrow = code in RUSTC_BORROW_CODES or (
            not code and RUSTC_BORROW_MESSAGES.fullmatch(message) is not None
        )
        # A missing `mut` on a binding is a source-level restriction. Keep errors
        # about mutating through shared references (also E0594/E0596) as borrow errors.
        if code in {"E0594", "E0596"} and "not declared as mutable" in message:
            is_borrow = False
        kinds.add("borrow" if is_borrow else "other")
    if len(kinds) == 2:
        return "mixed"
    return next(iter(kinds), "unknown")


def classify(tool: str, status: int, output: str) -> str:
    output = re.sub(r"\x1b\[[0-9;]*m", "", output)
    if status == 0:
        return "accept"
    if status == 124:
        return "timeout"
    if re.search(r"memory allocation of .* failed|out of memory|Cannot allocate memory", output):
        return "memory-limit"
    if (
        status < 0 or status in {101, 255} or "internal compiler error" in output
        or "panicked at" in output or "Hax panicked" in output
    ):
        return "crash"
    if tool == "rustc":
        return "reject"
    if status == 2:
        # The driver reserves exit code 2 for RustcError, and 1 for Charon errors.
        return "frontend-error"
    headers = re.findall(r"^(?:error|warning)(?:\[[^]]*\])?: (.*)", output, re.MULTILINE)
    if any("erased lifetime" in header for header in headers):
        return "erased-lifetime"
    errors = re.findall(r"^borrow checking unexpectedly failed: (\w+)", "\n".join(headers), re.MULTILINE)
    if "MalformedInput" in errors:
        return "malformed-input"
    if "Unsupported" in errors:
        return "unsupported"
    if "BorrowCheck" in errors and all(
        header.startswith("borrow checking unexpectedly failed: BorrowCheck(") for header in headers
    ):
        return "borrow-error"
    return "translation-error"


def run_compiler(command, log, cwd, env, timeout):
    start = time.monotonic()
    with log.open("wb") as output:
        process = subprocess.Popen(
            command, cwd=cwd, env=env, stdout=output,
            stderr=subprocess.STDOUT, start_new_session=True,
        )
        try:
            status = process.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            # Charon spawns a driver: kill the whole process group on timeout.
            os.killpg(process.pid, signal.SIGKILL)
            process.wait()
            status = 124
        except BaseException:
            os.killpg(process.pid, signal.SIGKILL)
            process.wait()
            raise
    return {"command": command, "status": status, "seconds": round(time.monotonic() - start, 3)}


def run_case(test_file, revision, args):
    case = str(harness.case_file(test_file.path, revision))
    result = {
        "case": case,
        "expected": "accept" if harness.expects_success(test_file, revision) else "reject",
        "rustc": "skipped",
        "charon_translation": "skipped",
        "charon": "skipped",
        "skip_reason": "",
    }
    # Keep the same exclusions as the whole-suite runner, and count them explicitly.
    if harness.unsupported_build_settings(test_file, revision):
        result["skip_reason"] = "unsupported-build-settings"
    elif harness.is_expensive_rustc_stress_test(test_file.path):
        result["skip_reason"] = "stress-test"
    elif harness.unsupported_feature(test_file):
        result["skip_reason"] = "unsupported-feature"
    if result["skip_reason"]:
        return result

    case_dir = args.output / "cases" / case
    case_dir.mkdir(parents=True, exist_ok=True)
    invocations = {}
    # Each case has a private working directory: rustc outputs must not collide, and
    # neither compiler may write into the immutable Nix source tree.
    with tempfile.TemporaryDirectory(dir=case_dir) as scratch:
        flags = [
            str(test_file.path.resolve()),
            "-Znext-solver=coherence",
            *harness.rustc_args(test_file, revision),
            "--emit=metadata",
            "--out-dir", scratch,
            "--color=never",
            "-Awarnings",
            "-Zthreads=1",
        ]
        for tool, command in [
            ("rustc", [str(args.rustc), *flags]),
            ("charon_translation", [str(args.charon), "rustc", *TRANSLATION_FLAGS, "--", *flags]),
            ("charon", [str(args.charon), "rustc", *CHARON_FLAGS, "--", *flags]),
        ]:
            command = ["prlimit", f"--as={args.memory_gib * 1024**3}", "--", *command]
            log = case_dir / f"{tool}.log"
            invocation = run_compiler(command, log, scratch, args.env, args.timeout)
            result[tool] = classify(tool, invocation["status"], log.read_text(errors="replace"))
            invocations[tool] = invocation
    (case_dir / "commands.json").write_text(json.dumps(invocations, indent=2) + "\n")
    return result


def polonius_flags(command, mode):
    # Override rather than accumulate flags, including rustc's two-argument form.
    flags = []
    tokens = iter(command)
    for token in tokens:
        value = token.removeprefix("-Z").removeprefix("=")
        if token == "-Z":
            value = next(tokens)
            if value == "polonius" or value.startswith("polonius="):
                continue
            flags.extend([token, value])
        elif token.startswith("-Z") and (value == "polonius" or value.startswith("polonius=")):
            continue
        else:
            flags.append(token)
    return [*flags, f"-Zpolonius={mode}"]


def retry_polonius(output_dir, jobs):
    metadata = json.loads((output_dir / "run.json").read_text())
    with (output_dir / "results.tsv").open() as output:
        cases = [
            r for r in csv.DictReader(output, delimiter="\t")
            if not r["skip_reason"]
        ]

    def retry_case(result):
        case_dir = output_dir / "cases" / result["case"]
        invocations = json.loads((case_dir / "commands.json").read_text())
        original = invocations["rustc"]["command"]
        # Use the original absolute rustc executable, including its shared libraries.
        rustc = Path(original[original.index("--") + 1])  # After the prlimit wrapper.
        env = {
            **os.environ,
            "PATH": f"{rustc.parent}:{os.environ['PATH']}",
            "LD_LIBRARY_PATH": f"{rustc.parent.parent / 'lib'}:{os.environ.get('LD_LIBRARY_PATH', '')}",
            "RUST_BACKTRACE": "0", "NO_COLOR": "1",
        }
        with tempfile.TemporaryDirectory(dir=case_dir) as scratch:
            for tool, mode in RUSTC_MODES.items():
                if tool in invocations:
                    continue
                command = polonius_flags(original, mode)
                command[command.index("--out-dir") + 1] = scratch
                invocations[tool] = run_compiler(
                    command, case_dir / f"{tool}.log", scratch, env, metadata["timeout"],
                )
                (case_dir / "commands.json").write_text(json.dumps(invocations, indent=2) + "\n")

    print(f"Checking {len(cases)} cases with NLL and both Polonius modes", flush=True)
    with ThreadPoolExecutor(jobs) as pool:
        futures = [pool.submit(retry_case, result) for result in cases]
        for count, future in enumerate(as_completed(futures), 1):
            future.result()
            if count % 50 == 0 or count == len(cases):
                print(f"Polonius retries completed {count}/{len(cases)}", flush=True)
    metadata["rustc_policy"] = "Original flags; run every non-skipped case with NLL and both Polonius modes; count any acceptance"
    (output_dir / "run.json").write_text(json.dumps(metadata, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--directories-from", type=Path, default=ROOT / "docs/borrow-check-evaluation.md")
    parser.add_argument("--charon", type=Path, default=ROOT / "charon/target/release/charon")
    parser.add_argument("--output", type=Path, default=ROOT / "charon/target/borrow-check-evaluation")
    parser.add_argument("--jobs", type=int, default=4)
    parser.add_argument("--timeout", type=int, default=90, help="seconds per compiler invocation")
    parser.add_argument("--memory-gib", type=int, default=6, help="address-space limit per invocation")
    parser.add_argument("--filter", default="", help="only cases containing this substring")
    action = parser.add_mutually_exclusive_group()
    action.add_argument("--summarize", action="store_true", help="reclassify existing logs and rebuild the summary")
    action.add_argument("--retry-polonius", action="store_true", help="add missing NLL and Polonius retries to an existing run")
    args = parser.parse_args()
    if min(args.jobs, args.timeout, args.memory_gib) <= 0:
        parser.error("jobs, timeout and memory-gib must be positive")
    args.output = args.output.resolve()
    if args.summarize or args.retry_polonius:
        if args.retry_polonius:
            retry_polonius(args.output, args.jobs)
        summarize(args.output)
        return
    args.charon = args.charon.resolve(strict=True)
    # Refuse to mix runs made with different binaries, flags or directory selections.
    args.output.mkdir(parents=True, exist_ok=False)
    directories = re.findall(r"^- `([^`]+/)`", args.directories_from.read_text(), re.MULTILINE)
    if not directories:
        parser.error("no directory list found in the evaluation document")

    source = Path(subprocess.check_output([
        "nix", "--extra-experimental-features", "nix-command flakes", "build",
        "--no-link", "--print-out-paths", f"{ROOT}#rustc-test-suite",
    ], text=True).strip())
    # Resolve the compiler before leaving the repository, then pin PATH for both
    # tools. Otherwise rustup could select a different default inside the Nix tree.
    toolchain = Path(subprocess.check_output([args.charon, "toolchain-path"], text=True).strip())
    args.rustc = toolchain / "bin/rustc"
    args.env = {
        **os.environ,
        "PATH": f"{toolchain / 'bin'}:{os.environ['PATH']}",
        "LD_LIBRARY_PATH": f"{toolchain / 'lib'}:{os.environ.get('LD_LIBRARY_PATH', '')}",
        "CHARON_TOOLCHAIN_IS_IN_PATH": "1",
        "RUST_BACKTRACE": "0",
        "NO_COLOR": "1",
    }
    # Resolve/setup Charon's standard library once, before launching workers.
    sysroot = subprocess.check_output([args.charon, "print-sysroot"], env=args.env, text=True).strip()
    metadata = {
        "source": str(source), "directories": directories, "filter": args.filter,
        "charon": str(args.charon), "charon_flags": CHARON_FLAGS,
        "charon_translation_flags": TRANSLATION_FLAGS,
        "charon_sha256": hashlib.sha256(args.charon.read_bytes()).hexdigest(),
        "driver_sha256": hashlib.sha256(args.charon.with_name("charon-driver").read_bytes()).hexdigest(),
        "charon_version": subprocess.check_output([args.charon, "version"], env=args.env, text=True).strip(),
        "rustc_version": subprocess.check_output([args.rustc, "-vV"], env=args.env, text=True).strip(),
        "charon_sysroot": sysroot,
        "jobs": args.jobs, "timeout": args.timeout, "memory_gib": args.memory_gib,
    }
    (args.output / "run.json").write_text(json.dumps(metadata, indent=2) + "\n")
    os.chdir(source / "tests/ui")
    files = set()
    for directory in directories:
        path = Path(directory)
        if path.is_absolute() or ".." in path.parts or not path.is_dir():
            parser.error(f"invalid UI directory: {directory}")
        files.update(p for p in path.rglob("*.rs") if "auxiliary" not in p.parts)
    cases = []
    for path in sorted(files):
        test_file = harness.TestFile(path)
        for revision in test_file.case_revisions():
            if args.filter in str(harness.case_file(path, revision)):
                cases.append((test_file, revision))
    print(f"Running {len(cases)} cases from {len(files)} sources with {args.jobs} workers", flush=True)
    results = []
    with (args.output / "results.tsv").open("w") as output, ThreadPoolExecutor(args.jobs) as pool:
        writer = csv.DictWriter(output, fieldnames=["case", "expected", "skip_reason", "rustc", "charon_translation", "charon"], delimiter="\t", lineterminator="\n")
        writer.writeheader()
        futures = [pool.submit(run_case, test, revision, args) for test, revision in cases]
        for future in as_completed(futures):
            result = future.result()
            results.append(result)
            writer.writerow(result)
            output.flush()
            if len(results) % 100 == 0 or len(results) == len(cases):
                print(f"Completed {len(results)}/{len(cases)}", flush=True)

    retry_polonius(args.output, args.jobs)
    summarize(args.output)


def summarize(output_dir):
    with (output_dir / "results.tsv").open() as output:
        reader = csv.DictReader(output, delimiter="\t")
        results = sorted(reader, key=lambda result: result["case"])
    for result in results:
        result["rustc_rejection_kind"] = ""
        result["rustc_original"] = result["rustc"]
        result["charon_translation"] = "skipped"
        for tool in RUSTC_MODES:
            result[tool] = "not-run"
        if result["skip_reason"]:
            continue
        case_dir = output_dir / "cases" / result["case"]
        invocations = json.loads((case_dir / "commands.json").read_text())
        if "charon_translation" not in invocations:
            raise ValueError(f"{result['case']}: missing --preset borrow-check run; rerun the evaluation")
        if any(tool not in invocations for tool in RUSTC_MODES):
            raise ValueError(f"{result['case']}: missing compiler modes; run --retry-polonius")
        for tool in ["rustc", "charon_translation", "charon"]:
            result[tool] = classify(tool, invocations[tool]["status"], (case_dir / f"{tool}.log").read_text(errors="replace"))
        result["rustc_original"] = result["rustc"]
        for tool in RUSTC_MODES:
            if tool in invocations:
                result[tool] = classify("rustc", invocations[tool]["status"], (case_dir / f"{tool}.log").read_text(errors="replace"))
        if result["rustc"] == "reject" and any(
            result[tool] == "accept" for tool in RUSTC_MODES
        ):
            result["rustc"] = "accept"
        if result["rustc"] == "reject":
            result["rustc_rejection_kind"] = rustc_rejection_kind((case_dir / "rustc.log").read_text(errors="replace"))

    # Rustc's own frontend rejection can establish agreement, but a translation
    # failure in Charon does not tell us whether its borrow checker agrees.
    for result in results:
        charon, rustc = result["charon"], result["rustc"]
        translation = result["charon_translation"]
        if result["skip_reason"]:
            bucket = "charon-failure"
        elif translation == "frontend-error" and rustc == "reject":
            bucket = "agreement"
        elif translation != "accept" or charon in {"malformed-input", "erased-lifetime"}:
            bucket = "charon-failure"
        elif charon == "frontend-error" and rustc == "reject":
            bucket = "agreement"
        elif charon == "unsupported":
            bucket = "charon-unsupported-borrowck"
        elif charon not in {"accept", "borrow-error"}:
            bucket = "charon-borrowck-failure"
        elif rustc not in {"accept", "reject"}:
            bucket = "rustc-failure"
        elif rustc == "accept":
            if charon == "accept":
                bucket = "agreement"
            elif result["rustc_nll"] == "accept" or result["rustc_polonius_next"] == "accept":
                bucket = "charon-borrow-rustc-accept"
            elif (
                result["rustc_polonius_legacy"] == "accept"
                and result["rustc_polonius_next"] == "reject"
                and rustc_rejection_kind((output_dir / "cases" / result["case"] / "rustc_polonius_next.log").read_text(errors="replace")) == "borrow"
            ):
                bucket = "charon-borrow-polonius-legacy-accept"
            else:
                bucket = "rustc-failure"
        elif charon == "accept":
            kind = result["rustc_rejection_kind"]
            bucket = f"charon-accept-rustc-{'other' if kind == 'mixed' else kind}"
        else:
            bucket = "agreement"
        # Older saved evaluations used `#revision` instead of `.revision`.
        case = result["case"].replace("#", ".")
        if bucket == "charon-accept-rustc-borrow":
            if case in SOUND_ACCEPTANCES:
                bucket = "charon-accept-rustc-borrow-sound"
            elif case in BENIGN_ACCEPTANCES:
                bucket = "charon-accept-rustc-borrow-benign"
        result["bucket"] = bucket
    with (output_dir / "results.tsv").open("w") as output:
        fields = ["case", "bucket", "expected", "skip_reason", "rustc", "rustc_rejection_kind", "rustc_original", *RUSTC_MODES, "charon_translation", "charon"]
        writer = csv.DictWriter(output, fieldnames=fields, delimiter="\t", lineterminator="\n")
        writer.writeheader()
        writer.writerows(results)
    counts = Counter(r["bucket"] for r in results)
    summary = [
        f"{len(results)} test cases (file/revision pairs).",
        "", "| Bucket | Cases |", "| --- | ---: |",
    ]
    for bucket, label in BUCKETS.items():
        if (
            counts[bucket]
            or bucket.startswith("charon-accept-rustc-borrow")
            or bucket in {"charon-failure", "charon-unsupported-borrowck", "charon-borrowck-failure"}
        ):
            summary.append(f"| {label} | {counts[bucket]} |")
    summary.append(f"| **Total** | **{len(results)}** |")
    source = Path(json.loads((output_dir / "run.json").read_text())["source"]) / "tests/ui"
    for label, bucket, justifications in [
        ("Sound", "charon-accept-rustc-borrow-sound", SOUND_ACCEPTANCES),
        ("Benign", "charon-accept-rustc-borrow-benign", BENIGN_ACCEPTANCES),
        ("Unsound", "charon-accept-rustc-borrow", {}),
    ]:
        summary.extend(["", f"## {label} ({counts[bucket]})"])
        for result in results:
            if result["bucket"] != bucket:
                continue
            case = result["case"]
            path = case.rsplit(".rs", 1)[0] + ".rs"
            code = (source / path).read_text().strip()
            diagnostic = (output_dir / "cases" / case / "rustc.log").read_text(errors="replace")
            # Keep the annotated error spans, without store paths or rustc's footer.
            diagnostic = re.sub(r"\x1b\[[0-9;]*m", "", diagnostic)
            diagnostic = diagnostic.replace(str(source) + "/", "")
            diagnostic = re.split(r"^error: aborting due to", diagnostic, maxsplit=1, flags=re.MULTILINE)[0].strip()
            summary.extend(["", f"### {case}", ""])
            if justification := justifications.get(case.replace("#", ".")):
                summary.extend([justification, ""])
            summary.extend(["```rust", code, "```", "", "```text", diagnostic, "```"])
    text = "\n".join(summary) + "\n"
    (output_dir / "summary.md").write_text(text)
    print(text)
    print(f"Results and per-case logs: {output_dir}")


if __name__ == "__main__":
    main()
