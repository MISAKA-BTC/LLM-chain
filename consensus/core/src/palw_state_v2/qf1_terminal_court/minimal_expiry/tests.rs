//! Seeded accepted-row component fixture. It checks the real ordered-prefix
//! called by the full fold, not signature ingress, full-fold completion, or a global
//! cold checkpoint. Production budget reserve/rebind derives its accounting.
use super::*;
use crate::palw_bond_budget_v1::*;
use crate::palw_fast_final600::{CycleTermsV1, offer::{JobOfferV1, StaticJobV1, OriginalFeeV1}};
use crate::palw_gc2::registration::RegistrationTerms;
use crate::palw_model_market_v1::moe2::{
    Moe2PriceLimits, Moe2QuantityLimits, Moe2WorkerPlan,
    settlement::{Moe2ExecSlot, Moe2PreDrawQuote},
};
use crate::palw_native_carriage_v22::NativeCarrierEnvelopeV22;
use crate::palw_state_v2::{fast_jobs::JobPhaseV1, fast_vss::{FastCertificateReceiptV1, PhaseCutV1}};
use crate::palw_tb1::exec_registration::{DeferredAwardPolicy, DeferredAwardTerms, PostFinalPolicy};
use sha3::{Digest, Sha3_512};

const UNIT: u64 = crate::constants::SOMPI_PER_KASPA;
fn h(n: u64) -> Hash64 { Hash64::from_u64_word(n) }
fn point(n: u64) -> PalwBlockContextV2 {
    PalwBlockContextV2 { block: h(10_000+n), daa_score: n, blue_score: n, subsidy: 0 }
}
fn k(prefix: &[u8], id: Hash64) -> Vec<u8> { [prefix, id.as_byte_slice()].concat() }
fn put<T: borsh::BorshSerialize>(r: &mut PalwKernelRouteStateV1, key: Vec<u8>, value: &T) {
    r.aux.insert((TABLE,key),borsh::to_vec(value).unwrap());
}
fn intake_key(s: &OriginalSource) -> Vec<u8> {
    [b"I".as_slice(),s.work.execution_anchor.as_byte_slice(),&s.work.exec_slot.to_be_bytes(),
        s.subject.original_id.as_byte_slice()].concat()
}
fn source_body(s: &OriginalSource) -> [u8; crate::palw_tb1::qf1_original_carrier::QF1_ORIGINAL_BODY_BYTES] {
    let mut b=[0;crate::palw_tb1::qf1_original_carrier::QF1_ORIGINAL_BODY_BYTES];
    for i in 0..4 {
        b[i*8..(i+1)*8].copy_from_slice(&s.subject.counts[i].to_le_bytes());
        b[32+i*64..32+(i+1)*64].copy_from_slice(s.subject.roots[i].as_byte_slice());
    }
    b[288..].copy_from_slice(&s.subject.ticket);
    b
}
fn envelope(outputs: u32) -> NativeCarrierEnvelopeV22 {
    NativeCarrierEnvelopeV22 { max_payload_bytes: 16_384,max_inputs:1,max_outputs:outputs,
        max_signature_script_bytes:8192,max_output_script_bytes:1024,max_sig_ops:1,max_storage_mass:100_000 }
}
fn court() -> crate::palw_tb1::winner_clock::Policy {
    crate::palw_tb1::winner_clock::Policy { from_daa:1,notice:80,hard:90,material:100,liability:100,
        data:1,reexecution:1,filing:1,adjudication:1,inclusion:1,daa_per_service_unit:1,
        replay_units_per_daa:1,network_stock_bytes:1<<30,evidence_bytes:1024,source_body_bytes:1024,max_position_tiles:1 }
}
struct Fixture {
    params: PalwStateParamsV2,
    budget_policy: PalwBondBudgetPolicyV1,
    parent: PalwChainStateV2,
    extras: PalwTransitionExtrasV1,
    activation: IsolatedMinimalActivationV1,
    claims: [Hash64;2],
    reservations: [Hash64;2],
    offers: [Hash64;2],
    due: [u64;2],
}
fn fixture() -> Fixture { fixture_for(None) }

// A public Final reopens the same admitted Original as the selected Job.
// Return its index key so the caller can also exercise a missing index.
pub(in crate::palw_state_v2) fn wallet_award_source(payout: Hash64) -> (PalwChainStateV2, Hash64, Hash64, Vec<u8>) {
    let f = fixture_for(Some(payout));
    (f.parent, f.claims[0], f.offers[0], public_key(PUBLIC_ORIGINAL, f.claims[0]))
}

fn install_supplier(route: &mut PalwKernelRouteStateV1, id: Hash64, i: usize, active: bool) {
    let out = |index| crate::tx::TransactionOutpoint::new(h(9_500 + 3 * i as u64 + index), 0);
    let terms = SupplierTerms {
        bond: PalwBondKeyV2(out(0)), lot: 1, principal: 20, maximum_total_fee: 33, max_until_exclusive: 500,
    };
    let grant = SupplierFunding {
        attribution: crate::palw_tb1::material_supplier::AttributionPolicy {
            from_daa: 1, inclusion_delay_daa: 2, protected_pair_mass: 400, relay_sompi_per_kg: 2,
        },
        inputs: [out(1), out(2)], fees: [7, 4], reuse_response_change: true,
    };
    put(route, public_key(MATERIAL_PENDING, id), &0u64);
    put(route, public_key(SUPPLIER_TERMS, id), &terms);
    put(route, public_key(SUPPLIER_FUNDING, id), &grant);
    put(route, public_key(SUPPLIER_FEE_REMAINING, id), &terms.maximum_total_fee);
    if active {
        let duty = crate::palw_state_v2::bmr1::Duty::Qf1Supplier.key(id, terms.bond);
        put(route, duty, &(terms.bond, terms.lot));
        for input in grant.inputs {
            put(route, crate::palw_state_v2::qf1_terminal_court::supplier_input_key(input), &id);
        }
    }
    supplier_inputs::pair(route, id, active).unwrap();
}

