import unittest

from compare_decoder_backends import compare


def trial(metal_role):
    data = {k: "fixed" for k in ("artifact_sha256", "runtime_sha256", "tokenizer_sha256",
                                 "jobs_sha256", "frame_sha256", "records_sha256", "readout_sha256")}
    data.update(decoder_spec={"digest": "fixed"}, worker_limits={"kv_disk_bytes": 1024},
                attempts=[{"ticket": "ticket"}], published_storage={}, positions_per_second={},
                sampled_readout={"position": 1, "material_and_check_seconds": 1},
                terminal_checks=[{"record": 0, "material_and_check_seconds": 2}])
    for role in ("producer", "panel"):
        gpu = role == metal_role
        data[role + "_metal"] = {"answered_calls": 1, "buffer_budget_bytes": 100,
                                 "shared_weights_requested": True} if gpu else None
        data[role + "_weights"] = dict(budget_bytes=100, pin_below_bytes=10,
                                       projection_cache_limit_bytes=20, projection_cache_bytes=15)
        data[role + "_seconds"] = 3 if gpu else 6
        data["published_storage"][role] = {"budget_bytes": 100}
        data["positions_per_second"][role] = {"prefill": 8 if gpu else 2, "decode": 0}
    return data


class CompareBackends(unittest.TestCase):
    def test_matched_roles(self):
        cpu, metal = trial("panel"), trial("producer")
        metal["terminal_checks"][0]["material_and_check_seconds"] = 45
        for role in compare(cpu, metal)["roles"].values():
            self.assertEqual(role["worker_speedup"], 2)
            self.assertEqual(role["positions_per_second_speedup"], {"prefill": 4, "decode": None})

    def test_mismatched_runs(self):
        for key, field, value in (("worker_limits", "kv_disk_bytes", 8), ("producer_weights", "budget_bytes", 6),
                                  ("sampled_readout", "position", 2), ("producer_metal", "answered_calls", 0),
                                  ("producer_metal", "buffer_budget_bytes", 101)):
            with self.subTest(key=key, field=field):
                metal = trial("producer")
                metal[key][field] = value
                with self.assertRaises(ValueError):
                    compare(trial("panel"), metal)
        metal = trial("producer")
        metal["attempts"][0]["ticket"] = "different"
        with self.assertRaisesRegex(ValueError, "attempts"):
            compare(trial("panel"), metal)

    def test_changed_complete_trace_or_local_evidence(self):
        for field in ("records_sha256", "end", "readout"):
            with self.subTest(field=field):
                metal = trial("producer")
                if field == "records_sha256":
                    metal[field] = "different"
                elif field == "end":
                    metal["terminal_checks"][0]["opening_sha256"] = "different"
                else:
                    metal["sampled_readout"]["row_evidence_sha256"] = "different"
                with self.assertRaises(ValueError):
                    compare(trial("panel"), metal)

    def test_external_worker_cannot_be_used_as_cpu_baseline(self):
        cpu = trial("panel")
        cpu["producer_projection_worker"] = {"acknowledged_dispatches": 10}
        with self.assertRaisesRegex(ValueError, "external projection worker"):
            compare(cpu, trial("producer"))

    def test_wgpu_swapped_roles(self):
        def external(role):
            data = trial(role)
            data[role + "_metal"] = None
            data["projection_helper_sha256"] = {role: "a" * 64}
            data[role + "_projection_worker"] = dict(acknowledged_dispatches=3, tile_bytes=32,
                shared_pool_capacity_bytes=None, host_workspace_bytes=256,
                adapter={"name": "GPU", "backend": "Metal", "device_type": "IntegratedGpu"})
            return data

        cpu, gpu = external("panel"), external("producer")
        result = compare(cpu, gpu, "wgpu")
        self.assertEqual(result["wgpu"]["helper_sha256"], "a" * 64)
        for role in result["roles"].values():
            self.assertEqual(role["wgpu_worker_seconds"], 3)
            self.assertEqual(role["worker_speedup"], 2)
        for key, value in (("acknowledged_dispatches", 0), ("tile_bytes", 64), ("min_weight_bytes", 128),
                           ("shared_pool_capacity_bytes", 512), ("host_workspace_bytes", 1),
                           ("adapter", {"name": "other", "backend": "Vulkan", "device_type": "DiscreteGpu"}),
                           ("adapter", {"name": "software", "backend": "Vulkan", "device_type": "Cpu"})):
            with self.subTest(key=key), self.assertRaises(ValueError):
                other = external("producer")
                other["producer_projection_worker"][key] = value
                compare(cpu, other, "wgpu")
        gpu["projection_helper_sha256"]["producer"] = "b" * 64
        with self.assertRaisesRegex(ValueError, "configuration"):
            compare(cpu, gpu, "wgpu")
