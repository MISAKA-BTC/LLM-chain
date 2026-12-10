import hashlib
import unittest
from unittest.mock import Mock

from install_remaining_owner_drills import contents
from replacement_operator_identity import replacement_identity, replacement_ids, self_operated_registration


class ReplacementIdentity(unittest.TestCase):
    def setUp(self):
        self.public = bytes(range(256))*10 + bytes(range(32))
        self.ids = replacement_ids(self.public)
        self.legacy = {"publicKeyHex":self.public.hex(), "operatorId":self.ids["validatorId"]}
        self.v1 = "same-claim-four-replacement-keys-v1"
        self.v2 = "same-claim-four-replacement-keys-v2"

    def test_native_domains_and_original_receipt(self):
        self.assertEqual(self.ids["validatorId"], hashlib.blake2b(self.public).hexdigest())
        size = (2592).to_bytes(8,"little")
        self.assertEqual(self.ids["operatorId"], hashlib.blake2b(size+self.public,key=b"misaka-palw/state-v2/operator-id/v1").hexdigest())
        self.assertNotEqual(*self.ids.values())
        current = replacement_identity(self.legacy, self.v1)
        self.assertEqual(current, {**self.legacy, **self.ids})
        self.assertEqual(self.legacy["operatorId"], self.ids["validatorId"])
        self.assertEqual(replacement_identity(current,self.v2),current)

    def test_domains_are_not_interchangeable(self):
        with self.assertRaises(ValueError):
            replacement_identity({**self.legacy,"operatorId":self.ids["operatorId"]},self.v1)
        with self.assertRaises(ValueError):
            replacement_identity({**self.legacy,"validatorId":self.ids["validatorId"]},self.v2)
        with self.assertRaises(ValueError):
            replacement_ids(self.public[:-1])

    def test_explicit_delegation_does_not_match_self_operated_registration(self):
        prefix = bytes.fromhex("01000000000000") + bytes(64)
        encoded = len(self.public).to_bytes(4,"little") + self.public
        self.assertEqual(self_operated_registration(prefix+encoded+encoded,self.public),self.ids)
        with self.assertRaises(ValueError):
            self_operated_registration(prefix+encoded+encoded[:-1]+bytes([255]),self.public)

    def test_installed_normal_calls_compare_palw_identity(self):
        import sys
        raw = contents()["normal_owner_replacement_v6.py"]
        from install_remaining_owner_drills import EV
        with unittest.mock.patch.object(sys,"path",[str(EV),*sys.path]):
            mod = {"__name__":"replacement_v6_fixture", "__file__":str(EV/"normal_owner_replacement_v6.py")}
            exec(compile(raw,mod["__file__"],"exec"),mod)
        # Exercise the pre-signing duplicate check in the real repair entrypoint.
        owners=[{"status":"active","ownerPublicKeySha256":"other","operatorId":str(i)} for i in range(4)]
        owners[1]["operatorId"]=self.ids["operatorId"]
        mod["current"]=Mock(return_value=({},dict(enumerate(owners))))
        mod["all_retired"]=Mock(return_value=list(range(8)))
        mod["repair_reserve"]=Mock(side_effect=AssertionError("duplicate reached funding evaluation"))
        row={**replacement_identity(self.legacy,self.v1),"publicKeySha256":hashlib.sha256(self.public).hexdigest()}
        with self.assertRaisesRegex(RuntimeError,"unregistered"):
            mod["repair_source"](None,[],{},row,[],0)
        mod["repair_reserve"].assert_not_called()


if __name__ == "__main__":
    unittest.main()
