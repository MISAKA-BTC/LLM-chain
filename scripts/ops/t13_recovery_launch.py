"""Validate a four-seat command plan independently of parse-only smoke cases.

Input contains seats (four lists in canonical order), recovery (one proposal, predecessor
authorizations, funding, submission and review), and topups (zero or more quote/send pairs). Values
are argv vectors, excluding the executable. Paths are interpreted as POSIX
paths on the named hosts, never opened. No shell expansion or command dispatch.
"""
from pathlib import PurePosixPath


def need(ok, reason):
    if not ok:
        raise ValueError(reason)


def rows_for_launch(plan):
    need(isinstance(plan, dict) and set(plan) == {"seats", "recovery", "topups"}, "invalid launch plan")
    seats = plan["seats"]
    need(isinstance(seats, list) and len(seats) == 4, "expected four seats")
    groups = [plan["recovery"]] + seats + [plan["topups"]]
    need(all(isinstance(g, list) for g in groups), "invalid command group")
    rows = [r for group in groups for r in group]
    need(0 < len(rows) <= 256 and all(isinstance(r, list) and r and
         all(isinstance(t, str) and t and "\0" not in t for t in r) for r in rows), "invalid arguments")
    # The handoff checker compares option names and values as separate tokens.
    need(not any(t.startswith("--") and "=" in t for row in rows for t in row),
         "use separate option and value tokens")
    return rows


def opt(row, flag):
    need(row.count(flag) == 1 and row[-1] != flag, "missing or ambiguous " + flag)
    return row[row.index(flag) + 1]


def path(row, flag):
    p = PurePosixPath(opt(row, flag))
    need(".." not in p.parts and p.name, "unsafe or empty command path")
    return p