fn fixture_for(payout: Option<Hash64>) -> Fixture {
    let params=PalwStateParamsV2::new(100,10,10,20,500,1000,h(1),4,1000,100,1000,0).unwrap();
    let (base,mut activation)=crate::palw_gc2::minimal_activation_v1::fixture();
    let base = if payout.is_some() {
        activation.version = crate::palw_gc2::minimal_activation_v1::WALLET_POSITION_VERSION;
        activation.schedule.allocation_policy =
            crate::palw_unified_carrier_and_eligibility_v1::schedule::allocation::tx_policy_id(600, true).unwrap();
        activation.schedule.credit_lifetime_daa = 720;
        activation.schedule.permit_lifetime_slots = 63;
        activation.schedule.publication_lead_slots = 2;
        activation.schedule.exec_slot_mask = crate::palw_tx_profile::TxProfile::MARKET_1_EXEC_MASK;
        let profile = crate::palw_gc2::profile::fixture_with_annex(base, activation);
        activation = profile.minimal_activation().unwrap();
        profile.without_minimal_activation()
    } else { base };
    let profile=base.with_minimal_activation(activation).unwrap();
    let mut p=PalwBondBudgetPolicyV1::hold_baseline_unapproved_v1();
    p.capital_unit_sompi=1_000*UNIT;p.claims_per_unit=3;
    p.block_units_per_unit=3*PALW_BUDGET_BLOCK_UNIT_V1;p.reward_per_unit_sompi=30*UNIT;
    p.final_weight_per_unit=3_000;p.max_open_claims_per_bond=100;
    p.round_rights=PalwRoundRightsPolicyV1::ExecutionCap{rights_per_unit:1_000};
    p.validate().unwrap();
    let allocation=PalwModelAllocationPolicyV1{version:PALW_MODEL_ALLOCATION_POLICY_VERSION_V2,
        epoch_daa:10,seasoning_epochs:1,curve:PalwAllocationCurveV1{alpha_halves:4},
        max_models_per_bond:4,average:None};
    let mut budget=PalwBondBudgetStateV1::new(100,&p);
    let bond=PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(1_000),0));
    let model=h(2);let capital=1_000*UNIT;let mut j=Vec::new();
    // Assignment takes an epoch index: epoch 10 plus the next epoch and one
    // seasoning epoch promotes at epoch 12 (DAA 120), before these reservations.
    let assigned_epoch=10;
    assert_eq!(allocation.assignment_promotion_epoch(assigned_epoch),12);
    budget.assign(&allocation,bond,&[(model,300*UNIT)],11,capital,assigned_epoch,|_|true,&mut j).unwrap();
    budget.roll_epoch(&allocation,12,120,|_|(capital,true),&mut j);
    assert_eq!(budget.model_row(&model).unwrap().epoch,12);
    budget.accrue(50*UNIT,&mut j);
    let mut route=PalwKernelRouteStateV1::new(
        crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(h(40),h(41)),None,Default::default());
    let mut claims=[Hash64::default();2];let mut reservations=claims;let mut offers=claims;let mut due=[0;2];
    for i in 0..2 {
        let n=i as u64;let open=123+n*10;let accepted=point(121);
        let slot=Moe2ExecSlot{registration:h(600+n).as_bytes(),slot:n,close:h(700+n),close_daa:124+n*10,
            quote:Moe2PreDrawQuote{funding_bond:bond,model,artifact_root:h(10),policy:p.digest(),
                quote_anchor:h(800+n),valid_from:121,deadline:300+n*10,
                limits:Moe2QuantityLimits{max_reward:UNIT,max_purchase_sompi:0,min_out:0,max_purchase_units:0,max_lp_sompi:0,max_lp_units:0},
                plan:if payout.is_some() { Moe2WorkerPlan::Moe3Atoms } else { Moe2WorkerPlan::MinerAndPanel20 },
                price_limits:Moe2PriceLimits{max_output_slippage_bps:0,max_purchase_impact_bps:0}}};
        let old_claim=crate::palw_state_v2::gc2_original_receipt::tests::install_funded_fault_source(
            &mut route,base.manifest(),slot.close,n,slot.reservation_key(),h(900+n),Hash64::from_bytes(slot.registration),open);
        let mut source=crate::palw_state_v2::gc2_original_receipt::read_source(&route,old_claim).unwrap().unwrap();
        for key in [k(crate::palw_state_v2::gc2_original_receipt::SOURCE_PREFIX,old_claim),
            k(b"R",old_claim),k(b"G14CLSE1",old_claim),intake_key(&source)] { route.aux.remove(&(TABLE,key)); }
        source.version=crate::palw_gc2::registration::MINIMAL_REVIEW_VERSION;
        source.work.registration_slot_key=source.funding_ref;
        let mut gc2=RegistrationTerms{version:source.version,protocol_profile:base.id(),original_contract:Hash64::default(),
            model_descriptor:source.work.model_descriptor,rule:source.work.rule,decoder:source.work.decoder,
            runtime_semantics:source.work.runtime_semantics,input_generator:source.work.input_generator,
            prompt:source.work.prompt,resource_envelope:source.work.resource_envelope,expiry_policy:source.work.expiry_policy};
        let policy=PostFinalPolicy{from_daa:1,notice_width_daa:14,miner_liability_sompi:1,
            panel_liability_sompi:1,max_reward_sompi:UNIT,
            deferred_award:Some(DeferredAwardPolicy{from_daa:1,economic_depth:1,court_marker_period:2})};
        let post=policy.terms(open,court(),UNIT).unwrap();
        let award=DeferredAwardTerms::from_policy(h(880),post,slot.quote.deadline,1).unwrap();
        due[i]=award.last_award_daa.checked_add(1).unwrap();
        gc2.expiry_policy=crate::palw_fast_final600::registration::minimal_expiry_commitment(
            activation.profile.id(),source.deadline,&slot.quote,court(),activation.profile.court.local,activation.profile.court.split);
        source.work.expiry_policy=gc2.expiry_policy;
        let job=StaticJobV1{economics:None,accepted_model:h(31),descriptor:h(32),source:h(33),
            beneficiary:payout.map_or(h(34), |p| crate::palw_tb1::exec_registration::bonded_beneficiary(&bond,p)),
            model_root:source.work.model_artifact,class_id:if payout.is_some() {model} else {activation.profile.job_class},
            tokenizer:h(35),job:h(36+n),policy:h(37),difficulty:h(38),accounting:h(39),
            owner:[1;2592],nonce:[i as u8;32],target:source.work.ticket_target,job_tokens:1,vocab:16,
            max_positions:2,decode_tokens:1,max_leaves:64,earliest_open_daa:open,latest_open_daa:open,
            deadline_exclusive_daa:source.deadline,quote:slot.quote,court:court(),
            local:activation.profile.court.local,split:activation.profile.court.split,post_final:policy,gc2};
        let review=activation.profile.review.unwrap();
        let snapshot = crate::palw_minimal_review_v1::MinimalCandidateSnapshotV1 {
            version: 2, network: activation.network, profile: activation.profile.id(), lease: h(500),
            job_scope: job.id(), miner_signing_key: [1;2592], miner_owner_key: [2;2592],
            model: job.class_id, execution_contract: source.work.original_contract, policy: review,
            parent: PalwBlockContextV2 { block: slot.quote.quote_anchor, ..accepted }, miner_bond: bond,
            miner_operator: h(8_010), miner_control_group: h(8_011),
            original_deadline_ms: activation.profile.cycle_start(7+n).unwrap()+100_000,
            original_deadline_daa: post.last_final_daa,
            candidates: (0..2u64).map(|j| crate::palw_minimal_review_v1::MinimalCandidateV1 {
                panel_id: h(8_100+j), operator_id: h(8_110+j), control_group: h(8_120+j),
                signing_key: [5+j as u8;2592], payout_payload: h(8_130+j), model: job.class_id,
                execution_contract: source.work.original_contract, ability_commitment: h(8_140+j),
                responsibility_source: PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(8_150+j),0)),
                role_mask: 3, liability_sompi: review.role_liability_sompi,
                fee_cap_sompi: std::array::from_fn(|r| review.role_fee_cap_sompi[r].max(review.replacement_fee_cap_sompi[r])),
            }).collect(),
        };
        snapshot.validate().unwrap();
        let offer=JobOfferV1{version:2,network:activation.network,profile:activation.profile.id(),lease:h(500),
            source_anchor:slot.quote.quote_anchor,cycle_sequence:7+n,job,
            original_fee:OriginalFeeV1{payer_key:[3;2592],input:crate::tx::TransactionOutpoint::new(h(44+n),0),
                maximum_fee:10,envelope:envelope(1)},
            review:Some(crate::palw_minimal_review_v1::MinimalReviewJobTermsV1{
                version:2,policy:review.id(),candidate_snapshot:snapshot.id(),snapshot_parent:slot.quote.quote_anchor,
                miner_bond:bond,original_deadline_ms:activation.profile.cycle_start(7+n).unwrap()+100_000,
                original_deadline_daa:post.last_final_daa,role_fee_cap_sompi:review.role_fee_cap_sompi,
                role_liability_sompi:review.role_liability_sompi,fee_input:crate::tx::TransactionOutpoint::new(h(48+n),0),
                fee_maximum_sompi:100,fee_envelope:envelope(2),fee_transaction_maximum_sompi:1,
                role_fee_sompi:[1;2],replacement_fee_sompi:[1;2],fee_finalization_daa:post.last_final_daa,
            })};
        let liability = (u128::from(UNIT) * 1000)
            .div_ceil(u128::from(palw_bond_budget_export_cap_v1(&p, 1000)));
        assert!(liability > 0);
        let ask=PalwBudgetAskV1{block_units:PALW_BUDGET_BLOCK_UNIT_V1,reward_sompi:UNIT,final_weight:1,liability_sompi:liability};
        let old=offer.reward_reservation();let id=offer.id();
        budget.reserve_claim_v1(&p,capital,old,bond,Some(model),accepted.daa_score,ask,
            PalwBudgetOriginV1::FastJobOffer{expires_at:slot.quote.deadline+1,offer:id,source_anchor:offer.source_anchor},&mut j).unwrap();
        let before=*budget.claim_row(&old).unwrap();
        budget.adopt_fast_job_offer_v1(old,id,offer.source_anchor,&slot,ask,&mut j).unwrap();
        let reservation=slot.reservation_key();let after=*budget.claim_row(&reservation).unwrap();
        assert_eq!(after.accepted_daa,before.accepted_daa);
        assert!(slot.matches_budget_acceptance(&after).unwrap());
        assert_ne!(slot.close_daa,after.accepted_daa);
        assert!(due[i]<=slot.quote.deadline+1);
        assert!(budget.claim_row(&old).is_none());
        let cycle=CycleTermsV1{version:1,profile:offer.profile,network:offer.network,
            origin_ms:activation.profile.origin_ms,cycle_sequence:offer.cycle_sequence,
            cycle_start_ms:activation.profile.cycle_start(offer.cycle_sequence).unwrap(),
            role_assignment:h(51),role_epoch:3,exec_round:h(52+n),panel_round:h(54+n),
            source_anchor:offer.source_anchor,registration_set:h(56+n),funding_reservation:old,
            resource_envelope:source.work.resource_envelope,job_class:offer.job.class_id,
            max_payload_bytes:activation.profile.max_payload_bytes,court_policy:activation.profile.court.id()};
        let certificate=FastCertificateReceiptV1{cycle:h(58+n),purpose:0,round:cycle.exec_round,
            close:slot.close,freeze:h(60+n),accepted:PhaseCutV1{block:h(62+n),blue_score:125+n*10,
                daa_score:125+n*10,clock_ms:1},parent:h(64+n),release_root:h(66+n),seed:[7;32]};
        source.authenticated_exec=Hash64::from_bytes(Sha3_512::new()
            .chain_update(b"MISAKA/PALW/MinimalGC2/authenticated-exec-entropy/v2")
            .chain_update(borsh::to_vec(&(cycle.exec_round,source.work.exec_entropy_commitment,certificate.freeze,certificate.seed)).unwrap())
            .finalize().into());
        source.subject.attempt=source.work.attempt_context_key(source.authenticated_exec).unwrap();
        source.subject.original_id=crate::palw_tb1::qf1_original_carrier::signing_id(
            &source.work.network_id.as_bytes(),&source.work.registration_id.as_bytes(),n,
            &crate::palw_gc2::container_attempt_label(source.subject.attempt),&source_body(&source));
        source.check_manifest(base.manifest()).unwrap();
        let claim=source.subject.original_id;
        let mut completed_gc2=gc2;completed_gc2.original_contract=source.work.original_contract;
        // Exact private compact source codec, populated from the same source
        // fields. This fixture does not issue a VerifiedExecCloseV2.
        let compact=(slot.close,offer.lease,id,n,source.open_daa,source.deadline,completed_gc2,cycle,
            source.work.exec_round,source.work.exec_entropy_commitment,source.work.registration_id,
            reservation,source.work.model_artifact,source.work.ticket_target);
        put(&mut route,crate::palw_state_v2::fast_jobs::execution::source_read_key(source.work.registration_id),&compact);
        put(&mut route,k(b"FastVss/v1/certificate/",certificate.round),&certificate);
        put(&mut route,k(b"R",claim),&(source.original_block,source.deadline));
        put(&mut route,k(b"G14CLSE1",claim),&slot.close);
        put(&mut route,intake_key(&source),&Qf1PanelOriginal{original_block:source.original_block,
            deadline:source.deadline,registration:source.work.registration_id,funding_ref:source.funding_ref});
        put(&mut route,k(crate::palw_state_v2::gc2_original_receipt::SOURCE_PREFIX,claim),&source);
        let accepted_offer=AcceptedJobOfferV1{fee_payer:kaspa_hashes::blake2b_512_address_payload(&offer.original_fee.payer_key),
            fee_source_amount:10,offer,accepted,accepted_clock_ms:1,reward_reservation:old,reserved_reward_sompi:UNIT,
            phase:JobPhaseV1::ExecBound{close:slot.close,slot:n,reservation},
            original_fee_paid:None,original_fee_released:false};
        put(&mut route,k(crate::palw_state_v2::fast_jobs::OFFER,id),&accepted_offer);
        put(&mut route,k(b"MinimalReview/v2/snapshot/",snapshot.id()),&snapshot);
        // Exact existing private Court codecs; no ingress/authority is fabricated.
        put(&mut route,k(b"fast600/court-contract/v1/",claim),&(1u16,claim,
            source.work.registration_id,source.original_block,reservation,source.work.execution_anchor,
            source.work.exec_round,cycle,0u16,activation.profile.court));
        put(&mut route,b"fast600/court-clock/v1".to_vec(),&(1u16,activation.profile.id(),
            activation.profile.origin_ms,h(8_003),9*crate::palw_fast_final600::EXECUTION_CYCLE_MS));
        if payout.is_some() {
            put(&mut route,public_key(PUBLIC_ORIGINAL,claim),&source.original_block);
            install_supplier(&mut route, claim, i, true);
            // These Originals have no failure, Court terminal or payload
            // release. Both selected Court reservations are still active.
            put(&mut route,k(b"fast600/court-service-active/v1/",claim),&true);
            put(&mut route,k(b"fast600/court-stock-active/v1/",claim),&true);
            put(&mut route,k(crate::palw_state_v2::fast_jobs::PUBLIC_CONTRACT,id),&activation.id().unwrap());
            claims[i]=claim;reservations[i]=reservation;offers[i]=id;
            continue;
        }
        let failure=crate::palw_state_v2::minimal_review::FailedMinimalReviewV1 {
            version:2,lease:accepted_offer.offer.lease,claim,original_block:source.original_block,
            offer:id,snapshot:snapshot.id(),original_admission:None,closed:point(source.open_daa+1),
            closed_ms:snapshot.original_deadline_ms,
            kind:crate::palw_state_v2::minimal_review::MinimalFailureKindV1::UnapprovedDeadline,
            evidence:None,pins:PayloadPinsV1{missing_public_window:true,..Default::default()},
        };
        put(&mut route,k(b"MinimalReview/v2/failed/",claim),&failure);
        put(&mut route,public_key(DEFERRED_AWARD_WINDOW,claim),&(reservation,due[i]));
        put(&mut route,scoped_deferred_award_due_key(MINIMAL_DEFERRED_AWARD_DUE,due[i],claim),&reservation);
        put(&mut route,public_key(LOCAL_EVIDENCE_CONTRACT,claim),&(activation.profile.court.local,source.work.model_artifact));
        put(&mut route,public_key(LOCAL_SIGNED_REGISTRATION,claim),&(court(),source.work.registration_id));
        put(&mut route,public_key(SPLIT_FILING_CONTRACT,claim),&activation.profile.court.split);
        put(&mut route,public_key(CLOCKS,claim),&court().deadlines(open,source.deadline,slot.quote.deadline).unwrap());
        put(&mut route,public_key(CLAIM_SERVICE_RATE,claim),&activation.profile.court.per_turn);
        // Match the native fast-Court admission writer: the rate is paired with
        // the signed material interval, response tail and unallocated slack.
        let service=court();
        let tail=[service.filing,service.adjudication,service.inclusion]
            .into_iter().try_fold(0u64,u64::checked_add).unwrap();
        put(&mut route,public_key(COVERED_MATERIAL_SERVICE,claim),
            &(service.daa_per_service_unit,tail,service.unallocated_service_daa().unwrap()));
        put(&mut route,public_key(POST_FINAL_CONTRACT,claim),&(post,source.work.registration_id));
        put(&mut route,public_key(DEFERRED_AWARD_CONTRACT,claim),&(award.policy_digest,award.last_award_daa,award.economic_depth));
        assert_eq!(crate::palw_state_v2::gc2_original_receipt::read_source(&route,claim).unwrap(),Some(source));
        claims[i]=claim;reservations[i]=reservation;offers[i]=id;
    }
    put(&mut route,crate::palw_state_v2::gc2_protocol_profile::MINIMAL_ACTIVATION_KEY.to_vec(),&activation);
    budget.check_consistency().unwrap();
    let mut parent=PalwChainStateV2::genesis();parent.bond_budget=Some(budget);parent.kernel_route=Some(route);
    parent.last_point=Some(point(due[0]-2));
    // A seeded historical parent must not retain the complete empty-genesis
    // census. Initialize its derived view through the native restore boundary
    // before comparing the unmodified ordered-prefix and replay results.
    crate::palw_state_v2::palw_claim_local_execution_cohort_census_v15::rebuild_v15(&mut parent,&params).unwrap();
    let extras=PalwTransitionExtrasV1{private_common_admission:true,gc2_protocol_profile:Some(profile),..Default::default()};
    parent.check_gc2_protocol_profile(Some(profile)).unwrap();
    for i in 0..2 {
        assert_eq!(selected_contract(&parent,&activation,claims[i],reservations[i],due[i]).unwrap(),offers[i]);
        if payout.is_some() { continue; }
        assert!(parent.minimal_failed_review(claims[i]).unwrap().is_some());
        assert_eq!(pending_contract(&parent,&activation,claims[i],reservations[i],due[i]).unwrap(),(offers[i],false));
    }
    Fixture{params,budget_policy:p,parent,extras,activation,claims,reservations,offers,due}
}
fn ordered_component(f: &Fixture, parent: &PalwChainStateV2, now: u64)
    -> (PalwChainStateV2,PalwStateDeltaV2) {
    let at=point(now);
    let prefix=crate::palw_state_v2::ordered_prefix::prepare_ordered_prefix_v1(
        parent,&f.params,&at,&[],PalwBlockWorkV3::None,&[],Hash64::default(),
        false,false,false,false,&f.extras,None,None).unwrap();
    let b=prefix.builder;
    (b.state,PalwStateDeltaV2{point:at,entries:b.entries})
}
fn expired_entries(delta: &PalwStateDeltaV2, claim: Hash64) -> usize {
    delta.entries.iter().filter(|e|matches!(e,PalwDeltaEntryV2::KernelRouteRow{table,key,..}
        if *table==TABLE&&*key==public_key(DEFERRED_AWARD_EXPIRED,claim))).count()
}
fn assert_zero_disposition(state: &PalwChainStateV2, f: &Fixture, i: usize, released: u64) {
    let claim=f.claims[i];let reservation=f.reservations[i];
    assert_eq!(state.qf1_expired_award(claim),Some((reservation,f.due[i],released)));
    if let Some(row)=state.bond_budget().unwrap().claim_row(&reservation) {
        assert_eq!((row.live,row.open,row.reserved.reward_sompi),(false,false,0));
        assert_eq!(row.consumed,PalwBudgetVectorV1::ZERO);
    }
    assert!(state.moe3_award_receipt(claim).is_none());
    assert!(state.moe3_issued_funding(claim).is_none());
    assert!(pending_deferred_award_due(state.kernel_route.as_ref().unwrap(),f.due[i],claim).unwrap().is_none());
}

