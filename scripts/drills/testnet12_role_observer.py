"""Stage the isolated read-only ROLE observer before sealing the launch manifest."""
from pathlib import Path


def stage_observer(source):
    """Keep the one-shot deadline and require the exact peer generation."""
    def update(old, new):
        nonlocal source
        if source.count(old) != 1:
            raise ValueError("unexpected ROLE controller template")
        source = source.replace(old, new)

    update('        nodes=read(SESSION/"local-nodes.json")["node"][:4]', '''
        topology = SESSION / "local-nodes.json"
        while not topology.is_file():
            if (CONTROL/"exit.json").exists() or (SESSION/"STOP").exists() or time.time_ns() >= stop_ns:
                state["lastUnavailable"] = "session closed before topology publication"
                return
            time.sleep(.25)
        need(not topology.is_symlink(), "unexpected topology link")
        nodes = read(topology)["node"][:4]''')
    update('''        identities=runtime/"ordinary-workers/node-processes.json"
        if identities.is_file():
            active=read(identities)
            need([n["node"] for n in active[:4]]==list(range(4)),"wrong active observer order")
            expected.append([n["peerId"] for n in active[:4]])''', '''
        if (runtime/"active-topology.json").exists():
            admitted = runtime/"worker-inspection/node-processes.json"
            ready = runtime/"eight-holder-services-ready.json"
            if not admitted.is_file() or not ready.is_file():
                raise RuntimeError("waiting for the inspected holder identities")
            active = read(admitted)
            actual = read(runtime/"active-processes.json")
            selected_fleet = read(ready)["selected"]
            ids = [row["peerId"] for row in active]
            need(len(ids) == len(set(ids)) == 8 and all(isinstance(i, str) and i for i in ids)
                 and [n["node"] for n in active] == list(range(8))
                 and [{k:v for k,v in n.items() if k != "peerId"} for n in active] == actual
                 and selected_fleet["genesis"] == profile["genesis"]
                 and [n["peer"] for n in selected_fleet["nodes"]] == ids[:4],
                 "holder identities differ from inspected processes or selected fleet")
            live = runtime/"ordinary-workers/node-processes.json"
            need(not live.exists() or read(live) == active, "worker handoff changed inspected peers")
            expected = [ids[:4]]''')
    charge = '''        counts[token]=counts.get(token,0)+1
        need(counts[token]<=4, "proof retry budget reached for selected carrier")'''
    update(charge, '')
    update('        return assess(peers,carrier,profile,expected,gen,deadline,aid)',
           charge+'\n        return assess(peers,carrier,profile,expected,gen,deadline,aid)')
    compile(source, "<staged-role-observer>", "exec")
    return source


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("template", type=Path)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    content = stage_observer(args.template.read_text())
    with args.destination.open("x") as file:
        file.write(content)