def check_launch(plan, routes):
    rows = rows_for_launch(plan)
    need(len(routes) == len(rows), "missing parsed command")
    cursor = iter(routes)
    networks, profiles, written = set(), set(), set()
    grants, duties = set(), set()

    def commands(group):
        for argv in group:
            route = next(cursor)
            network = opt(argv, "--network")
            need(network in {"devnet", "devnet-1", "testnet-13", "mainnet"}, "wrong network")
            networks.add(network)
            need("--palw-drill-genesis-salt" not in argv and "--override-params-file" not in argv, "wrong profile")
            if network.startswith("devnet"):
                opt(argv, "--paid-devnet-profile")
                start = argv.index("--paid-devnet-profile") + 1
                profiles.add(tuple(argv[start:start + 3]))
            else:
                need("--paid-devnet-profile" not in argv, "unexpected isolated profile")
            for flag in ("--out", "--output-packet", "--output-proofs", "--approval-out", "--output-signature"):
                if flag in argv:
                    dest = path(argv, flag)
                    need(dest not in written, "reused output")
                    written.add(dest)
            yield route, argv

    def unique(group):
        slots = {}
        for route, row in commands(group):
            name = route
            if route in ("mining approve-tb1-enrollment", "palw resident-authority sign-duty-part"):
                name += "/" + opt(row, "--role")
            elif route in ("palw resident-authority prepare", "palw resident-authority inspect"):
                name += "/" + opt(row, "--kind")
            elif route == "mining authorize-tb1-recovery":
                name += "/" + opt(row, "--seat")
            need(name not in slots, "duplicate operation")
            slots[name] = row
        return slots

    def take(group, name):
        need(name in group, "missing " + name)
        return group.pop(name)

    recovery = unique(plan["recovery"])
    proposal = take(recovery, "mining prepare-tb1-recovery")
    fund = take(recovery, "mining fund-tb1-recovery")
    submit = take(recovery, "mining submit-paid-hex64")
    review = take(recovery, "mining review-tb1-recovery")
    approval = opt(fund, "--approved-assignment")
    need(approval == opt(review, "--approved-assignment")
         and path(fund, "--output-packet") == path(submit, "--packet"), "different recovery")
    funding = {path(fund, "--funding")}
    need(3 <= len(recovery) <= 4, "missing predecessor quorum")
    for name, row in recovery.items():
        need(name in {"mining authorize-tb1-recovery/" + str(i) for i in range(4)}
             and opt(row, "--approved-assignment") == approval
             and path(row, "--readiness") == path(proposal, "--readiness")
             and path(row, "--review-packet") == path(proposal, "--output-packet"), "unreviewed proposal")

    for i, group in enumerate(plan["seats"]):
        seat = unique(group)
        enrollment = take(seat, "mining review-tb1-enrollment")
        prep = take(seat, "mining prepare-tb1-keys")
        prove = take(seat, "mining prove-tb1-keys")
        bind = take(seat, "mining bind-tb1-keys")
        submit = take(seat, "mining submit-paid-hex64")
        need("--existing-only" in prep and path(prep, "--custody") == path(prove, "--custody")
             and opt(prove, "--seat") == opt(bind, "--seat") == str(i)
             and opt(prove, "--pinned-block") == opt(bind, "--pinned-block")
             and opt(prove, "--assignment") == opt(bind, "--assignment")
             and path(prove, "--output-proofs") == path(bind, "--proofs-file")
             and path(bind, "--output-packet") == path(submit, "--packet"), "seat or proof mismatch")
        duties.add(opt(bind, "--assignment"))
        funding.add(path(bind, "--funding"))
        roles = {}
        ids = set()
        for role in ("owner", "operator", "worker", "payer"):
            row = take(seat, "mining approve-tb1-enrollment/" + role)
            roles[role] = path(row, "--seed")
            ids.add(opt(row, "--approved"))
            for flag in ("--mandate", "--duty-policy"):
                need(path(row, flag) == path(enrollment, flag), "enrollment scope changed")
        need(len(ids) == 1 and roles["owner"] == path(bind, "--owner-seed"), "wrong enrollment or owner")
        grants.update(ids)
        prepared = {}
        combine = take(seat, "palw resident-authority combine-duty-parts")
        sign = take(seat, "palw resident-authority sign")
        for kind in ("duty-keys", "operation-policy", "common-fees", "managed-archives"):
            row = take(seat, "palw resident-authority prepare/" + kind)
            prepared[kind] = path(row, "--out")
            inspection = take(seat, "palw resident-authority inspect/" + kind)
            acceptable = {prepared[kind]}
            if kind == "duty-keys":
                acceptable.add(path(combine, "--out"))
            if kind == "operation-policy":
                acceptable.add(path(sign, "--out"))
            need(path(inspection, "--input") in acceptable, "uninspected policy")
        need(path(sign, "--prepared") == prepared["operation-policy"]
             and path(combine, "--prepared") == prepared["duty-keys"]
             and path(combine, "--out") == path(enrollment, "--duty-policy"), "mixed authority plans")
        for role in ("owner", "worker"):
            part = take(seat, "palw resident-authority sign-duty-part/" + role)
            need(path(part, "--prepared") == prepared["duty-keys"] and path(part, "--key-file") == roles[role]
                 and path(part, "--out") == path(combine, "--" + role + "-part"), "wrong signature part")
        need(not seat, "unexpected seat operation")
    need(len(funding) == 5 and len(duties) == 1 and len(grants) == 4, "mixed or reused duty inputs")
    quotes, sends = {}, {}
    for route, row in commands(plan["topups"]):
        need(route in {"wallet quote-send", "wallet send"}, "unexpected funding operation")
        dest = quotes if route == "wallet quote-send" else sends
        source = opt(row, "--outpoint")
        need(source not in dest and "--coinbase-only" in row, "duplicate or missing funding source")
        dest[source] = (opt(row, "--to"), opt(row, "--amount"), path(row, "--out" if dest is quotes else "--quote"))
    need(quotes == sends and len({v[2] for v in quotes.values()}) == len(quotes), "funding quote mismatch")
    need(len(networks) == 1 and len(profiles) <= 1, "mixed launch scope")
    return {"seats": 4, "fundingFiles": 5, "predecessors": len(recovery), "topups": len(quotes)}
