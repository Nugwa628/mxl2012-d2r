import testkit  # noqa: F401  (first: it stops bytecode files being written)

import argparse
import base64
import copy
import json
import math
import unittest
import unittest.mock

import common
from testkit import (CERT_PEM, DEV_MOD, LOGIN_JSON, REALM, RSA_CERT_PEM, Workspace, make_brand, pem_text, private_key_pem,
                     spa1_bytes)

PIN_A, PIN_B = "a" * 64, "b" * 64
RGBA_HEADER = bytes.fromhex("537041311f0040004000000020000000000000000100000000000000000000000020000004000000")
BC3_HEADER = bytes.fromhex("537041313d004006a83e000038040000000000000a0000000000000000000000c054080104000000")
KEY_KINDS = ("", "RSA ", "EC ", "ENCRYPTED ", "OPENSSH ")


def realm_with(**changes):
    realm = copy.deepcopy(REALM)
    realm.update(changes)
    return realm


def without(realm, *keys):
    return {k: v for k, v in realm.items() if k not in keys}


def client_json(**changes):
    document = copy.deepcopy(LOGIN_JSON)
    document.update(changes)
    return json.dumps(document).encode()


def login_with(layer, **changes):
    document = copy.deepcopy(LOGIN_JSON)
    document["login"][layer].update(changes)
    return json.dumps(document).encode()


