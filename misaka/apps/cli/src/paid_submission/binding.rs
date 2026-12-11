//! Sign the exact published opening against the existing registration at the selected tip.
use super::{error, mad2_intake_carriage, persist_new};
use crate::{CliResult, keys::KeySource, node::Ctx, wallet};
use kaspa_consensus_core::{
    Hash64,
    palw_tir_container_v1::{self as container, PalwTirContainerBindingV1},
};
use kaspa_rpc_core::api::rpc::RpcApi;
use std::path::Path;

pub(crate) async fn sign(
    ctx: &Ctx,
    keys: &KeySource,
    review: crate::paid_submission::ReviewedBlock,
    class: Hash64,
    root: Hash64,
    opening: &Path,
    output: &Path,
) -> CliResult {
    if ctx.palw_drill_genesis_salt.is_some() {
        return Err(error("expected public network profile"));
    }
    let node = wallet::connect(ctx).await?;
    let pinned = review.resolve_at(&node).await?;
    let (view, head) = mad2_intake_carriage(&node, pinned).await?;
    if !node.params.palw_tir_container_identity_v1_fence().is_some_and(|f| f.is_active(head.daa_score)) {
        return Err(error("container binding is inactive at the pinned tip"));
    }
    let state = &view.state;
    let binding: PalwTirContainerBindingV1 =
        borsh::from_slice(&misaka_cli::paid_hex64::read(opening, node.params.max_block_mass as usize).map_err(error)?)
            .map_err(error)?;
    if binding.container_root != root || container::palw_tir_bound_container_v1(state, class).is_some() {
        return Err(error("unexpected opening root or an existing immutable binding"));
    }
    let inventory = state.class(&class).ok_or_else(|| error("unknown model class"))?.artifact_root;
    let record = state.tir_class_v1(&class).ok_or_else(|| error("missing registered TIR program"))?;
    let checked = container::check_tir_container_binding_v1(&binding, &class, &inventory, record, head.daa_score).map_err(error)?;
    let (bond, registrant) = container::palw_tir_container_binding_signer_v1(state, &binding)
        .map_err(error)?
        .ok_or_else(|| error("missing active registrant for this opening"))?;
    let selected = node
        .client
        .get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest { view: "mad2-admission".into(), key: class.to_string() })
        .await
        .map_err(error)?;
    let status: serde_json::Value = serde_json::from_str(&selected.view_json).map_err(error)?;
    let model = &status["model"];
    if !selected.available
        || !selected.found
        || status["selectedBlock"] != pinned.to_string()
        || model["model"] != class.to_string()
        || model["registeredTirInventoryRoot"] != inventory.to_string()
        || model["activeContainerRegistrantBond"] != kaspa_consensus_core::palw_user_views_v1::palw_bond_key_text_v1(bond)
        || !model.get("containerBinding").is_some_and(serde_json::Value::is_null)
    {
        return Err(error("selected model, active registrant or binding differs from the reviewed parent"));
    }
    let key = keys.load_key()?;
    if key.public_key() != registrant.pubkey.as_slice() {
        return Err(error("signing key differs from the active registrant"));
    }
    let message = container::palw_tir_container_binding_message_v1(crate::bond::network_domain(&node), &binding);
    let signature = key.sign_with_context(message.as_byte_slice(), container::PALW_TIR_CONTAINER_BINDING_SIGNATURE_CONTEXT_V1);
    let object = misaka_palw_sdk::tir_container::tir_container_binding_object_v1(binding, signature.to_vec());
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("selected tip changed during binding preparation"));
    }
    persist_new(output, |file| borsh::to_writer(file, &object).map_err(error))?;
    println!(
        "{}",
        serde_json::json!({"class":class,"container":root,"inventory":inventory,"tokenizer":record.tokenizer_id,
        "innerLeafCount":checked.inner_leaf_count,"registrantBond":kaspa_consensus_core::palw_user_views_v1::palw_bond_key_text_v1(bond),
        "message":message,"pinnedBlock":pinned,"object":output})
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn published_smollm2_opening_recomputes_the_reviewed_root_and_registrant_message() {
        let bytes = include_bytes!("../../../../../docs/evidence/palw/testnet12-smollm2-initial-binding.borsh");
        let review: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../../docs/evidence/palw/testnet12-smol-registrant-signing-review-23763.json"
        ))
        .unwrap();
        let binding: PalwTirContainerBindingV1 = borsh::from_slice(bytes).unwrap();
        assert_eq!(binding.opening.root_v1(), binding.container_root);
        assert_eq!(review["adoptedContainer"], binding.container_root.to_string());
        assert_eq!(review["registeredClass"], binding.class_id.to_string());
        let domain = serde_json::from_value(review["networkDomain"].clone()).unwrap();
        assert_eq!(review["signatureMessage"], container::palw_tir_container_binding_message_v1(domain, &binding).to_string());
    }
}
