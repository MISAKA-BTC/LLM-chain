//! Direct checks and public refutation routes (PRINCIPLES §8).
//! Compact contracts are retired. Historical wire decoders use a common rejection reason.

/// The refusal every retired compact admission entry returns.
pub const PALW_COMPACT_CONTRACT_RETIRED_REASON_V1: &str =
    "compact relation contracts are retired (PRINCIPLES §8): no new compact contract, proof binding or compact class is admitted";

/// Whole native class coverage from authenticated route rows. This is a
/// deterministic compiler/read API; it grants no receipt success or activation.
/// Unlike a caller supplied stage list, every registered pipeline/composite
/// component, memory step multiplier and exact retrieval/edge boundary is bound.
pub fn palw_native_compact_coverage_v2(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    class: misaka_palw_kernel::hash::Digest,
    compile: misaka_palw_kernel::claim_compact_v1::CompactCompileParamsV1,
) -> Result<misaka_palw_kernel::claim_compact_v1::native_v2::NativeCompactCoverageV2, String> {
    let ledger = route.ledger()?;
    misaka_palw_kernel::claim_compact_v1::native_v2::compile_native_class_v2(&ledger, class, compile)
}

/// **RFC-0007 item 1: the per-class check inventory** from authenticated route rows — for every relation of every stage (every
/// step of a memory stage), exact recomputation, a direct check with its stated single-element (sparse) miss bound, or a listed
/// refusal; every exact boundary; and the routing / history / gather routes with their derived court bounds. A read API: it
/// grants no receipt, credit, weight, Final or activation, and it is not a computation proof (PRINCIPLES §8).
pub fn palw_native_check_inventory_v2(
    route: &crate::palw_kernel_route_v1::PalwKernelRouteStateV1,
    class: misaka_palw_kernel::hash::Digest,
    compile: misaka_palw_kernel::claim_compact_v1::CompactCompileParamsV1,
) -> Result<misaka_palw_kernel::claim_compact_v1::native_inventory_v2::NativeClassInventoryV2, String> {
    let ledger = route.ledger()?;
    misaka_palw_kernel::claim_compact_v1::native_inventory_v2::native_class_inventory_v2(&ledger, class, compile)
}

/// One public refutation route (RFC-0007 item 1) and the court it reaches for each kind of class, with its named measured cost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PalwPublicRefutationRouteV2 {
    pub route: misaka_palw_kernel::claim_compact_v1::native_inventory_v2::NativeRefutationRouteV2,
    /// Native (TIR) classes: where a refutation is filed; its derived bound is the authenticated plan's worst court filing.
    pub native_court: &'static str,
    /// UNKNOWN until measured (`None`).
    pub native_measured_us: Option<u64>,
    /// Legacy PALW shape profiles: the carrier and terminal; bounded by the court close ceiling and the terminal's typed reservation.
    pub profile_court: &'static str,
    /// UNKNOWN until measured (`None`).
    pub profile_measured_us: Option<u64>,
}

/// **The three routes and their courts.** The profile side of routing and gather is served only under a class's immutable router
/// binding (aux 139) past `palw_memory_routing_court_v2` — dormant on every shipped preset; a Kimi card as declared is not
/// bindable and stays unadjudicable. No route chooses a router, and no route is a credit path.
pub const PALW_PUBLIC_REFUTATION_ROUTES_V2: [PalwPublicRefutationRouteV2; 3] = {
    use misaka_palw_kernel::claim_compact_v1::native_inventory_v2 as inv;
    [
        PalwPublicRefutationRouteV2 {
            route: inv::NativeRefutationRouteV2::Routing,
            native_court: "the plan's court for TopK/compare/select/reduce-max (element or instance recompute)",
            native_measured_us: inv::NATIVE_ROUTE_MEASURED_US_ROUTING_V2,
            profile_court: "object tag 244 RoutedStep: the step court's routing appendix under the bound router row",
            profile_measured_us: crate::palw_memory_routing_v2::PALW_ROUTE_COST_ROUTING_US_V2,
        },
        PalwPublicRefutationRouteV2 {
            route: inv::NativeRefutationRouteV2::History,
            native_court: "the plan's court for state write / history append, state boundaries and memory step continuity",
            native_measured_us: inv::NATIVE_ROUTE_MEASURED_US_HISTORY_V2,
            profile_court: "object tag 243 anchored GDN step; tag 244 GdnTransition / GdnConvWindow; the step court's KV anchors",
            profile_measured_us: crate::palw_memory_routing_v2::PALW_ROUTE_COST_HISTORY_US_V2,
        },
        PalwPublicRefutationRouteV2 {
            route: inv::NativeRefutationRouteV2::Gather,
            native_court: "the plan's court for index gather; exact snapshot retrieval re-execution",
            native_measured_us: inv::NATIVE_ROUTE_MEASURED_US_GATHER_V2,
            profile_court: "object tag 244 RoutedStep: the routed expert reader recomputed under its bound router",
            profile_measured_us: crate::palw_memory_routing_v2::PALW_ROUTE_COST_GATHER_US_V2,
        },
    ]
};
