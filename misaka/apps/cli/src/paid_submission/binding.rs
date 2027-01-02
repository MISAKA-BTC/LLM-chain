//! Prepare a reviewed opening against the existing registration at the selected tip.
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
    let legacy = container::palw_tir_container_binding_signer_v1(state, &binding).map_err(error)?;
    let identity = state.model_registration_key(class);
    let public_key = identity.as_deref().or_else(|| legacy.map(|(_, bond)| bond.pubkey.as_slice()))
        .ok_or_else(|| error("missing active registrant for this opening"))?;
    let bond = legacy.map(|(key, _)| kaspa_consensus_core::palw_user_views_v1::palw_bond_key_text_v1(key));
    let identity_id = identity.as_ref().map(|pk| kaspa_hashes::blake2b_512_address_payload(pk));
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
        || model["activeContainerRegistrantBond"] != serde_json::json!(bond)
        || model["registrationIdentity"] != serde_json::json!(identity_id)
        || !model.get("containerBinding").is_some_and(serde_json::Value::is_null)
    {
        return Err(error("selected model, active registrant or binding differs from the reviewed parent"));
    }
    let key = keys.load_key()?;
    if key.public_key() != public_key {
        return Err(error("signing key differs from the active registrant"));
    }
    let message = container::palw_tir_container_binding_message_v1(crate::bond::network_domain(&node), &binding);
    let writer = node.writer()?;
    let signature = key.sign_with_context(message.as_byte_slice(), container::PALW_TIR_CONTAINER_BINDING_SIGNATURE_CONTEXT_V1);
    drop(writer);
    let object = misaka_palw_sdk::tir_container::tir_container_binding_object_v1(binding, signature.to_vec());
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("selected tip changed during binding preparation"));
    }
    let _writer = node.writer()?;
    persist_new(output, |file| borsh::to_writer(file, &object).map_err(error))?;
    println!(
        "{}",
        serde_json::json!({"class":class,"container":root,"inventory":inventory,"tokenizer":record.tokenizer_id,
        "innerLeafCount":checked.inner_leaf_count,"registrantBond":bond,"registrationIdentity":identity_id,
        "message":message,"pinnedBlock":pinned,"object":output})
    );
    Ok(())
}

#[cfg(feature = "paid-devnet")]
fn check_genesis_view(status: &serde_json::Value, pinned: Hash64, class: Hash64, inventory: Hash64) -> CliResult {
    let model = &status["model"];
    if status["selectedBlock"] != pinned.to_string()
        || model["model"] != class.to_string()
        || model["registeredTirInventoryRoot"] != inventory.to_string()
        || !model.get("activeContainerRegistrantBond").is_some_and(serde_json::Value::is_null)
        || !model.get("containerBinding").is_some_and(serde_json::Value::is_null)
    {
        return Err(error("selected genesis registration or binding differs from the reviewed parent"));
    }
    Ok(())
}

/// Only the pinned paid Devnet genesis sentinel is eligible. A retired or missing
/// bond on a later registration cannot opt into this command.
#[cfg(feature = "paid-devnet")]
pub(crate) async fn prepare_devnet_genesis(
    ctx: &Ctx,
    review: crate::paid_submission::ReviewedBlock,
    class: Hash64,
    inventory: Hash64,
    root: Hash64,
    opening: &Path,
    output: &Path,
) -> CliResult {
    if ctx.network != "devnet-1"
        || !ctx.paid_network_selected()
        || !ctx.rpc.as_deref().is_some_and(crate::node::paid_devnet_rpc_is_loopback)
        || ctx.override_params_file.is_some()
    {
        return Err(error("expected a pinned paid devnet-1 profile and explicit loopback RPC"));
    }
    let node = wallet::connect(ctx).await?;
    // The manifest derives the enrolled class ID from its fixed TIR program and inventory.
    if node.params.paid_devnet_manifest().and_then(|m| m.model_enrollment_payer(class)).is_none() {
        return Err(error("class is not the pinned paid Devnet genesis model"));
    }
    let binding: PalwTirContainerBindingV1 =
        borsh::from_slice(&misaka_cli::paid_hex64::read(opening, node.params.max_block_mass as usize).map_err(error)?)
            .map_err(error)?;
    if binding.class_id != class || binding.container_root != root {
        return Err(error("opening differs from the reviewed class or container root"));
    }
    let pinned = review.resolve_at(&node).await?;
    let (view, head) = mad2_intake_carriage(&node, pinned).await?;
    if !node.params.palw_tir_container_identity_v1_fence().is_some_and(|f| f.is_active(head.daa_score)) {
        return Err(error("container binding is inactive at the pinned tip"));
    }
    let state = &view.state;
    let row = state.class(&class).ok_or_else(|| error("missing genesis model registration"))?;
    if row.artifact_root != inventory
        || row.registrant_bond.is_some()
        || container::palw_tir_container_binding_signer_v1(state, &binding).map_err(error)?.is_some()
        || container::palw_tir_bound_container_v1(state, class).is_some()
    {
        return Err(error("expected an unbound genesis model with the reviewed inventory and no registrant"));
    }
    let record = state.tir_class_v1(&class).ok_or_else(|| error("missing registered TIR program"))?;
    let checked = container::check_tir_container_binding_v1(&binding, &class, &inventory, record, head.daa_score).map_err(error)?;
    let selected = node
        .client
        .get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest { view: "mad2-admission".into(), key: class.to_string() })
        .await
        .map_err(error)?;
    if !selected.available || !selected.found {
        return Err(error("selected genesis model view unavailable"));
    }
    check_genesis_view(&serde_json::from_str(&selected.view_json).map_err(error)?, pinned, class, inventory)?;
    let object = misaka_palw_sdk::tir_container::tir_container_binding_object_v1(binding, Vec::new());
    if node.client.get_block_dag_info().await.map_err(error)?.sink != pinned {
        return Err(error("selected tip changed during binding preparation"));
    }
    persist_new(output, |file| borsh::to_writer(file, &object).map_err(error))?;
    println!(
        "{}",
        serde_json::json!({"class":class,"container":root,"inventory":inventory,"tokenizer":record.tokenizer_id,
            "innerLeafCount":checked.inner_leaf_count,"registrantBond":null,"pinnedBlock":pinned,
            "genesis":node.params.genesis.hash,"object":output,"carrierSignatureRequired":true,"submitted":false})
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "paid-devnet")]
    #[test]
    fn devnet_genesis_requires_explicit_absence_at_the_reviewed_model_and_parent() {
        let [pin, class, inventory] = [1, 2, 3].map(|n| Hash64::from_bytes([n; 64]));
        let status = serde_json::json!({"selectedBlock":pin.to_string(),"model":{
            "model":class.to_string(),"registeredTirInventoryRoot":inventory.to_string(),
            "activeContainerRegistrantBond":null,"containerBinding":null
        }});
        assert!(check_genesis_view(&status, pin, class, inventory).is_ok());
        assert!(check_genesis_view(&status, class, class, inventory).is_err());
        assert!(check_genesis_view(&status, pin, pin, inventory).is_err());
        assert!(check_genesis_view(&status, pin, class, pin).is_err());
        for key in ["activeContainerRegistrantBond", "containerBinding"] {
            let mut changed = status.clone();
            changed["model"].as_object_mut().unwrap().remove(key);
            assert!(check_genesis_view(&changed, pin, class, inventory).is_err());
            changed["model"][key] = serde_json::json!("present");
            assert!(check_genesis_view(&changed, pin, class, inventory).is_err());
        }
    }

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