#[test]
fn production_ordered_prefix_and_rehearsal_release_zero_c_at_original_due_in_one_native_delta() {
    let f=fixture();
    let (before,pre_delta)=ordered_component(&f,&f.parent,f.due[0]-1);
    assert!(before.qf1_expired_award(f.claims[0]).is_none());
    assert_eq!(expired_entries(&pre_delta,f.claims[0]),0);
    let at=point(f.due[0]);
    let rehearsal=palw_v2_pre_object_base_v1(&before,&f.params,&at,false,false,false,false,&f.extras).unwrap();
    let prefix=crate::palw_state_v2::ordered_prefix::prepare_ordered_prefix_v1(
        &before,&f.params,&at,&[],PalwBlockWorkV3::None,&[],Hash64::default(),false,false,false,false,&f.extras,None,None).unwrap();
    assert_eq!(prefix.state_v1(),&rehearsal);
    assert_zero_disposition(prefix.state_v1(),&f,0,UNIT);
    let (after,delta)=ordered_component(&f,&before,f.due[0]);
    assert_zero_disposition(&after,&f,0,UNIT);
    assert_eq!(expired_entries(&delta,f.claims[0]),1);
    assert!(after.qf1_expired_award(f.claims[1]).is_none());
    assert_eq!(after.bond_budget().unwrap().claim_row(&f.reservations[1]),
        before.bond_budget().unwrap().claim_row(&f.reservations[1]));
    assert!(delta.entries.iter().any(|entry|matches!(entry,PalwDeltaEntryV2::KernelRouteRow{
        table,key,old:Some(_),new:None}
        if *table==TABLE&&*key==scoped_deferred_award_due_key(MINIMAL_DEFERRED_AWARD_DUE,f.due[0],f.claims[0]))));
    let wire=borsh::to_vec(&delta).unwrap();
    let decoded:PalwStateDeltaV2=borsh::from_slice(&wire).unwrap();
    // Normal prefix replay includes the actual old-value checks. Full global
    // lease/history checkpoint validation requires a real accepted state and
    // is intentionally not claimed by this accepted-row component fixture.
    let replay=apply_delta_prefix_v2(&before,&decoded,decoded.entries.len(),&f.params).unwrap();
    assert_eq!(replay,after);
    let mut reverse=after.clone();
    for entry in decoded.entries.iter().rev() { apply_delta_entry(&mut reverse,entry,true).unwrap(); }
    assert_eq!(reverse,before);
    assert_eq!(ordered_component(&f,&reverse,f.due[0]).0,after);
    assert!(apply_delta_prefix_v2(&after,&decoded,decoded.entries.len(),&f.params).is_err());
    let (restart,next_delta)=ordered_component(&f,&replay,f.due[0]+1);
    assert_zero_disposition(&restart,&f,0,UNIT);
    assert_eq!(expired_entries(&next_delta,f.claims[0]),0);
    let (later,later_delta)=ordered_component(&f,&restart,f.due[1]);
    assert_zero_disposition(&later,&f,0,UNIT);assert_zero_disposition(&later,&f,1,UNIT);
    assert_eq!(expired_entries(&later_delta,f.claims[0]),0);
    assert_eq!(expired_entries(&later_delta,f.claims[1]),1);
    assert!(later.bond_budget().unwrap().claim_row(&f.reservations[0]).is_none_or(|r|r.consumed==PalwBudgetVectorV1::ZERO));
}

