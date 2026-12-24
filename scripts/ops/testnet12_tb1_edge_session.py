"""One private session, under the eight-peer driver's exclusive clock lock.

SuccessorSession signs only operation policies. The Holder signs the actual fee
payments after its own selected-state and resource checks. An uncertain
signing intent never authorizes a second signature.
"""
from hashlib import sha256
import os
from pathlib import Path
import subprocess

import testnet12_tb1_continuous_setup as setup
import testnet12_tb1_edge_booking as booking
import testnet12_tb1_edge_float as funding
from testnet12_tb1_edge_audit import SponsorAudit
import testnet12_tb1_trial_local as local
from testnet12_mad2_payments import canonical, private_directory, retained, sync_directory
from testnet12_public_fence_preflight import require, digest64
from testnet12_tb1_trial_progress import document, issue_once


def approve_once(directory, authority, seed, request, evidence, review, *, kind=setup.POLICY):
    """A retained native approval is usable only with its original reviewed intent."""
    private_directory(directory)
    prepared = setup.decode(request)
    require(kind in (setup.POLICY,setup.CONTINUE), 'unsupported isolated approval')
    identity = prepared['authority_id']
    require(prepared['kind'] == kind and digest64(identity) and identity == evidence['authority']
            and prepared['terms']['genesis'] == evidence['genesis'], 'wrong isolated operation request')
    original = directory/'operation.prepared.json'
    intent = directory/'operation.intent.json'
    target = directory/'operation.signed.json'
    desc = dict(evidence, requestSha256=sha256(request).hexdigest())
    retained(original, request)
    if not os.path.lexists(intent):
        require(not os.path.lexists(target) and review() is True, 'unreviewed private signature')
        issue_once(intent,desc)
        require(setup.read(original,private=True) == request and document(intent) == desc,
                'changed original before signing')
        reply = setup.decode(subprocess.check_output(
            [*authority.prefix,'sign','--prepared',original,'--key-file',seed,'--out',target,'--json'],
            timeout=60, stdin=subprocess.DEVNULL))
        require(reply['authorityId'] == identity and reply['signaturesVerified'] is True,
                'different signed authority')
        sync_directory(directory)
    require(document(intent) == desc and setup.read(original,private=True) == request,
            'conflicting or partial generation intent')
    signed = setup.read(target,private=True)
    result,_ = authority.call('inspect',kind,prepared['terms'],signed)
    require(result['authorityId'] == identity and result['signaturesVerified'] is True
            and review() is True, 'sponsor authority or selected state changed')
    retained(directory/'operation.receipt.json',canonical(dict(desc,signedSha256=sha256(signed).hexdigest())))
    return signed