def der(tag, *parts):
    body = b"".join(parts)
    size = len(body)
    if size < 0x80:
        length = bytes([size])
    else:
        raw = size.to_bytes((size.bit_length() + 7) // 8, "big")
        length = bytes([0x80 | len(raw)]) + raw
    return bytes([tag]) + length + body


def algorithm():
    return der(0x30, der(0x06, b"\x2a\x03"))


NAME = der(0x30, der(0x31, der(0x30, der(0x06, b"\x55\x04\x03"), der(0x0C, b"x"))))


def build_cert(version=None, serial=None, signature=None, issuer=None, validity=None, subject=None, spki=None, extra=b"",
               outer=None):
    """A synthetic DER certificate; every part can be replaced with bytes to break one rule."""
    parts = [der(0xA0, der(0x02, b"\x02")) if version is None else version,
             der(0x02, b"\x01") if serial is None else serial,
             algorithm() if signature is None else signature,
             NAME if issuer is None else issuer,
             der(0x30, der(0x17, b"260101000000Z"), der(0x17, b"360101000000Z")) if validity is None else validity,
             NAME if subject is None else subject,
             der(0x30, algorithm(), der(0x03, b"\x00\x04\x01")) if spki is None else spki,
             extra]
    tail = [algorithm(), der(0x03, b"\x00\x01\x02")] if outer is None else outer
    return der(0x30, der(0x30, *parts), *tail)


def cert_problems(blob):
    return common.pem_certificate_problems(pem_text("CERTIFICATE", blob).encode())


class DevOnlyTests(unittest.TestCase):
    def test_dev_only_mod_ids(self):
        for mod_id in ("dev-menu", "Dev-Menu", "DEV-MENU", DEV_MOD, "Some-Dev-Menu", "-dev-menu"):
            self.assertTrue(common.is_dev_only_mod(mod_id), mod_id)
        for mod_id in ("test-mod", "dev-menus", "my-dev-menu-extra", "dev_menu", "xdev-menu", ""):
            self.assertFalse(common.is_dev_only_mod(mod_id), mod_id)

    def test_dev_only_path_names_the_mod_as_written(self):
        self.assertEqual(common.dev_only_path(f"client/mods/{DEV_MOD}"), DEV_MOD)
        self.assertEqual(common.dev_only_path(f"client/mods/{DEV_MOD}/data/table.txt"), DEV_MOD)
        self.assertEqual(common.dev_only_path("Client/MODS/Dev-Menu/mod.toml"), "Dev-Menu")

    def test_dev_only_path_ignores_other_paths(self):
        for path in ("client/mods/test-mod/mod.toml", "client/mods", "client/mods/", "client", "client/dev-menu/x",
                     "mods/dev-menu/x", f"client/data/mods/{DEV_MOD}", f"client/mods2/{DEV_MOD}", ""):
            self.assertIsNone(common.dev_only_path(path), path)


class RealmHostTests(unittest.TestCase):
    def test_accepts_dns_names_and_ipv4(self):
        for host in ("realm.example.invalid", "a", "a-b.c1", "A.B", "x" * 63, "192.0.2.10", "0.0.0.0", "255.255.255.255",
                     "198.51.100.7", ".".join(["a" * 63] * 3 + ["b" * 61])):
            self.assertTrue(common.is_realm_host(host), host)

    def test_refuses_everything_else(self):
        for host in ("", ".", "a..b", "a.", ".a", "-a", "a-", "a-.b", "x" * 64, "a b", "a_b", "a:6112", "https://a", "a/b",
                     "é.example", "203.0.113", "203.0.113.1.5", "203.0.113.256", "203.0.113.01", "203.0.113.", "01" + ".2.3.4",
                     "1.2.3.-4", "....", "1..2.3", "1234.1.1.1", ".".join(["a" * 63] * 4)):
            self.assertFalse(common.is_realm_host(host), host)
        for value in (None, 5, b"a.b", ["a"]):
            self.assertFalse(common.is_realm_host(value), value)

    def test_a_numeric_only_name_is_ipv4_or_nothing(self):
        self.assertFalse(common.is_realm_host("1234"))
        self.assertFalse(common.is_realm_host("12.34"))


class RealmProblemsTests(unittest.TestCase):
    def problems(self, realm):
        return common.realm_problems(realm)

    def test_valid_realms(self):
        self.assertEqual(self.problems(REALM), [])
        self.assertEqual(self.problems({"host": "realm.example.invalid"}), [])
        self.assertEqual(self.problems({"host": "192.0.2.1", "port": 1}), [])
        self.assertEqual(self.problems({"host": "192.0.2.1", "port": 65535, "rustGateway": False, "d2r": False}), [])
        self.assertEqual(self.problems(realm_with(spkiPins=[PIN_A, PIN_B, "c" * 64, "d" * 64])), [])
        self.assertEqual(self.problems(realm_with(defaultMode="online", caCert="client/realm/Root.CRT")), [])
        self.assertEqual(self.problems({"host": "192.0.2.1", "caCert": None, "port": None, "spkiPins": []}), [])

    def test_not_an_object(self):
        for value in (None, [], "host", 5, True):
            self.assertEqual(self.problems(value), ["realm must be a JSON object"])

    def test_unknown_field(self):
        self.assertEqual(self.problems(realm_with(extra=1)), ["realm has an unknown field 'extra'"])
        self.assertEqual(self.problems({"host": "a.example.invalid", "Host": "b", "zzz": 1}),
                         ["realm has an unknown field 'Host'", "realm has an unknown field 'zzz'"])

    def test_host_is_required_text_and_valid(self):
        self.assertEqual(self.problems({}), ["realm.host is required"])
        self.assertEqual(self.problems({"host": 5}), ["realm.host must be text"])
        self.assertEqual(self.problems({"host": None}), ["realm.host must be text"])
        for host in ("", "a b", "host:6112", "http://a.example.invalid", "203.0.113.01", "203.0.113.999"):
            self.assertEqual(self.problems({"host": host}),
                             [f"realm.host '{host}' must be a DNS name or IPv4 address without port or scheme"])

    def test_name_is_text_without_control_characters(self):
        self.assertEqual(self.problems(realm_with(name=5)), ["realm.name must be text"])
        self.assertEqual(self.problems(realm_with(name=None)), ["realm.name must be text"])
        self.assertEqual(self.problems(realm_with(name="a\nb")), ["realm.name must not contain control characters"])
        self.assertEqual(self.problems(realm_with(name="a\x00")), ["realm.name must not contain control characters"])
        self.assertEqual(self.problems(realm_with(name="")), [])

    def test_port_is_an_integer_in_range_and_never_a_bool(self):
        for port in (0, -1, 65536, 1.5, 6112.0, "6112", True, False, [6112]):
            self.assertEqual(self.problems(realm_with(port=port)), ["realm.port must be 1-65535"], repr(port))
        self.assertEqual(self.problems(realm_with(port=None)), [])

    def test_flags_are_booleans_not_numbers(self):
        for key in ("rustGateway", "d2r", "quicOnly"):
            for value in (1, 0, "true", None):
                self.assertEqual(self.problems(realm_with(**{key: value})), [f"realm.{key} must be true or false"], f"{key}={value!r}")

    def test_d2r_needs_rust_gateway(self):
        self.assertEqual(self.problems(realm_with(rustGateway=False)), ["realm.d2r requires realm.rustGateway"])
        self.assertEqual(self.problems(realm_with(rustGateway=False, d2r=False)), [])
        self.assertEqual(self.problems(without(REALM, "d2r", "rustGateway")), [])
        self.assertEqual(self.problems(realm_with(rustGateway=False, d2r=None)), ["realm.d2r must be true or false"])

    def test_ca_cert_must_be_a_safe_relative_cert_path(self):
        self.assertEqual(self.problems(realm_with(caCert=5)), ["realm.caCert must be text"])
        for path in ("", "/abs/ca.pem", "../ca.pem", "client/../ca.pem", "client\\ca.pem", "ca.key", "client/realm/ca.der",
                     "client/realm/ca.cer", "client//ca.pem", "client/./ca.pem", "client/realm/con.pem", "client/realm/ca.pem ", "ca"):
            self.assertEqual(self.problems(realm_with(caCert=path)),
                             [f"realm.caCert '{path}' must be a safe relative path to a .pem or .crt file"], repr(path))
        self.assertEqual(self.problems(realm_with(caCert="realm-ca.pem")), [])
        self.assertEqual(self.problems(realm_with(caCert="a/b.CRT")), [])

    def test_quic_only_needs_ca_cert_and_ca_cert_needs_quic_only(self):
        self.assertEqual(self.problems(without(REALM, "caCert", "spkiPins")),
                         ["realm.quicOnly requires realm.caCert (the client fails closed without a realm CA root)"])
        self.assertEqual(self.problems(realm_with(quicOnly=False)),
                         ["realm.caCert and realm.spkiPins only apply with realm.quicOnly"])
        self.assertEqual(self.problems(realm_with(quicOnly=False, caCert=None)),
                         ["realm.caCert and realm.spkiPins only apply with realm.quicOnly"])
        self.assertEqual(self.problems(realm_with(quicOnly=False, caCert=None, spkiPins=[])), [])
        self.assertEqual(self.problems(realm_with(spkiPins=[])), [])

    def test_spki_pins_shape_and_values(self):
        self.assertEqual(self.problems(realm_with(spkiPins="a")), ["realm.spkiPins must be a list"])
        self.assertEqual(self.problems(realm_with(spkiPins=[5])), ["realm.spkiPins entries must be text"])
        self.assertEqual(self.problems(realm_with(spkiPins=[PIN_A, None])), ["realm.spkiPins entries must be text"])
        for pin in ("", "a" * 63, "a" * 65, "A" * 64, "g" * 64, " " + "a" * 63, "a" * 64 + "\n"):
            self.assertEqual(self.problems(realm_with(spkiPins=[pin])),
                             [f"realm.spkiPins entry '{pin}' must be 64 lower-case hex characters"], repr(pin))
        self.assertEqual(self.problems(realm_with(spkiPins=[PIN_A, PIN_A])), [f"realm.spkiPins entry '{PIN_A}' is listed twice"])
        self.assertEqual(self.problems(realm_with(spkiPins=[PIN_A, PIN_B, PIN_A])), [f"realm.spkiPins entry '{PIN_A}' is listed twice"])

    def test_spki_pin_count_limit(self):
        pins = [f"{i}" * 64 for i in range(5)]
        self.assertEqual(self.problems(realm_with(spkiPins=pins[:4])), [])
        self.assertEqual(self.problems(realm_with(spkiPins=pins)), ["realm.spkiPins allows at most 4 pins"])

    def test_default_mode(self):
        for mode in ("offline", "online"):
            self.assertEqual(self.problems(realm_with(defaultMode=mode)), [])
        for mode in ("Online", "", None, 1, True):
            self.assertEqual(self.problems(realm_with(defaultMode=mode)), ['realm.defaultMode must be "offline" or "online"'], repr(mode))

    def test_several_problems_are_all_reported(self):
        problems = self.problems({"host": "a b", "port": 0, "d2r": True, "rustGateway": False})
        self.assertEqual(problems, ["realm.port must be 1-65535"])
        problems = self.problems({"host": "a b", "d2r": True, "rustGateway": False, "caCert": "x.key"})
        self.assertEqual(len(problems), 4)


class BrandRealmTests(unittest.TestCase):
    def test_brand_without_realm_is_valid(self):
        self.assertEqual(common.brand_problems(make_brand()), [])
        self.assertEqual(common.brand_problems(make_brand(realm=None)), [])

    def test_brand_with_realm_is_valid(self):
        self.assertEqual(common.brand_problems(make_brand(realm=REALM)), [])
        self.assertIn("realm", common._BRAND_KEYS)
        self.assertNotIn("realm", common._BRAND_REQUIRED)

    def test_brand_realm_problems_are_reported(self):
        self.assertEqual(common.brand_problems(make_brand(realm=realm_with(port=0))), ["realm.port must be 1-65535"])
        self.assertEqual(common.brand_problems(make_brand(realm="x")), ["realm must be a JSON object"])

    def test_realm_problems_join_other_brand_problems(self):
        problems = common.brand_problems(make_brand(realm=realm_with(port=0), productId="X"))
        self.assertEqual(len(problems), 2)
        self.assertEqual(problems[-1], "realm.port must be 1-65535")


class ApplyRealmTests(unittest.TestCase):
    def test_no_effective_overrides_returns_an_equal_copy(self):
        brand = make_brand(realm=REALM)
        for overrides in ({}, None, {"host": None, "port": None}):
            result = common.apply_realm(brand, overrides)
            self.assertEqual(result, brand)
            self.assertIsNot(result, brand)
            self.assertIsNot(result["realm"], brand["realm"])

    def test_no_overrides_and_no_realm_keeps_the_brand_realm_free(self):
        self.assertNotIn("realm", common.apply_realm(make_brand(), {"name": None}))

    def test_adding_a_realm_needs_a_host(self):
        for brand in (make_brand(), make_brand(realm=None)):
            with self.assertRaisesRegex(common.ReleaseError, r"^--realm-host is required to add a realm$"):
                common.apply_realm(brand, {"port": 6112})

    def test_host_only_adds_a_realm(self):
        result = common.apply_realm(make_brand(), {"host": "realm.example.invalid", "name": None})
        self.assertEqual(result["realm"], {"host": "realm.example.invalid"})

    def test_overrides_merge_over_the_existing_realm(self):
        brand = make_brand(realm=REALM)
        result = common.apply_realm(brand, {"port": 7000, "host": None, "spkiPins": [PIN_A, PIN_B], "quicOnly": False})
        self.assertEqual(result["realm"], {**REALM, "port": 7000, "spkiPins": [PIN_A, PIN_B], "quicOnly": False})
        self.assertEqual(brand["realm"], REALM)

    def test_false_values_are_effective(self):
        result = common.apply_realm(make_brand(realm=REALM), {"rustGateway": False, "d2r": False})
        self.assertIs(result["realm"]["rustGateway"], False)
        self.assertIs(result["realm"]["d2r"], False)

    def test_result_does_not_share_override_lists(self):
        pins = [PIN_A]
        result = common.apply_realm(make_brand(realm=REALM), {"spkiPins": pins})
        pins.append(PIN_B)
        self.assertEqual(result["realm"]["spkiPins"], [PIN_A])


class RealmArgumentsTests(unittest.TestCase):
    def parse(self, *argv):
        parser = argparse.ArgumentParser()
        common.add_realm_arguments(parser)
        return parser.parse_args(list(argv))

    def test_defaults_are_all_none(self):
        args = self.parse()
        for name in ("realm_name", "realm_host", "realm_port", "realm_rust_gateway", "realm_d2r", "realm_quic_only",
                     "realm_ca", "realm_spki_pins", "realm_default_mode"):
            self.assertIsNone(getattr(args, name), name)
        self.assertEqual(common.realm_overrides(args), {})

    def test_every_flag_maps_to_its_realm_key(self):
        args = self.parse("--realm-name", "Test Realm", "--realm-host", "realm.example.invalid", "--realm-port", "6112",
                          "--no-realm-rust-gateway", "--no-realm-d2r", "--realm-quic-only", "--realm-ca", "ca.pem",
                          "--realm-spki-pin", PIN_A, "--realm-spki-pin", PIN_B, "--realm-default-mode", "online")
        self.assertEqual(common.realm_overrides(args), {
            "name": "Test Realm", "host": "realm.example.invalid", "port": 6112, "rustGateway": False, "d2r": False,
            "quicOnly": True, "caCert": common.REALM_CA_PATH, "spkiPins": [PIN_A, PIN_B], "defaultMode": "online"})
        self.assertEqual(str(args.realm_ca), "ca.pem")

    def test_positive_flags(self):
        args = self.parse("--realm-rust-gateway", "--realm-d2r", "--no-realm-quic-only")
        self.assertEqual(common.realm_overrides(args), {"rustGateway": True, "d2r": True, "quicOnly": False})

    def test_realm_ca_keeps_the_brands_own_path(self):
        args = self.parse("--realm-ca", "ca.pem")
        self.assertEqual(common.realm_overrides(args, {"caCert": "client/custom/root.crt"}), {"caCert": "client/custom/root.crt"})
        self.assertEqual(common.realm_overrides(args, {"caCert": None}), {"caCert": common.REALM_CA_PATH})
        self.assertEqual(common.realm_overrides(args, {}), {"caCert": common.REALM_CA_PATH})
        self.assertEqual(common.realm_overrides(args, None), {"caCert": common.REALM_CA_PATH})

    def test_without_realm_ca_the_existing_path_is_not_an_override(self):
        self.assertEqual(common.realm_overrides(self.parse(), REALM), {})

    def test_bad_values_are_refused_by_the_parser(self):
        for argv in (["--realm-port", "x"], ["--realm-default-mode", "both"]):
            with self.assertRaises(SystemExit), unittest.mock.patch("sys.stderr"):
                self.parse(*argv)

    def test_overrides_feed_apply_realm(self):
        args = self.parse("--realm-host", "realm.example.invalid", "--realm-quic-only", "--realm-ca", "ca.pem")
        brand = common.apply_realm(make_brand(), common.realm_overrides(args))
        self.assertEqual(brand["realm"], {"host": "realm.example.invalid", "quicOnly": True, "caCert": common.REALM_CA_PATH})
        self.assertEqual(common.brand_problems(brand), [])


class PemTests(unittest.TestCase):
    def test_a_certificate_is_valid(self):
        self.assertEqual(common.pem_certificate_problems(CERT_PEM), [])

    def test_a_chain_with_blank_lines_and_crlf_is_valid(self):
        chain = CERT_PEM + b"\n\n" + CERT_PEM.replace(b"\n", b"\r\n")
        self.assertEqual(common.pem_certificate_problems(chain), [])

    def test_private_keys_are_reported_first(self):
        for kind in KEY_KINDS:
            problems = common.pem_certificate_problems(private_key_pem(kind), "ca")
            self.assertEqual(problems[0], "ca holds a private key", kind)
            problems = common.pem_certificate_problems(CERT_PEM + private_key_pem(kind))
            self.assertEqual(problems[0], "certificate holds a private key", kind)
            self.assertGreater(len(problems), 1)

    def test_a_private_key_between_certificates_is_refused(self):
        self.assertTrue(common.pem_certificate_problems(CERT_PEM + private_key_pem() + CERT_PEM))

    def test_other_labels_are_refused(self):
        for label in ("TRUSTED CERTIFICATE", "PUBLIC KEY", "CERTIFICATE REQUEST", "X509 CRL"):
            data = CERT_PEM.replace(b"CERTIFICATE", label.encode())
            self.assertEqual(common.pem_certificate_problems(data), [f"certificate has a '{label}' block, only CERTIFICATE is allowed"])

    def test_base64_must_decode(self):
        for body in ("@@@@", "abc", "QUJD=QUJD", "Zm9v!"):
            data = f"-----BEGIN CERTIFICATE-----\n{body}\n-----END CERTIFICATE-----\n".encode()
            self.assertEqual(common.pem_certificate_problems(data), ["certificate block 1: body is not valid base64"], body)

    def test_empty_body_and_non_sequence_der(self):
        self.assertEqual(common.pem_certificate_problems(b"-----BEGIN CERTIFICATE-----\n-----END CERTIFICATE-----\n"),
                         ["certificate block 1: body is empty"])
        self.assertEqual(cert_problems(b"\x31\x03abc"),
                         ["certificate block 1: body is not a valid X.509 certificate: not a SEQUENCE"])
        self.assertEqual(cert_problems(b"plain text"),
                         ["certificate block 1: body is not a valid X.509 certificate: not a SEQUENCE"])

    def test_second_block_is_numbered(self):
        bad = pem_text("CERTIFICATE", b"\x31\x00").encode()
        self.assertEqual(common.pem_certificate_problems(CERT_PEM + bad),
                         ["certificate block 2: body is not a valid X.509 certificate: not a SEQUENCE"])

    def test_text_outside_blocks_is_refused(self):
        for data in (b"junk\n" + CERT_PEM, CERT_PEM + b"trailing junk\n", CERT_PEM + b"\x00"):
            self.assertTrue(common.pem_certificate_problems(data), data)
        self.assertEqual(common.pem_certificate_problems(CERT_PEM + b"trailing junk\n"), ["certificate has text outside a PEM block"])

    def test_unpaired_markers(self):
        end = b"-----END CERTIFICATE-----\n"
        self.assertEqual(common.pem_certificate_problems(CERT_PEM + end), ["certificate has an END without a BEGIN"])
        unclosed = b"-----BEGIN CERTIFICATE-----\nMAMCAQA=\n"
        self.assertEqual(common.pem_certificate_problems(unclosed), ["certificate has an unclosed 'CERTIFICATE' block"])
        self.assertIn("certificate has a BEGIN inside an unclosed block", common.pem_certificate_problems(unclosed + CERT_PEM))
        mismatch = b"-----BEGIN CERTIFICATE-----\nMAMCAQA=\n-----END PUBLIC KEY-----\n"
        self.assertIn("certificate block 'CERTIFICATE' ends with 'PUBLIC KEY'", common.pem_certificate_problems(mismatch))

    def test_empty_and_blank_input_hold_no_certificate(self):
        for data in (b"", b"  \n\n\t\n"):
            self.assertEqual(common.pem_certificate_problems(data), ["certificate holds no PEM certificate block"])

    def test_non_ascii_is_refused(self):
        self.assertEqual(common.pem_certificate_problems(CERT_PEM + "é".encode()), ["certificate is not ASCII text"])

    def test_size_limit(self):
        at_limit = CERT_PEM + b" " * (common.MAX_REALM_CA_BYTES - len(CERT_PEM))
        self.assertEqual(common.pem_certificate_problems(at_limit), [])
        problems = common.pem_certificate_problems(at_limit + b" ")
        self.assertEqual(problems, [f"certificate is {common.MAX_REALM_CA_BYTES + 1} bytes, over the {common.MAX_REALM_CA_BYTES} byte limit"])

    def test_label_is_used_in_messages(self):
        self.assertEqual(common.pem_certificate_problems(b"", "client/realm/realm-ca.pem"),
                         ["client/realm/realm-ca.pem holds no PEM certificate block"])


class X509Tests(unittest.TestCase):
    def assertRefused(self, blob, reason):
        problems = cert_problems(blob)
        self.assertEqual(problems, [f"certificate block 1: body is not a valid X.509 certificate: {reason}"])

    def test_real_ec_and_rsa_certificates_pass(self):
        self.assertEqual(common.pem_certificate_problems(CERT_PEM), [])
        self.assertEqual(common.pem_certificate_problems(RSA_CERT_PEM), [])
        self.assertEqual(common.pem_certificate_problems(CERT_PEM + RSA_CERT_PEM), [])

    def test_the_synthetic_baseline_is_valid(self):
        self.assertEqual(cert_problems(build_cert()), [])

    def test_a_lone_sequence_tag_byte_is_not_a_certificate(self):
        self.assertRefused(b"0", "truncated element")
        self.assertEqual(common.pem_certificate_problems(b"-----BEGIN CERTIFICATE-----\nMA==\n-----END CERTIFICATE-----\n"),
                         ["certificate block 1: body is not a valid X.509 certificate: truncated element"])

    def test_relabeled_private_key_der_is_refused(self):
        integer = der(0x02, b"\x01")
        pkcs8 = der(0x30, der(0x02, b"\x00"), algorithm(), der(0x04, b"k" * 8))
        sec1 = der(0x30, integer, der(0x04, b"k" * 32), der(0xA0, der(0x06, b"\x2a\x03")), der(0xA1, der(0x03, b"\x00\x04")))
        pkcs1 = der(0x30, *[integer] * 9)
        for blob in (pkcs8, sec1, pkcs1):
            problems = cert_problems(blob)
            self.assertEqual(len(problems), 1)
            self.assertTrue(problems[0].startswith("certificate block 1: body is not a valid X.509 certificate"), problems)

    def test_real_certificates_cut_short_or_with_trailing_bytes_are_refused(self):
        for pem in (CERT_PEM, RSA_CERT_PEM):
            body = "".join(pem.decode().splitlines()[1:-1])
            blob = base64.b64decode(body)
            self.assertEqual(cert_problems(blob), [])
            self.assertEqual(len(cert_problems(blob[:-1])), 1)
            self.assertEqual(len(cert_problems(blob[:10])), 1)
            self.assertRefused(blob + b"\x00", "trailing bytes after the certificate")
            self.assertRefused(blob + blob, "trailing bytes after the certificate")

    def test_der_lengths_must_be_canonical(self):
        self.assertEqual(len(cert_problems(build_cert(serial=b"\x02\x81\x01\x01"))), 1)
        self.assertEqual(len(cert_problems(build_cert(serial=b"\x02\x82\x00\x01\x01"))), 1)
        self.assertEqual(len(cert_problems(build_cert(serial=b"\x02\x80\x01\x00\x00"))), 1)
        self.assertEqual(len(cert_problems(build_cert(serial=b"\x02\x85\x00\x00\x00\x00\x01\x01"))), 1)
        self.assertEqual(len(cert_problems(build_cert(serial=b"\x02\x05\x01"))), 1)
        self.assertEqual(len(cert_problems(build_cert(serial=b"\x1f\x01\x01"))), 1)

    def test_nested_garbage_inside_a_constructed_element_is_refused(self):
        self.assertEqual(len(cert_problems(build_cert(issuer=b"\x30\x03\x31\x05\x00"))), 1)
        self.assertEqual(len(cert_problems(build_cert(issuer=der(0x30, b"\x31")))), 1)

    def test_outer_must_hold_exactly_three_elements(self):
        self.assertRefused(build_cert(outer=[algorithm()]),
                           "a certificate holds exactly tbsCertificate, signatureAlgorithm and signatureValue")
        self.assertRefused(build_cert(outer=[algorithm(), der(0x03, b"\x00\x01"), der(0x03, b"\x00\x01")]),
                           "a certificate holds exactly tbsCertificate, signatureAlgorithm and signatureValue")

    def test_signature_algorithm_and_value(self):
        with_parameters = [der(0x30, der(0x06, b"\x2a\x03"), der(0x05, b"")), der(0x03, b"\x00\x01")]
        self.assertEqual(cert_problems(build_cert(outer=with_parameters)), [])
        for outer in ([der(0x31, der(0x06, b"\x2a")), der(0x03, b"\x00\x01")],
                      [der(0x30, der(0x02, b"\x01")), der(0x03, b"\x00\x01")],
                      [der(0x30), der(0x03, b"\x00\x01")],
                      [der(0x30, der(0x06, b"\x2a\x83")), der(0x03, b"\x00\x01")],
                      [der(0x30, der(0x06, b"")), der(0x03, b"\x00\x01")],
                      [der(0x30, der(0x06, b"\x2a"), der(0x05, b""), der(0x05, b"")), der(0x03, b"\x00\x01")],
                      [algorithm(), der(0x04, b"\x00\x01")],
                      [algorithm(), der(0x03, b"")],
                      [algorithm(), der(0x03, b"\x08\x01")],
                      [algorithm(), der(0x03, b"\x01")]):
            self.assertEqual(len(cert_problems(build_cert(outer=outer))), 1, outer)

    def test_version(self):
        for version in (b"", der(0xA0, der(0x02, b"\x00")), der(0xA0, der(0x02, b"\x01")), der(0xA0, der(0x02, b"\x02"))):
            self.assertEqual(cert_problems(build_cert(version=version)), [], version)
        for version in (der(0xA0, der(0x02, b"\x03")), der(0xA0, der(0x02, b"\x00"), der(0x02, b"\x00")), der(0xA0, der(0x04, b"\x00")),
                        der(0xA0), der(0xA0, der(0x02, b"\x00\x01"))):
            self.assertEqual(len(cert_problems(build_cert(version=version))), 1, version)

    def test_serial_number(self):
        for serial in (der(0x04, b"\x01"), der(0x02, b""), der(0x02, b"\x00\x01"), der(0x02, b"\xff\xff"), der(0x30, b"")):
            self.assertEqual(len(cert_problems(build_cert(serial=serial))), 1, serial)
        for serial in (der(0x02, b"\x00\x80"), der(0x02, b"\x7f"), der(0x02, b"\x00" + b"\xff" * 19)):
            self.assertEqual(cert_problems(build_cert(serial=serial)), [], serial)

    def test_tbs_signature_issuer_subject(self):
        for field in ("signature", "issuer", "subject"):
            for blob in (der(0x31), der(0x04, b"x"), b""):
                self.assertEqual(len(cert_problems(build_cert(**{field: blob}))), 1, (field, blob))

    def test_validity(self):
        generalized = der(0x30, der(0x18, b"20260101000000Z"), der(0x18, b"20360101000000Z"))
        mixed = der(0x30, der(0x17, b"260101000000Z"), der(0x18, b"20360101000000Z"))
        self.assertEqual(cert_problems(build_cert(validity=generalized)), [])
        self.assertEqual(cert_problems(build_cert(validity=mixed)), [])
        for validity in (der(0x30), der(0x30, der(0x17, b"260101000000Z")), der(0x31, der(0x17, b"x"), der(0x17, b"x")),
                         der(0x30, der(0x17, b"x"), der(0x17, b"x"), der(0x17, b"x")), der(0x30, der(0x04, b"x"), der(0x17, b"x")),
                         der(0x30, der(0x17, b""), der(0x17, b"x"))):
            self.assertEqual(len(cert_problems(build_cert(validity=validity))), 1, validity)

    def test_subject_public_key_info(self):
        good = der(0x30, algorithm(), der(0x03, b"\x07\x80"))
        self.assertEqual(cert_problems(build_cert(spki=good)), [])
        for spki in (der(0x30, algorithm()), der(0x30, algorithm(), der(0x03, b"\x00\x01"), der(0x03, b"\x00\x01")),
                     der(0x30, der(0x06, b"\x2a"), der(0x03, b"\x00\x01")), der(0x30, algorithm(), der(0x04, b"\x00\x01")),
                     der(0x30, algorithm(), der(0x03, b"")), der(0x30, algorithm(), der(0x03, b"\x08\x01")),
                     der(0x30, algorithm(), der(0x03, b"\x03")), der(0x31, algorithm(), der(0x03, b"\x00\x01"))):
            self.assertEqual(len(cert_problems(build_cert(spki=spki))), 1, spki)

    def test_optional_trailing_fields_in_ascending_order(self):
        unique_id, subject_id, extensions = der(0x81, b"\x00\x01"), der(0x82, b"\x00\x01"), der(0xA3, der(0x30))
        for extra in (unique_id, subject_id, extensions, unique_id + subject_id, unique_id + extensions,
                      unique_id + subject_id + extensions):
            self.assertEqual(cert_problems(build_cert(extra=extra)), [], extra)
        for extra in (extensions + unique_id, subject_id + unique_id, unique_id + unique_id, der(0x84, b"\x00"),
                      der(0xA0, b""), der(0x30), extensions + extensions, unique_id + der(0x02, b"\x01")):
            self.assertRefused(build_cert(extra=extra), "tbsCertificate has unexpected or misordered trailing fields")

    def test_a_tbs_missing_fields_is_refused(self):
        tbs = der(0x30, der(0x02, b"\x01"), algorithm(), NAME)
        self.assertRefused(der(0x30, tbs, algorithm(), der(0x03, b"\x00\x01")), "tbsCertificate is missing fields")

    def test_tbs_must_be_a_sequence(self):
        self.assertEqual(len(cert_problems(der(0x30, der(0x31), algorithm(), der(0x03, b"\x00\x01")))), 1)

    def test_deep_nesting_is_refused_not_crashed(self):
        deep = b"\x30\x00"
        for _ in range(40):
            deep = der(0x30, deep)
        self.assertRefused(build_cert(issuer=deep), "nested too deeply")


class HashAndPrivateKeyTests(Workspace):
    def scan(self, data):
        path = self.tmp / "scan.bin"
        path.write_bytes(data)
        return common.sha256_and_private_key(path)

    def test_clean_file(self):
        self.assertEqual(self.scan(CERT_PEM), (common.sha256_bytes(CERT_PEM), False))
        self.assertEqual(self.scan(b""), (common.sha256_bytes(b""), False))

    def test_key_file(self):
        for kind in KEY_KINDS:
            data = b"prefix\n" + private_key_pem(kind)
            self.assertEqual(self.scan(data), (common.sha256_bytes(data), True), kind)

    def test_marker_split_across_the_chunk_boundary(self):
        chunk = 1 << 20
        marker = b"-----BEGIN " + b"RSA " + b"PRIVATE" + b" KEY-----"
        for cut in (1, 5, len(marker) // 2, len(marker) - 1):
            data = b"x" * (chunk - cut) + marker + b"\n" + b"y" * 100
            self.assertEqual(self.scan(data), (common.sha256_bytes(data), True), cut)

    def test_marker_split_over_a_later_boundary_and_hash_spans_chunks(self):
        chunk = 1 << 20
        marker = b"-----BEGIN " + b"PRIVATE" + b" KEY-----"
        data = b"z" * (2 * chunk - 9) + marker + b"z" * 10
        self.assertEqual(self.scan(data), (common.sha256_bytes(data), True))

    def test_big_clean_file_spanning_chunks(self):
        data = b"-----BEGIN CERTIFICATE-----" * 3 + b"q" * (2 * (1 << 20) + 17)
        self.assertEqual(self.scan(data), (common.sha256_bytes(data), False))

    def test_matches_the_certificate_check(self):
        self.assertEqual(common.pem_certificate_problems(private_key_pem())[0], "certificate holds a private key")

    def test_mixed_case_headers_are_found_by_both_checks(self):
        for marker in (b"-----begin " + b"private" + b" key-----", b"-----Begin " + b"Rsa " + b"Private" + b" Key-----",
                       b"-----BEGIN " + b"ec " + b"PRIVATE" + b" KEY-----"):
            data = b"x\n" + marker + b"\n"
            self.assertEqual(self.scan(data), (common.sha256_bytes(data), True), marker)
            self.assertEqual(common.pem_certificate_problems(data)[0], "certificate holds a private key", marker)

    def test_longest_header_split_at_every_probe_across_the_chunk_boundary(self):
        chunk = 1 << 20
        marker = b"-----BEGIN " + b"A" * 63 + b" " + b"PRIVATE" + b" KEY-----"
        self.assertEqual(len(marker), 91)
        self.assertLessEqual(len(marker), common.PRIVATE_KEY_OVERLAP)
        for cut in (1, 30, 60, 90):
            data = b"x" * (chunk - cut) + marker + b"y" * 20
            self.assertEqual(self.scan(data), (common.sha256_bytes(data), True), cut)

    def test_label_over_the_bound_is_not_a_header_for_either_check(self):
        marker = b"-----BEGIN " + b"A" * 65 + b"PRIVATE" + b" KEY-----"
        self.assertIsNone(common.PRIVATE_KEY_RE.search(marker))
        self.assertEqual(self.scan(marker)[1], False)


class Spa1Tests(unittest.TestCase):
    def test_approved_rgba_header(self):
        data = RGBA_HEADER + b"\0" * (64 * 32 * 4)
        header, error = common.spa1_header(data)
        self.assertIsNone(error)
        self.assertEqual(header, {"version": 31, "frame_width": 64, "strip_width": 64, "height": 32, "frames": 1,
                                  "data_bytes": 64 * 32 * 4, "stride": 64})

    def test_approved_bc3_header(self):
        blocks = 4010 * 270 * 16
        data = BC3_HEADER + b"\0" * blocks
        header, error = common.spa1_header(data)
        self.assertIsNone(error)
        self.assertEqual(header["version"], 61)
        self.assertEqual((header["frame_width"], header["strip_width"], header["height"], header["frames"]), (1600, 16040, 1080, 10))
        self.assertEqual((header["data_bytes"], header["stride"]), (17323200, 1604))
        self.assertEqual(common.spa1_header(data[:-1])[0], None)

    def test_bc1_bc3_and_unknown_versions_from_the_builder(self):
        for version in (31, 57, 58, 61, 62, 99):
            header, error = common.spa1_header(spa1_bytes(20, 10, version, 2))
            self.assertIsNone(error, version)
            self.assertEqual((header["version"], header["frames"], header["frame_width"], header["stride"]), (version, 2, 10, 10))

    def test_block_formats_need_whole_blocks_rounded_up(self):
        data = spa1_bytes(5, 5, 57)
        self.assertEqual(len(data), 40 + 2 * 2 * 8)
        self.assertIsNone(common.spa1_header(data)[1])
        self.assertIsNotNone(common.spa1_header(data[:-1])[1])
        data = spa1_bytes(5, 5, 61)
        self.assertEqual(len(data), 40 + 2 * 2 * 16)
        self.assertIsNotNone(common.spa1_header(data[:-1])[1])

    def test_short_data(self):
        for length in (0, 1, 39):
            self.assertEqual(common.spa1_header(RGBA_HEADER[:length]), (None, f"sprite: {length} bytes, header needs 40"))

    def test_bad_magic(self):
        data = bytearray(spa1_bytes(4, 4))
        data[0:4] = b"SpA2"
        header, error = common.spa1_header(bytes(data))
        self.assertIsNone(header)
        self.assertEqual(error, "sprite: magic 53704132 is not SpA1")

    def test_png_is_not_a_sprite(self):
        self.assertIsNotNone(common.spa1_header(b"\x89PNG\r\n\x1a\n" + b"\0" * 100)[1])

    def test_truncated_payload(self):
        data = spa1_bytes(8, 8)
        self.assertIsNone(common.spa1_header(data)[1])
        self.assertEqual(common.spa1_header(data[:-1]), (None, "sprite: inconsistent header for 295 bytes"))

    def test_trailing_bytes_are_accepted_like_the_engine(self):
        self.assertIsNone(common.spa1_header(spa1_bytes(8, 8) + b"extra")[1])

    def test_frame_width_over_the_stride(self):
        data = bytearray(spa1_bytes(8, 8, 31, 2))
        data[6:8] = (5).to_bytes(2, "little")
        self.assertIsNotNone(common.spa1_header(bytes(data))[1])
        data[6:8] = (4).to_bytes(2, "little")
        self.assertIsNone(common.spa1_header(bytes(data))[1])

    def test_zero_frames_and_zero_frame_width(self):
        data = bytearray(spa1_bytes(8, 8))
        zero_frames = bytes(data[:20]) + bytes(4) + bytes(data[24:])
        self.assertIsNotNone(common.spa1_header(zero_frames)[1])
        zero_width = bytes(data[:6]) + bytes(2) + bytes(data[8:])
        self.assertIsNotNone(common.spa1_header(zero_width)[1])

    def test_more_frames_than_pixels_has_a_zero_stride(self):
        self.assertIsNotNone(common.spa1_header(spa1_bytes(2, 2, 31, 3))[1])


class ClientJsonTests(unittest.TestCase):
    def check(self, data):
        return common.client_json_problems(data)

    def test_approved_json_passes_and_names_both_sprites(self):
        problems, sprites = self.check(client_json())
        self.assertEqual(problems, [])
        self.assertEqual(sprites, {"backdrop": ("assets/backdrop.sprite", 0), "logo": ("assets/logo.sprite", 0)})

    def test_frame_index_is_returned(self):
        problems, sprites = self.check(login_with("logo", frame=3))
        self.assertEqual(problems, [])
        self.assertEqual(sprites["logo"], ("assets/logo.sprite", 3))

    def test_minimal_documents(self):
        for document in ({}, {"schemaVersion": 1}, {"login": {}}, {"realm": None},
                         {"login": {"backdrop": {"sprite": "a.SPRITE"}}}, {"login": {"logo": {"sprite": "a/b/c.sprite"}}}):
            problems, _ = self.check(json.dumps(document).encode())
            self.assertEqual(problems, [], document)
        _, sprites = self.check(b'{"login": {"logo": {"sprite": "l.sprite"}}}')
        self.assertEqual(sprites, {"logo": ("l.sprite", 0)})

    def test_explicit_null_login_is_refused_but_absent_is_fine(self):
        self.assertEqual(self.check(b'{"login": null}')[0], ["login must be an object"])
        self.assertEqual(self.check(b'{"schemaVersion": 1}')[0], [])

    def realm_check(self, realm):
        return self.check(client_json(realm=realm))[0]

    def test_a_valid_sidecar_realm_passes(self):
        self.assertEqual(self.realm_check(REALM), [])
        self.assertEqual(self.realm_check({"host": "realm.example.invalid"}), [])
        self.assertEqual(self.realm_check(realm_with(caCert="ca.crt", spkiPins=[PIN_A, PIN_B])), [])
        self.assertEqual(self.check(b'{"realm": null}')[0], [])

    def test_the_sidecar_realm_is_validated_in_full(self):
        cases = {
            "an empty realm": ({}, ["realm.host is required"]),
            "a list": ([], ["realm must be a JSON object"]),
            "a text": ("host", ["realm must be a JSON object"]),
            "an unknown field": (realm_with(bogus=1), ["realm has an unknown field 'bogus'"]),
            "a numeric host": (realm_with(host=5), ["realm.host must be text"]),
            "a host with a port": (realm_with(host="a.example.invalid:6112"),
                                   ["realm.host 'a.example.invalid:6112' must be a DNS name or IPv4 address without port or scheme"]),
            "a boolean port": (realm_with(port=True), ["realm.port must be 1-65535"]),
            "a zero port": (realm_with(port=0), ["realm.port must be 1-65535"]),
            "a text name": (realm_with(name=5), ["realm.name must be text"]),
            "a control name": (realm_with(name="a\nb"), ["realm.name must not contain control characters"]),
            "a numeric flag": (realm_with(quicOnly=1), ["realm.quicOnly must be true or false"]),
            "d2r without the rust gateway": (realm_with(rustGateway=False), ["realm.d2r requires realm.rustGateway"]),
            "a bad default mode": (realm_with(defaultMode="both"), ['realm.defaultMode must be "offline" or "online"']),
            "an upper-case pin": (realm_with(spkiPins=["A" * 64]), ["realm.spkiPins entry '" + "A" * 64 + "' must be 64 lower-case hex characters"]),
            "a doubled pin": (realm_with(spkiPins=[PIN_A, PIN_A]), [f"realm.spkiPins entry '{PIN_A}' is listed twice"]),
            "too many pins": (realm_with(spkiPins=[str(i) * 64 for i in range(5)]), ["realm.spkiPins allows at most 4 pins"]),
            "a non-list pin set": (realm_with(spkiPins=PIN_A), ["realm.spkiPins must be a list"]),
            "quicOnly without a CA": (without(REALM, "caCert", "spkiPins"),
                                      ["realm.quicOnly requires realm.caCert (the client fails closed without a realm CA root)"]),
            "a CA without quicOnly": (realm_with(quicOnly=False), ["realm.caCert and realm.spkiPins only apply with realm.quicOnly"]),
            "a numeric CA": (realm_with(caCert=5), ["realm.caCert must be text"]),
            "a non-cert CA": (realm_with(caCert="ca.key"), ["realm.caCert 'ca.key' must be a .pem or .crt file"]),
        }
        for what, (realm, expected) in cases.items():
            self.assertEqual(self.realm_check(realm), expected, what)

    def test_the_sidecar_ca_path_stays_inside_the_mod_folder(self):
        for path in ("../ca.pem", "a/../ca.pem", "/ca.pem", "a\\ca.pem", "c:ca.pem", "a//ca.pem", "./ca.pem", "a/\x07.pem"):
            expected = [f"realm.caCert '{path}' must be a relative path inside the mod folder (no '..', no absolute path)"]
            self.assertEqual(self.realm_check(realm_with(caCert=path)), expected, repr(path))

    def test_the_sidecar_ca_path_rules_differ_from_the_brand_rules_only_in_the_path_check(self):
        realm = realm_with(caCert="con/ca.pem")
        self.assertEqual(common.realm_problems(realm, sidecar=True), [])
        self.assertEqual(common.realm_problems(realm), ["realm.caCert 'con/ca.pem' must be a safe relative path to a .pem or .crt file"])
        self.assertEqual(common.realm_problems(realm_with(caCert="ca.der"), sidecar=True), ["realm.caCert 'ca.der' must be a .pem or .crt file"])

    def test_schema_version(self):
        for version in (2, 0, True, False, "1", 1.0, None):
            problems, _ = self.check(client_json(schemaVersion=version))
            self.assertEqual(len(problems), 1, version)
            self.assertIn("schemaVersion must be 1", problems[0])

    def test_unknown_top_level_and_login_keys(self):
        problems, _ = self.check(client_json(extra=1))
        self.assertEqual(problems, ["client.json: unknown key 'extra'"])
        document = copy.deepcopy(LOGIN_JSON)
        document["login"]["bogus"] = 1
        problems, _ = self.check(json.dumps(document).encode())
        self.assertEqual(len(problems), 1)
        self.assertIn("unknown key 'bogus'", problems[0])
        problems, _ = self.check(login_with("backdrop", color="red"))
        self.assertIn("login.backdrop: unknown key 'color'", problems[0])
        problems, _ = self.check(login_with("logo", color="red"))
        self.assertIn("login.logo: unknown key 'color'", problems[0])

    def test_png_and_other_sprite_paths_are_refused(self):
        problems, sprites = self.check(login_with("backdrop", sprite="assets/backdrop.png"))
        self.assertEqual(problems, ["login.backdrop: sprite path 'assets/backdrop.png': PNG is not supported, ship a SpA1 .sprite"])
        self.assertEqual(sprites, {"logo": ("assets/logo.sprite", 0)})
        for path in ("a.txt", "sprite", "a.sprite.png", "a.spritex"):
            problems, _ = self.check(login_with("logo", sprite=path))
            self.assertEqual(len(problems), 1, path)

    def test_traversal_absolute_and_backslash_paths_are_refused(self):
        for path in ("../a.sprite", "a/../b.sprite", "/a.sprite", "a\\b.sprite", "./a.sprite", "a/./b.sprite", "a//b.sprite",
                     "", "a/con.sprite", "C:/a.sprite", "a/b:c.sprite", "a\0b.sprite", "a/ .sprite "):
            problems, sprites = self.check(login_with("backdrop", sprite=path))
            self.assertEqual(len(problems), 1, repr(path))
            self.assertNotIn("backdrop", sprites)

    def test_sprite_must_be_a_string(self):
        for value in (5, None, ["a.sprite"]):
            problems, _ = self.check(login_with("logo", sprite=value))
            self.assertEqual(problems, ["login.logo.sprite must be a string"])
        document = copy.deepcopy(LOGIN_JSON)
        del document["login"]["logo"]["sprite"]
        problems, _ = self.check(json.dumps(document).encode())
        self.assertEqual(problems, ["login.logo.sprite must be a string"])

    def test_frame_must_be_a_non_negative_integer(self):
        for frame in (-1, 1.5, "0", True, None, 2 ** 32):
            problems, _ = self.check(login_with("backdrop", frame=frame))
            self.assertEqual(problems, ["login.backdrop.frame must be a non-negative integer"], repr(frame))

    def test_bad_fit(self):
        for fit in ("fill", "Cover", 1, None):
            problems, _ = self.check(login_with("backdrop", fit=fit))
            self.assertEqual(len(problems), 1, repr(fit))
            self.assertIn('login.backdrop.fit must be "cover", "contain" or "stretch"', problems[0])
        for fit in ("cover", "contain", "stretch"):
            self.assertEqual(self.check(login_with("backdrop", fit=fit))[0], [])

    def test_scale_must_be_positive_and_finite(self):
        for scale in (0, 0.0, -1, -0.5, "1", True, None, [1], 1e300, 10 ** 400, 1e-50, 1e-46, 1e40, 3.5e38, -1e-50):
            problems, sprites = self.check(login_with("logo", scale=scale))
            self.assertEqual(problems, ["login.logo.scale must be a positive finite number"], repr(scale))
            self.assertNotIn("logo", sprites)
        for scale in (1, 0.001, 1e30, 1e-40, 3.4e38):
            self.assertEqual(self.check(login_with("logo", scale=scale))[0], [])

    def test_non_finite_json_constants_are_refused(self):
        for text in ('{"login": {"logo": {"sprite": "a.sprite", "scale": NaN}}}',
                     '{"login": {"logo": {"sprite": "a.sprite", "scale": Infinity}}}',
                     '{"login": {"logo": {"sprite": "a.sprite", "offset": [-Infinity, 0]}}}'):
            problems, _ = self.check(text.encode())
            self.assertEqual(len(problems), 1, text)
            self.assertIn("is not valid JSON", problems[0])
        problems, _ = self.check(b'{"login": {"logo": {"sprite": "a.sprite", "scale": 1e999}}}')
        self.assertEqual(problems, ["login.logo.scale must be a positive finite number"])

    def test_vectors_need_two_finite_numbers(self):
        for key in ("anchor", "pivot", "offset"):
            for value in ([0.5], [0.5, 0.5, 0.5], "ab", [True, 0], [None, 0], ["0", 0], {"x": 1}):
                problems, _ = self.check(login_with("logo", **{key: value}))
                self.assertEqual(problems, [f"login.logo.{key} must be an array of two finite numbers"], f"{key}={value!r}")
            self.assertEqual(self.check(login_with("logo", **{key: [-3, 0.25]}))[0], [])
            self.assertEqual(self.check(login_with("logo", **{key: [1e-50, -1e30]}))[0], [])
            self.assertEqual(len(self.check(login_with("logo", **{key: [1e40, 0]}))[0]), 1)
            self.assertEqual(len(self.check(login_with("logo", **{key: [0, -3.5e38]}))[0]), 1)
            text = '{"login": {"logo": {"sprite": "a.sprite", "%s": [1e999, 0]}}}' % key
            self.assertEqual(self.check(text.encode())[0], [f"login.logo.{key} must be an array of two finite numbers"])

    def test_layer_and_login_types(self):
        for text in ('{"login": []}', '{"login": {"backdrop": 5}}', '{"login": {"logo": "a.sprite"}}'):
            self.assertEqual(len(self.check(text.encode())[0]), 1, text)
        problems, _ = self.check(b'{"login": {"panel": "yes"}}')
        self.assertEqual(problems, ["login.panel must be a boolean"])
        self.assertEqual(self.check(b'{"login": {"panel": false}}')[0], [])

    def test_texts_must_be_non_empty_strings(self):
        for key in ("serviceName", "title", "instructions"):
            self.assertEqual(self.check(json.dumps({"login": {key: "Text"}}).encode())[0], [])
            self.assertEqual(self.check(json.dumps({"login": {key: "  "}}).encode())[0], [f"login.{key} must not be empty"])
            self.assertEqual(self.check(json.dumps({"login": {key: 5}}).encode())[0], [f"login.{key} must be a string"])

    def test_not_an_object_or_not_json(self):
        for data in (b"[]", b"5", b"null", b'"x"'):
            self.assertEqual(self.check(data)[0], ["client.json must be an object"], data)
        for data in (b"", b"{", b"not json", b"\xff\xfe{}", b"\xef\xbb\xbf{}", b'{"a": 1,}'):
            problems, sprites = self.check(data)
            self.assertEqual(len(problems), 1, data)
            self.assertIn("client.json is not valid JSON", problems[0])
            self.assertEqual(sprites, {})

    def test_duplicate_keys_are_refused(self):
        for text in ('{"schemaVersion": 1, "schemaVersion": 1}', '{"login": {"logo": {"sprite": "a.sprite", "sprite": "b.sprite"}}}',
                     '{"realm": {"host": "a.example.invalid", "host": "b.example.invalid"}}', '{"realm": null, "realm": null}'):
            problems, _ = self.check(text.encode())
            self.assertEqual(len(problems), 1, text)
            self.assertIn("duplicate JSON key", problems[0])

    def test_many_keys_with_a_late_duplicate_are_checked_in_linear_time(self):
        body = ",".join(f'"k{i}": 1' for i in range(50000))
        problems, _ = self.check(("{" + body + ', "k0": 2}').encode())
        self.assertEqual(problems, ["client.json is not valid JSON: duplicate JSON key 'k0'"])

    def test_deeply_nested_json_is_a_problem_not_a_crash(self):
        self.assertEqual(self.check(b"[" * 2000 + b"]" * 2000), (["client.json must be an object"], {}))
        for data in (b"[" * 100000 + b"]" * 100000, b'{"a":' * 100000 + b"1" + b"}" * 100000, b"[" * 100000):
            problems, sprites = self.check(data)
            self.assertEqual(problems, ["client.json is not valid JSON: nested too deeply"], data[:6])
            self.assertEqual(sprites, {})

    def test_size_limit(self):
        padding = b" " * (common.MAX_CLIENT_JSON_BYTES - len(b"{}"))
        self.assertEqual(self.check(b"{}" + padding), ([], {}))
        problems, sprites = self.check(b"{}" + padding + b" ")
        self.assertEqual(problems, [f"client.json is {common.MAX_CLIENT_JSON_BYTES + 1} bytes, over the {common.MAX_CLIENT_JSON_BYTES} byte limit"])
        self.assertEqual(sprites, {})

    def test_invalid_layer_is_dropped_but_the_other_is_kept(self):
        problems, sprites = self.check(login_with("logo", scale=-1))
        self.assertEqual(len(problems), 1)
        self.assertEqual(sprites, {"backdrop": ("assets/backdrop.sprite", 0)})

    def test_limits_are_the_clients(self):
        self.assertEqual((common.MAX_SPRITE_BYTES, common.MAX_LOGIN_DIM, common.CLIENT_JSON), (16 * 1024 * 1024, 4096, "client.json"))
        self.assertFalse(math.isnan(0.0))


class AssetLockTests(unittest.TestCase):
    def lock(self, **changes):
        lock = {"schemaVersion": 1, "set": "login-art", "counts": {"sprites": 2},
                "files": [{"path": "assets/backdrop.sprite", "sha256": PIN_A, "size": 10},
                          {"path": "assets/logo.sprite", "sha256": PIN_B, "size": 20}]}
        lock.update(changes)
        return lock

    def test_valid_lock(self):
        self.assertEqual(common.asset_lock_problems(self.lock()), [])
        self.assertEqual(common.asset_lock_problems(self.lock(counts={})), [])
        self.assertEqual(common.asset_lock_problems(self.lock(files=[{"path": "a", "sha256": PIN_A, "size": 0}])), [])
        self.assertEqual(common.asset_lock_problems(self.lock(set="a" * 64)), [])

    def test_not_an_object_or_wrong_keys(self):
        for value in (None, [], "x", 1):
            self.assertEqual(common.asset_lock_problems(value), ["assets.lock.json must be a JSON object"])
        self.assertEqual(common.asset_lock_problems({**self.lock(), "extra": 1}),
                         ["assets.lock.json must hold exactly schemaVersion, set, counts and files"])
        missing = self.lock()
        del missing["counts"]
        self.assertEqual(len(common.asset_lock_problems(missing)), 1)

    def test_schema_version(self):
        for version in (2, 0, True, "1", 1.0, None):
            self.assertEqual(common.asset_lock_problems(self.lock(schemaVersion=version)), ["assets.lock.json: schemaVersion must be 1"], version)

    def test_set_name(self):
        for name in ("", "Login", "a_b", "a b", "a" * 65, 5, None, "a\n"):
            self.assertEqual(common.asset_lock_problems(self.lock(set=name)), ["assets.lock.json: set must match [a-z0-9-]{1,64}"], repr(name))

    def test_counts(self):
        for counts in ([], None, {"": 1}, {"a": -1}, {"a": True}, {"a": 1.5}, {"a": "1"}, {1: 1}):
            self.assertEqual(len(common.asset_lock_problems(self.lock(counts=counts))), 1, counts)
        self.assertEqual(common.asset_lock_problems(self.lock(counts={"a": 0, "b": 5})), [])

    def test_files_must_be_a_non_empty_list(self):
        for files in ([], None, {}, "x"):
            self.assertEqual(common.asset_lock_problems(self.lock(files=files)), ["assets.lock.json: files must be a non-empty list"], files)

    def test_file_entry_keys(self):
        for entry in ({"path": "a", "sha256": PIN_A}, {"path": "a", "sha256": PIN_A, "size": 1, "extra": 1}, "a", None):
            self.assertEqual(common.asset_lock_problems(self.lock(files=[entry])),
                             ["assets.lock.json: every file entry must hold exactly path, sha256 and size"])

    def test_paths_must_be_safe_relative(self):
        for path in ("", "/a", "../a", "a/../b", "a\\b", "a//b", "a/con", "a/b:c", 5, None):
            problems = common.asset_lock_problems(self.lock(files=[{"path": path, "sha256": PIN_A, "size": 1}]))
            self.assertEqual(problems, [f"assets.lock.json: path {path!r} must be a safe relative /-separated path"], repr(path))

    def test_paths_must_be_sorted_and_unique(self):
        a, b = {"path": "a.sprite", "sha256": PIN_A, "size": 1}, {"path": "b.sprite", "sha256": PIN_B, "size": 2}
        self.assertEqual(common.asset_lock_problems(self.lock(files=[b, a])), ["assets.lock.json: files must be sorted by path"])
        self.assertEqual(common.asset_lock_problems(self.lock(files=[a, a])), ["assets.lock.json: files hold a path twice"])
        upper = {"path": "A.sprite", "sha256": PIN_B, "size": 2}
        problems = common.asset_lock_problems(self.lock(files=[upper, a]))
        self.assertEqual(problems, ["assets.lock.json: 'a.sprite' and 'A.sprite' differ only by case"])
        problems = common.asset_lock_problems(self.lock(files=[a, upper]))
        self.assertIn("assets.lock.json: 'A.sprite' and 'a.sprite' differ only by case", problems)
        self.assertIn("assets.lock.json: files must be sorted by path", problems)

    def test_sorting_is_by_code_point(self):
        files = [{"path": p, "sha256": PIN_A, "size": 1} for p in ("B", "a")]
        self.assertEqual(common.asset_lock_problems(self.lock(files=files)), [])

    def test_sha256(self):
        for digest in ("", "A" * 64, "a" * 63, "g" * 64, None, 5, "a" * 64 + "\n"):
            problems = common.asset_lock_problems(self.lock(files=[{"path": "a", "sha256": digest, "size": 1}]))
            self.assertEqual(problems, ["assets.lock.json: sha256 of 'a' must be 64 lower-case hex characters"], repr(digest))

    def test_size(self):
        for size in (-1, True, False, 1.0, "1", None):
            problems = common.asset_lock_problems(self.lock(files=[{"path": "a", "sha256": PIN_A, "size": size}]))
            self.assertEqual(problems, ["assets.lock.json: size of 'a' must be a non-negative integer"], repr(size))


class ConstantsTests(unittest.TestCase):
    def test_values(self):
        self.assertEqual(common.STABLE_CHANNEL, "stable")
        self.assertEqual(common.DEV_ONLY_SUFFIX, "-dev-menu")
        self.assertEqual(common.REALM_CA_PATH, "client/realm/realm-ca.pem")
        self.assertEqual((common.MAX_REALM_CA_BYTES, common.MAX_SPKI_PINS), (1 << 20, 4))
        self.assertEqual(common.PLAY_MODES, ("offline", "online"))
        self.assertEqual(common.REALM_KEYS, {"name", "host", "port", "rustGateway", "d2r", "quicOnly", "caCert", "spkiPins", "defaultMode"})
        self.assertEqual(common.CERT_SUFFIXES, (".pem", ".crt", ".cer"))
        self.assertEqual(common.KEY_SUFFIXES, (".key", ".p12", ".pfx", ".p8"))
        self.assertEqual(common.ASSET_LOCK, "assets.lock.json")
        self.assertGreaterEqual(common.PRIVATE_KEY_OVERLAP, 91)

    def test_fixtures_are_valid(self):
        self.assertEqual(common.realm_problems(REALM), [])
        self.assertEqual(common.client_json_problems(client_json())[0], [])
        self.assertTrue(common.is_dev_only_mod(DEV_MOD))
        self.assertEqual(common.pem_certificate_problems(CERT_PEM), [])
        self.assertTrue(common.PRIVATE_KEY_RE.search(private_key_pem()))
        self.assertFalse(common.PRIVATE_KEY_RE.search(CERT_PEM))


class AddReleaseFileTests(Workspace):
    def manifest(self, release):
        return json.loads((release / "release-manifest.json").read_text())

    def test_adds_a_file_and_stays_verifiable(self):
        release = self.package()
        before = self.manifest(release)
        self.add_release_file(release, "client/realm/realm-ca.pem", CERT_PEM)
        manifest = self.manifest(release)
        paths = [f["path"] for f in manifest["files"]]
        self.assertEqual(paths, sorted(paths))
        self.assertIn("client/realm/realm-ca.pem", paths)
        self.assertEqual(manifest["fileCount"], before["fileCount"] + 1)
        self.assertEqual(manifest["totalSize"], before["totalSize"] + len(CERT_PEM))
        digest = common.sha256_bytes(CERT_PEM)
        self.assertEqual((release / "objects" / digest[:2] / digest).read_bytes(), CERT_PEM)
        self.assertEqual(self.verify(release), [])

    def test_replaces_a_file_and_drops_its_orphaned_object(self):
        release = self.package()
        self.add_release_file(release, "client/realm/realm-ca.pem", CERT_PEM)
        other = RSA_CERT_PEM
        count = self.manifest(release)["fileCount"]
        self.add_release_file(release, "client/realm/realm-ca.pem", other)
        manifest = self.manifest(release)
        self.assertEqual(manifest["fileCount"], count)
        self.assertEqual(manifest["totalSize"], sum(f["size"] for f in manifest["files"]))
        old = common.sha256_bytes(CERT_PEM)
        self.assertFalse((release / "objects" / old[:2] / old).exists())
        self.assertEqual(self.verify(release), [])

    def test_keeps_an_object_still_used_by_another_path(self):
        release = self.package()
        self.add_release_file(release, "client/realm/a.pem", CERT_PEM)
        self.add_release_file(release, "client/realm/b.pem", CERT_PEM)
        self.add_release_file(release, "client/realm/a.pem", RSA_CERT_PEM)
        digest = common.sha256_bytes(CERT_PEM)
        self.assertTrue((release / "objects" / digest[:2] / digest).exists())
        self.assertEqual(self.verify(release), [])


if __name__ == "__main__":
    unittest.main()
