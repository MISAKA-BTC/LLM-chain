"""Stage fresh isolated recovery checks and bind unsigned supplier requests."""


# setup_common is generated outside the repository after the ROLE CLI transform.
# The session copies the reviewed source, never imports a mutable live checkout.
_RECOVERY_MESH = """
    def recovery_mesh(self, deadline):
        WsRpc, _, CutMoved = runtime.imports()
        from testnet12_lifecycle_preflight import candidate_connections
        expected = read(self.gate)['eightCandidateObservation']['mesh']
        rows = runtime.nodes()
        require(len(rows) == 8 and expected['candidates'] == 8 and expected['fullMesh'] is True,
                'missing original eight-node mesh')
        try:
            with ExitStack() as stack:
                peers = [stack.enter_context(closing(WsRpc(port=row['ports']['json'], timeout=3))) for row in rows]
                mesh = candidate_connections(peers, self.cfg, deadline)
        except (CutMoved, OSError):
            return False
        except RuntimeError as error:
            if str(error) in ('the server closed during the handshake', 'the server closed the connection',
                              'the server sent a close frame'):
                return False
            raise
        except ValueError as error:
            if str(error) in ('candidate has no peers or duplicate connections',
                              'eight-candidate full mesh is incomplete',
                              'node is not synced or has no peer identity'):
                return False
            raise
        fields = ('peer', 'genesis', 'params', 'schedule', 'importEpoch')
        def identities(view):
            return [[node[k] for k in fields] for node in view['nodes']]
        require(mesh['fullMesh'] is True and mesh['candidates'] == len(mesh['nodes']) == 8
                and identities(mesh) == identities(expected), 'recovery mesh identities changed')
        return True
"""


def _stage_recovery(source):
    def change(old, new):
        nonlocal source
        if source.count(old) != 1:
            raise ValueError("unexpected recovery observation template")
        source = source.replace(old, new)

    # DAA 40 opens TB1. The ROLE fence at 41 forces existing connections to
    # renegotiate. Wait on reads only, before even writing the first intent.
    change("        if (minimum, deadline) == (40, 103):",
           "        if deadline == 103:")
    if source.count("snap = runtime.snapshot(timeout=120, deadline=deadline)") != 1:
        raise ValueError("unexpected recovery snapshot bounds")
    change("        if h['daa'] < minimum:", """        if deadline == 103:
            self.same_observers(snap)
            role = self.manifest['commonRoleReleaseV2']['descriptor']
            require(role['genesis'] == self.g and type(role['activation_daa']) is int
                    and role['activation_daa'] == 41, 'wrong isolated ROLE boundary')
            if h['parentDaa'] < role['activation_daa']:
                require(minimum == 40, 'selected branch moved behind ROLE boundary')
                return None
        if h['daa'] < minimum:""")
    change("    def wait_daa(self, minimum, deadline):", _RECOVERY_MESH + """
    def wait_daa(self, minimum, deadline):""")
    change("            if s:\n                return s", """            if s:
                if (minimum, deadline) != (40, 103):
                    return s
                if self.recovery_mesh(deadline):
                    # Discard the pre-mesh sample. Recheck the selected and
                    # virtual deadlines, branch, observers and stop markers.
                    return self.cut(deadline)""")
    compile(source, 'initial-setup/setup_common.py', 'exec')
    return source


def _stage_source(source, filename):
    # Only the award follower needs the source producer's own selected tip.
    # The producer restarts after finite setup, so sample the current peer.
    if filename == 'panel-worker-preparation/seal_from_miner.py':
        changes = [
            ("    for initial,entry,record in zip", '''    import sys
    sys.path.insert(0, str(root.parent))
    try:
        import runtime_common as runtime
    finally:
        sys.path.pop(0)
    require(Path(runtime.__file__).resolve()==root.parent/'runtime_common.py','unexpected runtime module')
    source=read(root.parent/'claim-worker-launch/source-producer.json')
    require(source['genesis']==cfg['genesis'] and type(source['node']) is int and source['node']==0,
            'different source producer')
    info=runtime.rpc(source['node'],'getInfo')
    producer_peer=info['p2pId']
    require(info['isSynced'] is True and isinstance(producer_peer,str) and producer_peer.strip(),
            'source producer unavailable')
    for initial,entry,record in zip'''),
            ("('award',2)", "('award',source['node'])"),
            ("directory=out['sourceDirectory'],max_requests=maximum",
             "directory=out['sourceDirectory'],max_requests=maximum,session_max_requests=maximum,expected_producer_peer=producer_peer"),
        ]
    else:
        changes = [("    save('node-processes.json', facts)", '''    grants = []
    for follower in workers[1:]:
        operation = read(follower['request']['path'])['operation']
        if operation['stage'] == 'award':
            grants.append(operation['source_authority'])
            need(follower['node'] == producers[0] and
                 grants[-1]['expected_producer_peer'] == facts[producers[0]]['peerId'] and
                 grants[-1]['max_requests'] == grants[-1]['session_max_requests'] == 3, 'source producer or grant changed after preparation')
    need(len(grants) == 2, 'missing source producer grants')
    save('node-processes.json', facts)''')]
    for old, new in changes:
        if source.count(old) != 1:
            raise ValueError("unexpected source producer template: " + filename)
        source = source.replace(old, new)
    compile(source, filename, 'exec')
    return source


def stage_authority(source, filename):
    if filename in ('panel-worker-preparation/seal_from_miner.py', 'worker-attach/attach.py'):
        return _stage_source(source, filename)
    if filename == 'initial-setup/setup_common.py':
        return _stage_recovery(source)
    if filename == 'initial-setup/test_recovery_wait.py':
        # The inherited lag fixture used a pre-fence tip and initially tested
        # only wait_daa. Repeat its 21.54s skew on the pre-sign read as well.
        for old, new in (
            ("  self.now=0.0", """  self.ctx.manifest=dict(commonRoleReleaseV2=dict(descriptor=dict(genesis='test',activation_daa=41)))
  self.ctx.same_observers=lambda s:self.assertEqual(len(s['nodes']),4)
  self.now=0.0"""),
            ("schedule='s',daa=daa)", "schedule='s',daa=daa,parentDaa=daa-1)"),
            ("with self.assertRaisesRegex(ValueError,'four selected tips differ'):self.watch(21.54,minimum=0)",
             "self.assertTrue(self.watch(21.54,minimum=0,daa=42))"),
            ("self.assertTrue(self.watch(21.54))", """self.assertIsNone(self.watch(21.54))
  self.assertIsNone(self.watch(0,daa=41))
  self.assertTrue(self.watch(0,daa=42))"""),
        ):
            if source.count(old) != 1:
                raise ValueError("unexpected recovery lag fixture")
            source = source.replace(old, new)
        compile(source, filename, 'exec')
        return source
    if filename == 'miner-worker-preparation/prepare.py':
        # Keep the initial structural check. The inspected source can advance
        # on a separate ROLE duty before this Job is selected.
        needle = "lot=lot, principal=20165333013,"
        replacement = "lot='next_selected', principal=20165333013,"
    elif filename == 'prepare_eight_workers.py':
        needle = "need(supplier['bond']['index'] == supplier_index and supplier['principal']"
        replacement = "need(supplier['lot'] == 'next_selected' and supplier['bond']['index'] == supplier_index and supplier['principal']"
    else:
        return source
    if source.count(needle) != 1:
        raise ValueError("unexpected fresh supplier authority template")
    result = source.replace(needle, replacement)
    compile(result, filename, 'exec')
    return result