#[test]
fn all_due_rights_run_at_once_and_legacy_due_bytes_are_not_scanned_or_rewritten() {
    let mut f=fixture();
    let legacy=h(9_001);
    let old_key=deferred_award_due_key(1,legacy);
    // A quarantined legacy row is deliberately opaque to the new prefix.
    // This is not a claim that a malformed historical checkpoint is valid.
    f.parent.kernel_route.as_mut().unwrap().aux.insert((TABLE,old_key.clone()),vec![0xff]);
    let before=f.parent.kernel_route.as_ref().unwrap().aux.get(&(TABLE,old_key.clone())).cloned();
    let (after,delta)=ordered_component(&f,&f.parent,f.due[1]+1);
    assert_zero_disposition(&after,&f,0,UNIT);assert_zero_disposition(&after,&f,1,UNIT);
    assert_eq!(after.kernel_route.as_ref().unwrap().aux.get(&(TABLE,old_key.clone())).cloned(),before);
    assert!(!delta.entries.iter().any(|e|matches!(e,PalwDeltaEntryV2::KernelRouteRow{table,key,..}
        if *table==TABLE&&*key==old_key)));
    assert_eq!(expired_entries(&delta,f.claims[0]),1);
    assert_eq!(expired_entries(&delta,f.claims[1]),1);
}