class SuccessorSession:
    """Install before the first handover. Keep the same instance through generation seven."""

    def __init__(self, session, fleet, guard, *, funded_sha256, duties_sha256):
        self.session, self.fleet, self.guard = session, fleet, guard
        private_directory(session)
        guard()
        cfg, self.manifest, installed = local.load_session(session,launch=True)
        self.installed = installed
        require(fleet.after == installed and len(set(fleet.ids)) == len(fleet.peers) == 8
                and 'edge_commitments' in installed['tb1Generation']['rules'], 'different isolated fleet')
        self.pins = {session/'funded-plan.json':funded_sha256,session/'edge-duties.json':duties_sha256}
        self.verify_files()
        plan = document(session/'funded-plan.json')
        self.duties = document(session/'edge-duties.json')
        require(plan['installed'] == installed and plan['manifest'] == cfg['profile'][1]
                and plan['economics'] == cfg['profile'][3] and self.duties['genesis'] == installed['genesis']
                and self.duties['rulesId'] == installed['tb1Generation']['id']
                and set(self.duties['generations']) == set(map(str,range(2,8))), 'wrong six-generation plan')
        self.review = document(session/'edge-review.json')
        from testnet12_tb1_edge_duties import derive
        require(canonical(self.duties)==canonical(derive(installed,self.review)), 'unpriced sponsor duties')
        for name in ('edge-review.json','paid-genesis-v2.borsh','generation.json','economics.json'):
            path = session/name
            self.pins[path] = sha256(setup.read(path,private=True)).hexdigest()
        self.cli = Path(cfg['build']['directory'])/'bin/misaka'
        self.cli_pin = cfg['build']['outputs']['misaka']['sha256']
        self.rows = {r['bond']:r for r in plan['candidates']}
        require(all(self.rows[i]['root'] == str(session/f'holder-{i}') for i in range(8)), 'wrong Holder roots')
        self.inventory = funding.session_inventory(self.rows,installed,plan['payer'],plan['successors'])
        self.directory = session/'successor-approvals'
        self.directory.mkdir(mode=0o700,exist_ok=True)
        private_directory(self.directory)
        self.authority = setup.Authority(self.cli,plan,self.directory)
        self.pins[self.directory/'rules.json'] = installed['tb1Generation']['inputSha256']
        _, report = setup.review('verify',plan,self.manifest,self.authority)
        require(report['allSignaturesVerified'] is True, 'unverified duty or continuation')
        self.policies, self.occupied = {}, []
        for i in range(8):
            root = session/f'holder-{i}'
            path = root/setup.FILES[setup.POLICY]
            self.policies[i] = document(path)['terms']
            self.occupied.extend(self.policies[i]['authorized_sources'])
            for kind in (setup.POLICY,setup.DUTY,setup.CONTINUE,'common-fees'):
                path = root/setup.FILES[kind]
                self.pins[path] = sha256(setup.read(path,private=True)).hexdigest()
        require(len(self.occupied) == len(set(map(booking.point,self.occupied))) == 128, 'wrong resident fee inventory')
        for n in range(2,8):
            self.slots(n)
        self.verify_files()
        require(getattr(fleet,'sponsor_audit',None) is None, 'duplicate sponsor audit')
        from testnet12_tb1_edge_balances import Balances, Journal
        from testnet12_tb1_continuous_audit import mandate
        journals = {}
        for i in range(8):
            holder = session/f'holder-{i}'
            grant,policy,prefix = mandate(dict(continuation=document(holder/setup.FILES[setup.CONTINUE]),
                    parent=document(holder/setup.FILES[setup.POLICY])),installed['genesis'])
            require(policy == self.policies[i], 'different resident policy')
            journals[i] = Journal(holder,grant,policy,prefix)
        self.verify_files()
        self.audit = SponsorAudit(self.inventory,self.directory)
        self.balances = Balances(session,self.rows,self.policies,self.audit,self.directory,journals)
        fleet.sponsor_audit = self.audit
        fleet.duty_balances = self.balances

    def verify_files(self):
        self.guard()
        local.space(self.session)
        for path,pin in self.pins.items():
            require(sha256(setup.read(path,private=True)).hexdigest() == pin, 'changed isolated funding or duty pin')
        for i in range(8):
            require(not any(os.path.lexists(self.session/f'holder-{i}'/name) for name in setup.STOPS),
                    'stopped or revoked continuation')

    def slots(self,n):
        terms = self.duties['generations'][str(n)]
        require(set(terms) == {'role','paid'} and bool(terms['role'])
                and (bool(terms['paid']) == (n in (5,6))), 'different paid generation')
        for group in terms.values():
            require(type(group) is list and len(group) <= 16384, 'invalid duty list')
            for start,end,load in group:
                require(booking.positive(start) < booking.positive(end) and len(load) == 9 and any(load)
                        and all(type(v) is int and 0 <= v < 2**64 for v in load), 'invalid retained duty')
        return terms

    def accepted(self, point, committee, predecessor, proposal):
        fleet = self.fleet
        current = committee['currentGeneration']
        n = current['generation']
        require(n in self.inventory and point['parent'] == current['startBlock']
                and point['sink'] == committee['selectedTip'] and predecessor['currentGeneration']['generation'] == n-1
                and predecessor['currentGeneration']['successor']['assignment'] == current['assignment'],
                'different accepted successor')
        slots = self.slots(n)
        # Seat zero is a deterministic fee carrier only. All VSS signatures,
        # quorum and independent verification roles still belong to their owners.
        seat = 0
        holder_id = proposal['seats'][seat]['index']
        require(holder_id in self.rows and len(proposal['seats']) == 4, 'wrong selected payer seat')
        holder = self.session/f'holder-{holder_id}'
        reserve = next(i for i,group in funding.GROUPS.items() if n in group)
        grant = self.inventory[n]
        base = self.directory/f'generation-{n}'
        base.mkdir(mode=0o700,exist_ok=True)
        private_directory(base)
        owner = current['assignment']
        require(digest64(owner), 'invalid successor assignment')
        keys = [self.session/f'tb1-edge-generation-{n}.seed',
                holder/('.pending-edge-sponsor-'+owner)/'ready-fee.seed',
                holder/('edge-sponsor-'+owner)/'ready-fee.seed']
        seed, = [path for path in keys if os.path.lexists(path)]
        self.verify_files()
        public = funding.sponsor_public(seed)
        plan = dict(predecessor=predecessor,seat=seat,occupied=self.occupied,edge_review=self.review,
                    role_dealers=list(range(4)),role_slots=slots['role'],
                    total_cap=(len(grant['authorized_sources'])-1)*funding.CAP)
        if slots['paid']:
            plan['paid'] = ([(p,d) for p in range(2) for d in range(4)],slots['paid'])
        self.verify_files()
        require(fleet.fleet(synced=True) == point, 'changed selected parent')
        inputs,request,cut = funding.prepare_successor(
            fleet.peers[:4],self.manifest,self.installed,self.authority,self.policies[holder_id],
            self.policies[reserve],self.rows[reserve]['split'],public,**plan)
        require(cut['assignment'] == owner and cut['selected'] == point['sink'] and cut['virtualDaa'] == point['virtual']
                and inputs['policy']['payer'] == grant['payer']
                and inputs['policy']['authorized_sources'] == grant['authorized_sources'],
                'different selected funding')
        address = local.dev_address(public)
        other,view,coins = booking.observe_sponsor(fleet.peers[4:],self.manifest,self.installed,address,inputs['policy'])
        require(view == committee and coins == inputs['coins'] and all(other[k] == cut[k]
                for k in ('selected','virtualParents','virtualDaa')) and fleet.fleet(synced=True) == point,
                'inconsistent payment or assignment on second fleet')

        def review():
            # The only changing inputs are the pinned files and the live
            # selected state. Do not re-prepare another native request.
            self.verify_files()
            locations = [path for path in keys if os.path.lexists(path)]
            require(len(locations) == 1 and funding.sponsor_public(locations[0]) == public, 'changed sponsor custody')
            for peers,reference in ((fleet.peers[:4],cut),(fleet.peers[4:],other)):
                actual,now,available = booking.observe_sponsor(peers,self.manifest,self.installed,address,inputs['policy'])
                require(all(actual[k] == reference[k] for k in ('selected','virtualParents','virtualDaa','observerSessionsSha256'))
                        and now == committee and available == inputs['coins'], 'changed original sponsor observations')
            self.verify_files()
            return fleet.fleet(synced=True) == point

        from hashlib import file_digest
        with self.cli.open('rb') as stream:
            require(file_digest(stream,'sha256').hexdigest() == self.cli_pin, 'changed signing binary')
        cut = dict(cut,otherSessions=other['observerSessionsSha256'])
        evidence = dict(cut,genesis=self.installed['genesis'],generation=n,seat=seat,bond=holder_id,
                        peers=list(fleet.ids),epochs=list(fleet.epochs),payer=grant['payer'])
        signed = approve_once(base,self.authority,seed,request,evidence,review)
        report = funding.publish(self.session,holder,n,self.authority,seat,signed,inputs,review)
        _,fees,terms = booking.sponsor_plan(seat,self.policies[holder_id],**inputs)
        self.audit.attach(n,holder,owner,report,terms,fees,signed,point,fleet.epochs[holder_id])
        retained(base/'installed.json',canonical(dict(evidence,placement=report)))
        return dict(report, payer=grant['payer'], parent=point['sink'],
                    inputs=list(map(booking.point,grant['authorized_sources'])))
