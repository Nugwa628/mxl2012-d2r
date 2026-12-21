#!/usr/bin/env python3
"""Write the effective brand.json (the brand plus --realm-* overrides) a launcher is built with.

    python3 -I brand_realm.py --brand brand/launcher.json --out brand.eff.json
        [--realm-host H] [--realm-name N] [--realm-port P] [--realm-quic-only] [--realm-ca PEM]
        [--realm-spki-pin HEX]... [--realm-default-mode offline|online] [--realm-rust-gateway] [--realm-d2r]

--realm-ca is only checked here (a certificate-only PEM file); package_release.py ships it in the client.
"""
import argparse
import sys
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))

import common  # noqa: E402
import package_release  # noqa: E402
from common import ReleaseError  # noqa: E402


def build_parser():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--brand", required=True, type=Path, help="brand.json (schemaVersion 1)")
    parser.add_argument("--out", required=True, type=Path, help="effective brand.json to write")
    common.add_realm_arguments(parser)
    return parser


def effective_brand(args):
    brand = common.load_brand(args.brand)
    if args.realm_ca is not None:
        package_release.load_realm_ca(args.realm_ca)
    brand = common.apply_realm(brand, common.realm_overrides(args, existing_realm=brand.get("realm")))
    problems = common.brand_problems(brand)
    if problems:
        raise ReleaseError("brand: " + "; ".join(problems))
    package_release.realm_ca_path(brand)
    return brand


def main(argv=None):
    args = build_parser().parse_args(argv)
    try:
        brand = effective_brand(args)
        package_release.write_brand_file(args.out, brand)
    except (ReleaseError, OSError) as error:
        for line in str(error).splitlines():
            print(f"brand_realm: {line}", file=sys.stderr)
        return 1
    print(f"brand_realm: wrote {args.out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