#[test]
fn no_minimal_descriptor_preserves_old_fold_and_historical_rehearsal_behavior() {
    let params=PalwStateParamsV2::new(100,10,10,20,500,1000,h(1),4,1000,100,1000,0).unwrap();
    let p=PalwBondBudgetPolicyV1{version:PALW_BOND_BUDGET_POLICY_VERSION_V2,window_daa:50,
        capital_unit_sompi:1000,rho:1,claims_per_unit:2,block_units_per_unit:2*PALW_BUDGET_BLOCK_UNIT_V1,
        reward_per_unit_sompi:2000,final_weight_per_unit:1000,max_open_claims_per_bond:1000,slice_rights_by_rho:false,
        round_rights:PalwRoundRightsPolicyV1::CountAgainstBlocks,liability_hold_daa:PALW_BOND_BUDGET_LIABILITY_HOLD_INTERIM_DAA_V1,
        export_cap_permille:PALW_BOND_BUDGET_EXPORT_CAP_MAX_PERMILLE_V1,weight_value:PalwWeightValuePolicyV1::Unknown,hold:None};
    let mut budget=PalwBondBudgetStateV1::new(0,&p);
    let claim=h(81);let reservation=h(82);let mut journal=Vec::new();
    budget.reserve_claim_v1(&p,1000,reservation,PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(83),0)),None,21,
        PalwBudgetAskV1{block_units:PALW_BUDGET_BLOCK_UNIT_V1,reward_sompi:100,final_weight:0,liability_sompi:0},
        PalwBudgetOriginV1::Moe2ExecBound{close:h(84),slot:0,expires_at:31},&mut journal).unwrap();
    let mut route=PalwKernelRouteStateV1::new(
        crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(h(40),h(41)),None,Default::default());
    put(&mut route,public_key(DEFERRED_AWARD_WINDOW,claim),&(reservation,31u64));
    put(&mut route,deferred_award_due_key(31,claim),&reservation);
    let mut parent=PalwChainStateV2::genesis();parent.bond_budget=Some(budget);
    parent.kernel_route=Some(route);parent.last_point=Some(point(30));
    let extras=PalwTransitionExtrasV1{private_common_admission:true,..Default::default()};
    let prefix=crate::palw_state_v2::ordered_prefix::prepare_ordered_prefix_v1(
        &parent,&params,&point(31),&[],PalwBlockWorkV3::None,&[],Hash64::default(),
        false,false,false,false,&extras,None,None).unwrap();
    let ordinary=prefix.builder.state;
    let delta=PalwStateDeltaV2{point:point(31),entries:prefix.builder.entries};
    assert_eq!(ordinary.bond_budget,parent.bond_budget);
    assert_eq!(ordinary.qf1_expired_award(claim),None);
    assert_eq!(expired_entries(&delta,claim),0);
    assert_eq!(ordinary.kernel_route.as_ref().unwrap().aux,parent.kernel_route.as_ref().unwrap().aux);
    // The old pre-object rehearsal did sweep. Do not retroactively normalize
    // it into accepted historical blocks under this new descriptor change.
    let rehearsal=palw_v2_pre_object_base_v1(&parent,&params,&point(31),false,false,false,false,&extras).unwrap();
    assert_eq!(rehearsal.qf1_expired_award(claim),Some((reservation,31,100)));
}

fn assert_rejected_before_any_expiry(f: &Fixture, parent: &PalwChainStateV2, extras: &PalwTransitionExtrasV1) {
    let mut b=TransitionBuilder::new(parent,&f.params,false,false,false,false,extras);
    assert!(sweep_minimal_deferred_awards(&mut b,parent,&point(f.due[1])).is_err());
    assert!(b.entries.is_empty());
    assert_eq!(&b.state,parent);
    assert!(crate::palw_state_v2::ordered_prefix::prepare_ordered_prefix_v1(
        parent,&f.params,&point(f.due[1]),&[],PalwBlockWorkV3::None,&[],Hash64::default(),
        false,false,false,false,extras,None,None).is_err());
}
#[test]
fn missing_adoption_source_or_exec_link_fails_closed_before_first_budget_write() {
    let f=fixture();
    for key in [
        crate::palw_state_v2::gc2_protocol_profile::MINIMAL_ACTIVATION_KEY.to_vec(),
        k(crate::palw_state_v2::gc2_original_receipt::SOURCE_PREFIX,f.claims[1]),
        crate::palw_state_v2::fast_jobs::execution::source_read_key(
            f.parent.gc2_original_source(f.claims[1]).unwrap().unwrap().work.registration_id),
        k(crate::palw_state_v2::fast_jobs::OFFER,f.offers[1]),
    ] {
        let mut broken=f.parent.clone();
        assert!(broken.kernel_route.as_mut().unwrap().aux.remove(&(TABLE,key)).is_some());
        assert_rejected_before_any_expiry(&f,&broken,&f.extras);
    }
    let mut unconfigured=f.extras.clone();
    unconfigured.gc2_protocol_profile=None;
    assert_rejected_before_any_expiry(&f,&f.parent,&unconfigured);
    let mut wrong_window=f.parent.clone();
    put(wrong_window.kernel_route.as_mut().unwrap(),public_key(DEFERRED_AWARD_WINDOW,f.claims[1]),
        &(h(9_991),f.due[1]));
    assert_rejected_before_any_expiry(&f,&wrong_window,&f.extras);
}

#[test]
fn accepted_daa_and_original_quote_bound_cannot_be_reinterpreted_after_rebind() {
    let f=fixture();
    let budget=f.parent.bond_budget().unwrap();
    let old=*budget.claim_row(&f.reservations[1]).unwrap();
    let mut changed=old;changed.accepted_daa+=1;
    let mut broken=f.parent.clone();
    broken.bond_budget.as_mut().unwrap().apply_row(PALW_BUDGET_TABLE_CLAIMS_V1,
        &borsh::to_vec(&f.reservations[1]).unwrap(),&Some(borsh::to_vec(&old).unwrap()),
        &Some(borsh::to_vec(&changed).unwrap()),false).unwrap();
    assert_rejected_before_any_expiry(&f,&broken,&f.extras);
    let source=f.parent.gc2_original_source(f.claims[1]).unwrap().unwrap();
    let accepted=crate::palw_state_v2::fast_jobs::execution::original_source_offer(
        f.parent.kernel_route.as_ref().unwrap(),&source).unwrap();
    assert!(source_offer(f.parent.kernel_route.as_ref().unwrap(),&f.activation,&source,
        f.claims[1],f.reservations[1],accepted.offer.job.quote.deadline+2).is_err());
}

#[test]
fn retained_native_source_classifies_an_aged_budget_row_without_fabricating_payment() {
    let mut f=fixture();
    // Use the production engine release/collection instead of dropping an
    // accounting row without its aggregate indexes. The due record is retained.
    let old=*f.parent.bond_budget().unwrap().claim_row(&f.reservations[0]).unwrap();
    let now=old.reuse_not_before.max(f.due[1]+1);
    let budget=f.parent.bond_budget.as_mut().unwrap();
    let mut journal=Vec::new();
    assert_eq!(budget.expire_unawarded_exec_reward(&f.reservations[0],&mut journal).unwrap(),UNIT);
    budget.release_due(now,&mut journal);
    assert!(budget.claim_row(&f.reservations[0]).is_none());
    budget.check_consistency().unwrap();
    f.parent.last_point=Some(point(now-1));
    assert_eq!(selected_contract(&f.parent,&f.activation,f.claims[0],f.reservations[0],f.due[0]).unwrap(),f.offers[0]);
    let mut b=TransitionBuilder::new(&f.parent,&f.params,false,false,false,false,&f.extras);
    sweep_minimal_deferred_awards(&mut b,&f.parent,&point(now)).unwrap();
    assert_zero_disposition(&b.state,&f,0,0);
    let writes=b.entries.len();
    sweep_minimal_deferred_awards(&mut b,&f.parent,&point(now)).unwrap();
    assert_eq!(b.entries.len(),writes);
}

