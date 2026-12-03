import argparse
import sys
from pathlib import Path

from apidoc import ApiError, read_json
from bundle import run as run_bundle
from codegen import run as run_codegen
from contract import run as run_contract
from lint import lint

ROOT = Path(__file__).resolve().parents[3]


def parser() -> argparse.ArgumentParser:
    p = argparse.ArgumentParser(
        prog="infra/ci/api", description="Bundle, lint, verify and generate from the v1 API document."
    )
    sub = p.add_subparsers(dest="command", required=True)
    bundle = sub.add_parser("bundle", help="merge docs/api/** into docs/openapi.yaml and docs/api/CHANGES.md")
    bundle.add_argument("--check", action="store_true", help="fail when the committed bundle is stale")
    lint = sub.add_parser("lint", help="apply the document rules of SPEC 27.32.3")
    lint.add_argument("document", nargs="?", type=Path, default=ROOT / "docs" / "openapi.yaml")
    codegen = sub.add_parser("codegen", help="write the edge, web and TypeScript operation tables")
    codegen.add_argument("--check", action="store_true", help="fail when a committed table is stale")
    codegen.add_argument(
        "--only", action="append", choices=["edge", "php", "ts"], help="limit to one table (repeatable); default all"
    )
    contract = sub.add_parser("contract", help="validate recorded exchanges and every example")
    contract.add_argument("document", type=Path)
    contract.add_argument("records", nargs="*", type=Path)
    contract.add_argument(
        "--no-coverage", action="store_true", help="skip the per-operation 2xx and error coverage rule"
    )
    return p


def main(argv: list[str]) -> int:
    args = parser().parse_args(argv)
    try:
        if args.command == "bundle":
            sys.stdout.write(run_bundle(ROOT, args.check) + "\n")
        elif args.command == "lint":
            problems = lint(read_json(args.document))
            if problems:
                sys.stderr.write("\n".join(problems) + f"\napi-lint: {len(problems)} problems\n")
                return 1
            sys.stdout.write("api-lint: the document follows SPEC 27.32.3\n")
        elif args.command == "codegen":
            sys.stdout.write(run_codegen(ROOT, args.check, args.only) + "\n")
        else:
            summary, problems = run_contract(args.document, args.records, not args.no_coverage)
            if problems:
                sys.stderr.write("\n".join(problems) + f"\napi-contract: {len(problems)} problems in {summary}\n")
                return 1
            sys.stdout.write(f"api-contract: {summary} conform\n")
    except ApiError as error:
        sys.stderr.write(f"{args.command}: {error}\n")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
