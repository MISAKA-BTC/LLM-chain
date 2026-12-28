//! New unsigned trials only. Every holder reviews the same selected model
//! population, but a template authorizes a single immutable generation.
use super::*;
use kaspa_consensus_core::{
    palw_fast_final600::FastFinalProfileV1, palw_tb1::mad2_admission::registration::registered_hex64_active,
    palw_tir_container_v1::palw_tir_bound_container_v1,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Binding {
    class: Hash64,
    artifact: Hash64,
    descriptor: Hash64,
    accepted: Hash64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Admission {
    Unavailable,
    Paused,
    Genesis(Binding),
    Decision(Binding),
}

fn inspect(state: &PalwChainStateV2, class: Hash64, daa: u64, cut: Option<u64>) -> io::Result<Admission> {
    let row = state.class(&class).ok_or_else(|| bad("selected class index lost its registration"))?;
    let artifact = row.artifact_root;
    // Never substitute a ballot when an installed Genesis opening is
    // inactive or unbound. The CLI model review uses the same distinction.
    let binding = palw_tir_bound_container_v1(state, class);
    let (model, genesis) = if let Some(g) = state.genesis_work(class)? {
        if g.activation_daa > daa || g.model.artifact != artifact || binding.is_none_or(|b| b.container_root != g.container_root) {
            return Ok(Admission::Unavailable);
        }
        (Binding { class, artifact, descriptor: g.model.descriptor, accepted: g.id() }, true)
    } else {
        let Some((accepted, vote)) = state.effective_admission_receipt_at_cut(class, daa, cut) else {
            return Ok(Admission::Unavailable);
        };
        if !vote.yes
            || vote.proposal.model != class
            || vote.proposal.artifact_root != artifact
            || state.common_admission_conflict(vote.anchor).is_some()
        {
            return Ok(Admission::Unavailable);
        }
        (Binding { class, artifact, descriptor: vote.proposal.descriptor, accepted }, false)
    };
    if !state.model_mining_authorized_at_cut(class, daa, cut) {
        return Ok(if state.model_mining_temporarily_paused_at_cut(class, artifact, model.accepted, model.descriptor, daa, cut) {
            Admission::Paused
        } else {
            Admission::Unavailable
        });
    }
    if state.tir_class_v1(&class).is_none()
        || binding.is_none_or(|b| b.bound_daa > daa)
        || state.moe3_market(class).is_none_or(|market| market.effective_reserve().is_err())
    {
        return Ok(Admission::Unavailable);
    }
    Ok(if genesis { Admission::Genesis(model) } else { Admission::Decision(model) })
}

// An unrelated eligible class never satisfies a held template. Keep the
// cause attached to the addressed model when multiple holders read one cut.
#[derive(Default, Clone, Copy, Debug, Eq, PartialEq)]
enum Target {
    #[default]
    Absent,
    Unavailable,
    Paused,
    DifferentGeneration,
    WorkMismatch,
    Eligible,
}

#[derive(Default, Debug, Eq, PartialEq)]
struct Selection {
    genesis: usize,
    decisions: usize,
    paused: usize,
    unreadable: usize,
    target: Target,
}

// No scan-order preference and no rebinding to the first eligible model.
// A failed read for this template remains an error. Another model's bad
// opening is counted separately and confers no authority over either job.
fn select(
    classes: impl IntoIterator<Item = Hash64>,
    expected: Binding,
    mut inspect: impl FnMut(Hash64) -> io::Result<Admission>,
    verify: impl FnOnce() -> io::Result<bool>,
) -> io::Result<Selection> {
    let mut live = Selection::default();
    for class in classes {
        let model = match inspect(class) {
            Err(error) if class == expected.class => return Err(error),
            Err(_) => {
                live.unreadable += 1;
                continue;
            }
            Ok(Admission::Unavailable) => {
                if class == expected.class {
                    live.target = Target::Unavailable;
                }
                continue;
            }
            Ok(Admission::Paused) => {
                if class == expected.class {
                    live.target = Target::Paused;
                }
                live.paused += 1;
                continue;
            }
            Ok(Admission::Genesis(m)) => {
                live.genesis += 1;
                m
            }
            Ok(Admission::Decision(m)) => {
                live.decisions += 1;
                m
            }
        };
        if class == expected.class {
            live.target = if model == expected { Target::Eligible } else { Target::DifferentGeneration };
        }
    }
    if live.target == Target::Eligible && !verify()? {
        live.target = Target::WorkMismatch;
    }
    Ok(live)
}

pub(super) fn eligible(
    params: &Params,
    state: &PalwChainStateV2,
    profile: &FastFinalProfileV1,
    daa: u64,
    template: &Template,
) -> io::Result<bool> {
    let job = &template.job;
    let class = job.class_id;
    if !profile.permits_job_class(class) || job.quote.model != class || job.quote.artifact_root != job.model_root {
        return Ok(false);
    }
    // Earlier single-class offers keep their own native pricing path.
    if !params.resident_service_v3_active_at(daa) && !profile.uses_admitted_classes() {
        return Ok(true);
    }
    if !registered_hex64_active(params, daa) {
        return Ok(false);
    }
    let expected = Binding { class, artifact: job.model_root, descriptor: job.descriptor, accepted: job.accepted_model };
    let cut = params.palw_current_protocol_cut();
    let live = select(
        state.class_ids(),
        expected,
        |id| inspect(state, id, daa, cut),
        || {
            let Some(verified) = state.verified_model_work(params, class, expected.accepted, daa)? else { return Ok(false) };
            let model = verified.model();
            Ok(verified.decision() == expected.accepted
                && model.model == class
                && model.artifact == expected.artifact
                && model.descriptor == expected.descriptor
                && model.tokenizer == job.tokenizer
                && template.w_job_max > 0
                && template.w_job_max <= model.w_max)
        },
    )?;
    kaspa_core::debug!(
        "[palw-tb1-holder] selected Job models daa={} genesis={} admitted={} paused={} unreadable={} template_class={} eligible={} target={:?}",
        daa,
        live.genesis,
        live.decisions,
        live.paused,
        live.unreadable,
        class,
        live.target == Target::Eligible,
        live.target
    );
    Ok(live.target == Target::Eligible)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding(n: u64) -> Binding {
        let h = Hash64::from_u64_word;
        Binding { class: h(n), artifact: h(n + 20), descriptor: h(n + 40), accepted: h(n + 60) }
    }

    #[test]
    fn selected_models_keep_one_holder_per_authorized_template_and_resume_after_pause() {
        let mut ids: Vec<_> = (1..=7).map(|i| binding(i).class).collect();
        for order in 0..2 {
            if order == 1 {
                ids.reverse();
            }
            for paused in [true, false, true] {
                for target in 1..=7 {
                    let mut verified = 0;
                    let live = select(
                        ids.iter().copied(),
                        binding(target),
                        |id| {
                            let i = (1..=7).find(|&i| binding(i).class == id).unwrap();
                            Ok(match i {
                                1 | 2 => Admission::Genesis(binding(i)),
                                4 if paused => Admission::Paused,
                                _ => Admission::Decision(binding(i)),
                            })
                        },
                        || {
                            verified += 1;
                            Ok(true)
                        },
                    )
                    .unwrap();
                    assert_eq!((live.genesis, live.decisions, live.paused), if paused { (2, 4, 1) } else { (2, 5, 0) });
                    assert_eq!(live.target == Target::Eligible, target != 4 || !paused);
                    assert_eq!(verified, usize::from(live.target == Target::Eligible));
                }
            }
        }
    }

    #[test]
    fn six_independent_paid_holders_continue_across_partial_failure_and_recovery() {
        // Six distinct signed-template identities plus a recovery-only
        // class. No holder can substitute that class or another payer.
        let classes = std::array::from_fn::<_, 7, _>(|index| binding(index as u64));
        for recovering in [false, true, false] {
            std::thread::scope(|scope| {
                let workers: Vec<_> = classes[1..]
                    .iter()
                    .copied()
                    .map(|expected| {
                        scope.spawn(move || {
                            let mut verified = 0;
                            let result = select(
                                classes.map(|b| b.class),
                                expected,
                                |id| {
                                    let model = *classes.iter().find(|b| b.class == id).unwrap();
                                    if !recovering {
                                        if id == classes[1].class {
                                            return Err(io::ErrorKind::PermissionDenied.into());
                                        }
                                        if id == classes[2].class {
                                            return Ok(Admission::Paused);
                                        }
                                        if id == classes[3].class {
                                            return Ok(Admission::Decision(Binding { accepted: classes[0].accepted, ..model }));
                                        }
                                    }
                                    Ok(if id == classes[0].class { Admission::Genesis(model) } else { Admission::Decision(model) })
                                },
                                || {
                                    verified += 1;
                                    Ok(true)
                                },
                            );
                            (result, verified)
                        })
                    })
                    .collect();
                for (index, task) in workers.into_iter().enumerate() {
                    let (result, verified) = task.join().unwrap();
                    match (recovering, index) {
                        (false, 0) => assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied),
                        (false, 1) => assert_eq!(result.unwrap().target, Target::Paused),
                        (false, 2) => assert_eq!(result.unwrap().target, Target::DifferentGeneration),
                        _ => {
                            let selected = result.unwrap();
                            assert_eq!(selected.target, Target::Eligible);
                            assert_eq!(selected.unreadable, usize::from(!recovering));
                        }
                    }
                    assert_eq!(verified, usize::from(recovering || index >= 3));
                }
            });
        }
    }

    #[test]
    fn stale_or_unavailable_model_never_substitutes_another_authorization() {
        let expected = binding(1);
        let other = binding(2);
        for candidate in [
            Admission::Unavailable,
            Admission::Paused,
            Admission::Decision(Binding { accepted: other.accepted, ..expected }),
            Admission::Decision(Binding { artifact: other.artifact, ..expected }),
            Admission::Genesis(Binding { descriptor: other.descriptor, ..expected }),
        ] {
            let live = select(
                [other.class, expected.class],
                expected,
                |id| Ok(if id == expected.class { candidate } else { Admission::Decision(other) }),
                || panic!("unmatched template reached model verification"),
            )
            .unwrap();
            assert!(live.target != Target::Eligible);
        }
        assert_eq!(
            select([expected.class], expected, |_| Ok(Admission::Genesis(expected)), || Ok(false)).unwrap().target,
            Target::WorkMismatch
        );
        assert!(select([expected.class], expected, |_| Err(io::ErrorKind::WouldBlock.into()), || Ok(true)).is_err());
        let live = select(
            [other.class, expected.class],
            expected,
            |id| {
                if id == expected.class { Ok(Admission::Decision(expected)) } else { Err(bad("unreadable unrelated opening")) }
            },
            || Ok(true),
        )
        .unwrap();
        assert!(live.target == Target::Eligible);
        assert_eq!(live.unreadable, 1);
    }
}