#[test]
fn new_due_namespace_covers_creation_shortening_positive_consumption_and_snapshot_refusal() {
    let f=fixture();
    let claim=f.claims[0];let reservation=f.reservations[0];
    let source=f.parent.gc2_original_source(claim).unwrap().unwrap();
    let mut uncreated=f.parent.clone();
    let route=uncreated.kernel_route.as_mut().unwrap();
    // These failed reviews have no outstanding material request. Preserve
    // both original fee inputs and the remaining allowance, without a live
    // supplier duty. A missing counter is distinct from a zero balance.
    for (i, id) in f.claims.iter().copied().enumerate() {
        install_supplier(route, id, i, false);
    }
    route.aux.remove(&(TABLE,public_key(DEFERRED_AWARD_WINDOW,claim)));
    route.aux.remove(&(TABLE,scoped_deferred_award_due_key(MINIMAL_DEFERRED_AWARD_DUE,f.due[0],claim)));
    let mut b=TransitionBuilder::new(&uncreated,&f.params,false,false,false,false,&f.extras);
    let at=PalwBlockContextV2{block:source.original_block,daa_score:source.open_daa,blue_score:source.open_daa,subsidy:0};
    let prefix=initial_due_prefix(&b,&at,Some(&source),claim,reservation,f.due[0]-1).unwrap();
    assert_eq!(prefix,MINIMAL_DEFERRED_AWARD_DUE);
    update_deferred_award_window_scoped(&mut b,claim,reservation,f.due[0]-1,prefix).unwrap();
    let new_key=scoped_deferred_award_due_key(prefix,f.due[0],claim);
    assert_eq!(new_key.len(),deferred_award_due_key(f.due[0],claim).len());
    assert_eq!(b.state.kernel_route.as_ref().unwrap().aux.get(&(TABLE,new_key)).unwrap().len(),64);
    assert!(!b.entries.iter().any(|e|matches!(e,PalwDeltaEntryV2::KernelRouteRow{table,key,..}
        if *table==TABLE&&key.starts_with(DEFERRED_AWARD_DUE))));
    assert!(snapshot_is_minimal(b.state.kernel_route.as_ref().unwrap(),claim,reservation,f.due[0]).unwrap());
    check_winner_stock_snapshot(b.state.kernel_route.as_ref().unwrap()).unwrap();

    for tag in [MATERIAL_PENDING, SUPPLIER_TERMS, SUPPLIER_FUNDING, SUPPLIER_FEE_REMAINING] {
        let mut incomplete = b.state.kernel_route.as_ref().unwrap().clone();
        assert!(incomplete.aux.remove(&(TABLE, public_key(tag, claim))).is_some());
        assert!(check_winner_stock_snapshot(&incomplete).is_err());
    }
    let mut dual=b.state.clone();
    put(dual.kernel_route.as_mut().unwrap(),deferred_award_due_key(f.due[0],claim),&reservation);
    assert!(check_winner_stock_snapshot(dual.kernel_route.as_ref().unwrap()).is_err());
    let mut wrong_prefix=b.state.clone();
    let raw=wrong_prefix.kernel_route.as_mut().unwrap().aux
        .remove(&(TABLE,scoped_deferred_award_due_key(MINIMAL_DEFERRED_AWARD_DUE,f.due[0],claim))).unwrap();
    wrong_prefix.kernel_route.as_mut().unwrap().aux.insert((TABLE,deferred_award_due_key(f.due[0],claim)),raw);
    assert!(check_winner_stock_snapshot(wrong_prefix.kernel_route.as_ref().unwrap()).is_err());

    // The general writer preserves the existing namespace if a legitimate
    // caller shortens a window; the positive Award consumer uses the same key.
    update_deferred_award_window(&mut b,claim,reservation,f.due[0]-2).unwrap();
    let at=f.due[0]-1;
    let due=pending_deferred_award_due(b.state.kernel_route.as_ref().unwrap(),at,claim).unwrap().unwrap();
    assert!(due.0.starts_with(MINIMAL_DEFERRED_AWARD_DUE));
    consume_deferred_award_window(&mut b,claim,reservation,at-1).unwrap();
    assert!(pending_deferred_award_due(b.state.kernel_route.as_ref().unwrap(),at,claim).unwrap().is_none());
    assert!(consume_deferred_award_window(&mut b,claim,reservation,at-1).is_err());
    // Consuming a right is not itself a fabricated positive Award receipt.
    assert!(b.state.qf1_expired_award(claim).is_none());
}

#[test]
fn retained_stock_bound_refuses_excess_before_mutation_without_delaying_due_rows() {
    let f=fixture();let route=f.parent.kernel_route.as_ref().unwrap();
    assert_eq!(due_extent(route,f.due[1],2).unwrap(),2);
    assert!(due_extent(route,f.due[1],1).is_err());
    assert_eq!(due_extent(route,f.due[0]-1,0).unwrap(),0);
    let bound=maximum_pending(&f.activation);
    let frame=9+crate::palw_state_v2::fast_jobs::OFFER.len() as u64+64;
    assert!(bound*frame<=f.activation.schedule.schedule_partition.0[5]);
    assert_eq!(due_extent(route,f.due[1],bound).unwrap(),2);
    let (after,delta)=ordered_component(&f,&f.parent,f.due[1]);
    for i in 0..2 {
        assert_zero_disposition(&after,&f,i,UNIT);
        assert_eq!(expired_entries(&delta,f.claims[i]),1);
    }
}

#[test]
fn two_original_rows_cannot_claim_the_same_accepted_offer_in_one_due_pass() {
    let f=fixture();
    let mut broken=f.parent.clone();
    let mut source=broken.gc2_original_source(f.claims[0]).unwrap().unwrap();
    source.subject.roots[0]=h(99_999);
    source.subject.original_id=crate::palw_tb1::qf1_original_carrier::signing_id(
        &source.work.network_id.as_bytes(),&source.work.registration_id.as_bytes(),source.work.exec_slot,
        &crate::palw_gc2::container_attempt_label(source.subject.attempt),&source_body(&source));
    let duplicate=source.subject.original_id;
    let route=broken.kernel_route.as_mut().unwrap();
    put(route,k(b"R",duplicate),&(source.original_block,source.deadline));
    put(route,k(b"G14CLSE1",duplicate),&source.work.execution_anchor);
    put(route,intake_key(&source),&Qf1PanelOriginal{original_block:source.original_block,deadline:source.deadline,
        registration:source.work.registration_id,funding_ref:source.funding_ref});
    put(route,k(crate::palw_state_v2::gc2_original_receipt::SOURCE_PREFIX,duplicate),&source);
    put(route,public_key(DEFERRED_AWARD_WINDOW,duplicate),&(source.reservation,f.due[0]));
    put(route,scoped_deferred_award_due_key(MINIMAL_DEFERRED_AWARD_DUE,f.due[0],duplicate),&source.reservation);
    assert_eq!(selected_contract(&broken,&f.activation,duplicate,source.reservation,f.due[0]).unwrap(),f.offers[0]);
    assert_rejected_before_any_expiry(&f,&broken,&f.extras);
}

#[test]
fn failed_review_only_removes_the_missing_public_window_pin() {
    let missing = PayloadPinsV1 { missing_public_window: true, ..Default::default() };
    assert!(obligations_required(missing, false));
    assert!(!obligations_required(missing, true));
    for pending in [
        PayloadPinsV1 { public_window_open: true, ..missing },
        PayloadPinsV1 { timely_followup: true, ..missing },
        PayloadPinsV1 { unresolved_case_or_supply: true, ..missing },
        PayloadPinsV1 { unfinished_split: true, ..missing },
        PayloadPinsV1 { unavailable_evidence: true, ..missing },
        PayloadPinsV1 { fault_collection: true, ..missing },
    ] {
        assert!(obligations_required(pending, false));
        assert!(obligations_required(pending, true));
    }
    assert!(!obligations_required(PayloadPinsV1::default(), false));
}

#[test]
fn pins_keep_exact_due_and_nonzero_reservation_until_native_failure_clears() {
    let mut f=fixture();
    let claim=f.claims[0];let reservation=f.reservations[0];
    let source=f.parent.gc2_original_source(claim).unwrap().unwrap();
    let expected=*f.parent.bond_budget().unwrap().claim_row(&reservation).unwrap();
    assert!(expected.liability_sompi>0);
    let original_due=scoped_deferred_award_due_key(MINIMAL_DEFERRED_AWARD_DUE,f.due[0],claim);
    let failure_key=k(b"MinimalReview/v2/failed/",claim);
    let failure=f.parent.kernel_route.as_mut().unwrap().aux.remove(&(TABLE,failure_key.clone())).unwrap();
    let pending_key=k(b"O",claim);
    put(f.parent.kernel_route.as_mut().unwrap(),pending_key.clone(),&(1u32,false));
    assert!(f.parent.fast_payload_pins(claim).unwrap().unwrap().unresolved_case_or_supply);
    assert!(pending_contract(&f.parent,&f.activation,claim,reservation,f.due[0]).unwrap().1);
    // First due is held, but a later unpinned Job still expires in this fold.
    let (mut held,delta)=ordered_component(&f,&f.parent,f.due[1]);
    assert!(held.qf1_expired_award(claim).is_none());
    assert_eq!(held.bond_budget().unwrap().claim_row(&reservation),Some(&expected));
    assert_zero_disposition(&held,&f,1,UNIT);
    assert_eq!(expired_entries(&delta,claim),0);
    assert_eq!(held.kernel_route.as_ref().unwrap().aux.get(&(TABLE,original_due.clone())),
        f.parent.kernel_route.as_ref().unwrap().aux.get(&(TABLE,original_due.clone())));
    // Exercise the generic source-expiry AND reuse clocks beyond both dates.
    let quote_expiry=held.fast_cycle_offer(f.offers[0]).unwrap().unwrap().offer.job.quote.deadline+1;
    let now=expected.reuse_not_before.max(quote_expiry)+1;
    let preserved=pinned_minimal_award_reservations(&held,now).unwrap();
    assert!(preserved.contains(&reservation));
    let model_before=*held.bond_budget().unwrap().model_row(&h(2)).unwrap();
    f.params.bond_budget=Some(PalwBondBudgetMirrorV1{from_daa:100,
        policy:f.budget_policy.clone(),allocation:None});
    let before_tick=held.clone();
    let (ticked,tick_delta)=ordered_component(&f,&held,now);
    assert_eq!(apply_delta_prefix_v2(&before_tick,&tick_delta,tick_delta.entries.len(),&f.params).unwrap(),ticked);
    held=ticked;
    assert_eq!(held.bond_budget().unwrap().claim_row(&reservation),Some(&expected));
    assert_eq!(held.bond_budget().unwrap().model_row(&h(2)),Some(&model_before));
    assert_eq!(held.bond_budget().unwrap().bond_row(&expected.bond).unwrap().open_liability_sompi,expected.liability_sompi);
    assert_eq!(held.qf1_deferred_award_window(claim),Some((reservation,f.due[0])));
    assert_eq!(held.gc2_original_source(claim).unwrap().unwrap(),source);
    drop(preserved);
    // Resolution retains the old source and due bytes; no renewal is issued.
    held.kernel_route.as_mut().unwrap().aux.remove(&(TABLE,pending_key));
    held.kernel_route.as_mut().unwrap().aux.insert((TABLE,failure_key),failure);
    assert!(held.minimal_failed_review(claim).unwrap().is_some());
    assert!(!pinned_minimal_award_reservations(&held,now).unwrap().contains(&reservation));
    let (after,delta)=ordered_component(&f,&held,now);
    assert_zero_disposition(&after,&f,0,UNIT);
    assert_eq!(expired_entries(&delta,claim),1);
    assert_eq!(after.gc2_original_source(claim).unwrap().unwrap(),source);
    assert_eq!(after.bond_budget().unwrap().model_row(&h(2)).unwrap().reserved_sompi,
        model_before.reserved_sompi-UNIT);
    assert!(after.bond_budget().unwrap().bond_row(&expected.bond)
        .is_none_or(|row|row.open_liability_sompi==0));
    assert_eq!(apply_delta_prefix_v2(&held,&delta,delta.entries.len(),&f.params).unwrap(),after);
    let mut reverse=after.clone();
    for entry in delta.entries.iter().rev(){apply_delta_entry(&mut reverse,entry,true).unwrap();}
    assert_eq!(reverse,held);
    let (again,next)=ordered_component(&f,&after,now+1);
    assert_zero_disposition(&again,&f,0,UNIT);
    assert_eq!(expired_entries(&next,claim),0);
}

