"""Check the release graph parser with local records, without running Cargo."""
import unittest

import testnet12_release_features as release


class ReleaseGraph(unittest.TestCase):
    def setUp(self):
        self.graph = "".join(f"{name} v1.1.0|default\n" for name in sorted(release.REQUIRED))

    def test_public_graph_rejects_private_node_cli_and_worker_features(self):
        fixtures = {
            "kaspad": ("private-integration-config", "private-integration-clock", "devnet-prealloc", "rfc12-import-failpoints"),
            "misaka-cli": ("private-paid-fixture", "paid-devnet"),
            "misaka-palw-remote": ("private-tb1-tir", "private-tb1-generation"),
            "kaspa-consensus-core": ("private-integration-config", "devnet-prealloc"),
            "kaspa-core": ("test-clock",),
            "kaspa-consensus": ("private-integration-config", "rfc12-import-failpoints",
                                "g14-t-campaign-merged", "g14-t-campaign-intended-api"),
        }
        for package, features in fixtures.items():
            for feature in features:
                for suffix in ("", " (*)"):
                    with self.subTest(package=package, feature=feature, suffix=suffix):
                        with self.assertRaisesRegex(ValueError, feature):
                            release.verify(self.graph + f"{package} v1.1.0 (/tmp/source)|default,{feature}{suffix}")

    def test_lattice_override_in_a_repeated_core_node(self):
        with self.assertRaisesRegex(ValueError, "test-lattice-windows"):
            release.verify(self.graph + "kaspa-consensus-core v1.1.0 (/tmp/core)|evm,test-lattice-windows (*)")

    def test_private_probe_and_native_test_api_are_package_specific(self):
        release.verify(self.graph + "unrelated v1|private-probe,test-utils")
        for package, feature in (("kaspa-wallet-keys", "test-utils"), ("kaspa-testing-integration", "private-probe")):
            with self.subTest(package=package), self.assertRaisesRegex(ValueError, feature):
                release.verify(self.graph + f"{package} v1|{feature}")

    def test_no_partial_or_malformed_graph(self):
        release.verify(self.graph)
        with self.assertRaisesRegex(ValueError, "incomplete"):
            release.verify(self.graph.split("\n", 1)[1])
        with self.assertRaisesRegex(ValueError, "invalid"):
            release.verify(self.graph + "malformed")