#[test]
fn missing_court_or_a_failed_receipt_for_another_offer_never_releases_money() {
    let f=fixture();let claim=f.claims[1];
    let mut missing=f.parent.clone();
    missing.kernel_route.as_mut().unwrap().aux.remove(&(TABLE,k(b"fast600/court-contract/v1/",claim)));
    assert_rejected_before_any_expiry(&f,&missing,&f.extras);
    let mut unrelated=f.parent.clone();
    let mut failure=unrelated.minimal_failed_review(claim).unwrap().unwrap();
    failure.offer=h(9_876);
    put(unrelated.kernel_route.as_mut().unwrap(),k(b"MinimalReview/v2/failed/",claim),&failure);
    assert_rejected_before_any_expiry(&f,&unrelated,&f.extras);
}

#[test]
fn public_job_contract_row_follows_original_acceptance_and_survives_reload() {
    use crate::palw_state_v2::gc2_protocol_profile::{PUBLIC_ACTIVATION_KEY, PUBLIC_MINIMAL_KEY};
    let f = fixture();
    let (public, minimal) = crate::palw_gc2::public_minimal_activation_v1::fixture();
    let mut state = PalwChainStateV2::genesis();
    let mut route = PalwKernelRouteStateV1::new(
        crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(h(40), h(41)), None, Default::default(),
    );
    put(&mut route, PUBLIC_ACTIVATION_KEY.to_vec(), &public);
    // Retain a real Original source for this *same* public P2 manifest, accepted
    // before the Minimal cut. Snapshot restore must still validate its original terms.
    let claim = crate::palw_state_v2::gc2_original_receipt::tests::install_funded_fault_source(
        &mut route, &public.manifest, h(700), 0, h(701), h(702), h(703), public.manifest.activation_daa,
    );
    state.kernel_route = Some(route);
    let original = state.gc2_original_source(claim).unwrap().unwrap();
    assert!(original.open_daa < minimal.activation_daa);

    // These are row-codec fixtures. Borrow two distinct offer bodies, never
    // the isolated ledger or its manifest-bound Original and Court rows.
    let mut ids = Vec::new();
    for (offer_id, daa) in f.offers.into_iter().zip([minimal.activation_daa - 1, minimal.activation_daa]) {
        let mut receipt = f.parent.fast_cycle_offer(offer_id).unwrap().unwrap();
        receipt.offer.profile = minimal.profile.id();
        receipt.offer.network = minimal.network;
        receipt.offer.job.gc2.protocol_profile = minimal.base_profile_id;
        receipt.accepted = point(daa);
        receipt.phase = JobPhaseV1::Queued;
        receipt.reward_reservation = receipt.offer.reward_reservation();
        let id = receipt.id();
        put(state.kernel_route.as_mut().unwrap(), k(crate::palw_state_v2::fast_jobs::OFFER, id), &receipt);
        ids.push(id);
    }
    let (old, new) = (ids[0], ids[1]);
    assert_ne!(old, new);
    put(state.kernel_route.as_mut().unwrap(), PUBLIC_MINIMAL_KEY.to_vec(), &minimal);
    assert_eq!(state.fast_job_public_contract(old).unwrap(), None);
    assert!(state.fast_job_public_contract(new).is_err());
    let contract_key = k(b"FastJob/v1/public-minimal/", new);
    put(state.kernel_route.as_mut().unwrap(), contract_key.clone(), &h(8_091));
    assert!(state.fast_job_public_contract(new).is_err());
    let contract = minimal.id().unwrap();
    put(state.kernel_route.as_mut().unwrap(), contract_key, &contract);
    let raw = borsh::to_vec(state.kernel_route.as_ref().unwrap()).unwrap();
    state.kernel_route = Some(borsh::from_slice(&raw).unwrap());
    assert_eq!(state.fast_job_public_contract(new).unwrap(), Some(contract));
    assert_eq!(state.fast_job_public_contract(old).unwrap(), None);
    assert_eq!(state.gc2_original_source(claim).unwrap(), Some(original));
}

#[test]
fn award_inventory_keeps_original_locators_without_a_court_body_until_the_signed_due() {
    let mut f = fixture();
    let claim = f.claims[0];
    let state = &mut f.parent;
    let (origin, _) = state.qf1_original_receipt(claim).unwrap();
    let close = state.qf1_source_close(claim).unwrap();
    assert!(!state.qf1_has_source_body(origin) && !state.qf1_has_source_body(close));
    // Both seeded failures must be ignored. Removing one failed receipt
    // models the unspent source projection only, never an approved Final.
    assert!(state.qf1_award_original_page(None).unwrap().0.is_empty());
    state.kernel_route.as_mut().unwrap().aux.remove(&(TABLE, k(b"MinimalReview/v2/failed/", claim)));
    assert!(PalwStateCarriageV2::from_state(state).qf1_needs_legacy_scan_v1().unwrap());
    let row = (claim, origin);
    assert_eq!(state.qf1_award_original_page(None).unwrap(), (vec![row], None));
    assert!(state.qf1_source_inventory_page(None).unwrap().0.contains(&row));
    assert!(state.qf1_award_original_page(Some(claim)).unwrap().0.is_empty());
    assert!(state.verified_minimal_approval(claim).unwrap().is_none());

    let before = point(f.due[0] - 1);
    state.last_point = Some(before);
    assert!(state.qf1_award_source_pending(claim).unwrap());
    state.last_point = Some(point(f.due[0]));
    assert!(!state.qf1_award_source_pending(claim).unwrap());
    state.last_point = Some(before);
    assert_eq!(state.qf1_award_original_page(None).unwrap().0, vec![row]);
    let window = public_key(DEFERRED_AWARD_WINDOW, claim);
    put(state.kernel_route.as_mut().unwrap(), window, &(f.reservations[1], f.due[0]));
    assert_eq!(state.qf1_award_original_page(None).unwrap_err().kind(), io::ErrorKind::InvalidData);
}

#[test]
fn award_inventory_continues_across_filtered_receipts_and_rechecks_consumption() {
    let mut f = fixture();
    let claim = f.claims[0];
    let state = &mut f.parent;
    let route = state.kernel_route.as_mut().unwrap();
    route.aux.remove(&(TABLE, k(b"MinimalReview/v2/failed/", claim)));
    for n in 1..=130 {
        put(route, k(b"R", h(n)), &(h(10_000 + n), 1u64));
    }
    let mut after = None;
    let mut found = Vec::new();
    for _ in 0..3 {
        let (page, next) = state.qf1_award_original_page(after).unwrap();
        found.extend(page.into_iter().map(|r| r.0));
        assert!(next.is_none_or(|at| after.is_none_or(|old| old < at)));
        after = next;
        if after.is_none() { break; }
    }
    assert_eq!(after, None);
    assert_eq!(found, vec![claim]);
    // Presence is enough to suppress discovery. Authenticating a payment
    // still requires the real native receipt and the actual UTXO.
    let receipt = (TABLE, crate::palw_state_v2::moe3_award::row(b'r', claim.as_byte_slice()));
    state.kernel_route.as_mut().unwrap().aux.insert(receipt.clone(), Vec::new());
    assert!(!state.qf1_award_source_pending(claim).unwrap());
    state.kernel_route.as_mut().unwrap().aux.remove(&receipt);
    assert!(state.qf1_award_source_pending(claim).unwrap());
}

#[test]
fn expiry_checks_every_exec_owner_and_issuance_before_releasing_the_first_job() {
    let f = fixture();
    let id = f.reservations[1];
    let old = *f.parent.bond_budget().unwrap().claim_row(&id).unwrap();
    let mut wrong_bond = old;
    wrong_bond.bond = PalwBondKeyV2(crate::tx::TransactionOutpoint::new(h(9201), 0));
    let mut wrong_model = old;
    wrong_model.model = Some((h(9202), old.model.unwrap().1));
    let mut partial = old;
    partial.reserved.reward_sompi -= 1;
    let mut consumed = old;
    consumed.consumed.claims = 1;
    for changed in [wrong_bond, wrong_model, partial, consumed] {
        let mut broken = f.parent.clone();
        broken.bond_budget.as_mut().unwrap().apply_row(
            PALW_BUDGET_TABLE_CLAIMS_V1, id.as_byte_slice(), &Some(borsh::to_vec(&old).unwrap()),
            &Some(borsh::to_vec(&changed).unwrap()), false,
        ).unwrap();
        assert_rejected_before_any_expiry(&f, &broken, &f.extras);
        assert!(broken.check_minimal_reward_expiries_v1().is_err());
    }
    for (kind, owner) in [(b'r', f.claims[1]), (b'U', f.claims[1]), (b'L', f.claims[1]), (b'G', id)] {
        let mut broken = f.parent.clone();
        let key = crate::palw_state_v2::moe3_award::row(kind, owner.as_byte_slice());
        broken.kernel_route.as_mut().unwrap().aux.insert((TABLE, key), vec![]);
        assert_rejected_before_any_expiry(&f, &broken, &f.extras);
    }
}

#[test]
fn expiry_replay_pairs_each_receipt_with_its_actual_reward_debit_and_due_delete() {
    let f = fixture();
    f.parent.check_minimal_reward_expiries_v1().unwrap();
    let (mut child, delta) = ordered_component(&f, &f.parent, f.due[1]);
    child.last_point = Some(delta.point);
    child.check_minimal_reward_expiries_v1().unwrap();
    check_delta(&f.parent, &delta, false).unwrap();
    check_delta(&child, &delta, true).unwrap();
    super::super::restore::check_minimal_expiry_prefix(&f.parent, &child, delta.point, &delta.entries).unwrap();
    let marker = public_key(DEFERRED_AWARD_EXPIRED, f.claims[1]);
    let id = f.reservations[1];
    let index = delta.entries.iter().position(|entry| matches!(entry,
        PalwDeltaEntryV2::KernelRouteRow {table: TABLE, key, ..} if key == &marker)).unwrap();
    assert!(apply_delta_prefix_v2(&f.parent, &delta, index + 1, &f.params).is_err());
    for amount in [0, UNIT - 1, UNIT + 1] {
        let mut changed = delta.clone();
        let record = (id, f.due[1], amount);
        let PalwDeltaEntryV2::KernelRouteRow { new, .. } = &mut changed.entries[index] else { unreachable!() };
        *new = Some(borsh::to_vec(&record).unwrap());
        let mut altered = child.clone();
        put(altered.kernel_route.as_mut().unwrap(), marker.clone(), &record);
        assert!(check_delta(&f.parent, &changed, false).is_err());
        assert!(check_delta(&altered, &changed, true).is_err());
        if amount != 0 {
            assert!(altered.check_minimal_reward_expiries_v1().is_err());
        }
    }
    let debit = delta.entries.iter().position(|entry| matches!(entry,
        PalwDeltaEntryV2::BondBudgetRow { table: PALW_BUDGET_TABLE_CLAIMS_V1, key, .. }
        if key.as_slice() == id.as_byte_slice().as_slice())).unwrap();
    // Removing an aggregate or a short-window debit keeps the main
    // receipt and owner bytes intact, but cannot free another Job's capacity.
    let account = debit - 1;
    let model = debit - 2;
    assert!(matches!(&delta.entries[model], PalwDeltaEntryV2::BondBudgetRow {table: PALW_BUDGET_TABLE_MODELS_V1, ..}));
    for missing in [model, account, debit + 1, debit + 2] {
        let mut changed = delta.clone();
        changed.entries.remove(missing);
        assert!(check_delta(&f.parent, &changed, false).is_err());
        assert!(super::super::restore::finish_minimal_expiry(&f.parent, &changed, true).is_err());
    }
    for missing in [debit, index, index + 1] {
        let mut changed = delta.clone();
        changed.entries.remove(missing);
        assert!(check_delta(&f.parent, &changed, false).is_err());
        assert!(check_delta(&child, &changed, true).is_err());
    }
    child.last_point = Some(point(f.due[1] - 1));
    assert!(child.check_minimal_reward_expiries_v1().is_err());
}

#[test]
fn expired_exec_returns_reward_room_once_for_a_distinct_follow_on_job() {
    let f = fixture();
    let prior = f.parent.bond_budget().unwrap();
    let old = *prior.claim_row(&f.reservations[0]).unwrap();
    let model = old.model.unwrap().0;
    // Reward expiry must not reset the separate short-window claim count.
    let burst_end = old.accepted_daa + f.budget_policy.hold.as_ref().unwrap().burst_window_daa;
    let now = f.due[1].max(burst_end);
    let (mut after, delta) = ordered_component(&f, &f.parent, now);
    after.last_point = Some(delta.point);
    let book = after.bond_budget.as_mut().unwrap();
    let mut writes = Vec::new();
    book.release_due(now, &mut writes);
    let next = h(9301);
    let reward = prior.model_row(&model).unwrap().reserved_sompi;
    assert_eq!(book.model_row(&model).unwrap().reserved_sompi, reward - 2 * UNIT);
    let ask = PalwBudgetAskV1 { block_units: old.reserved.block_units, reward_sompi: UNIT,
        final_weight: old.reserved.final_weight, liability_sompi: old.liability_sompi };
    let origin = PalwBudgetOriginV1::FastJobOffer { offer: h(9302), source_anchor: h(9303), expires_at: now + 200 };
    let grant = book.reserve_quoted_exec(&f.budget_policy, 1_000 * UNIT, next, old.bond, model,
        now, ask, origin, false, &mut writes).unwrap();
    assert_eq!(grant.reward_sompi, UNIT);
    assert_eq!(book.model_row(&model).unwrap().reserved_sompi, reward - UNIT);
    assert_eq!(book.bond_row(&old.bond).unwrap().window.reward_sompi,
        prior.bond_row(&old.bond).unwrap().window.reward_sompi - UNIT);
    assert_eq!(book.claim_row(&f.reservations[1]).unwrap().reserved.reward_sompi, 0);
    assert_eq!(book.claim_row(&next).unwrap().origin, origin);
    let before_retry = writes.len();
    assert_eq!(book.expire_unawarded_exec_reward(&f.reservations[0], &mut writes), Ok(0));
    assert_eq!(writes.len(), before_retry);
    book.check_consistency().unwrap();
    after.check_minimal_reward_expiries_v1().unwrap();
    assert_zero_disposition(&after, &f, 0, UNIT);
}
