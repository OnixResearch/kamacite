#![cfg_attr(
    dylint_lib = "octet",
    allow(
        tigerstyle::assertion_density,
        tigerstyle::non_trait_imports,
        reason = "Zero-I/O pure Preserves, FunctionAddress, and EvidenceChain facade for Vein/Mneme consumers."
    )
)]

//! Pure zero-I/O Preserves, `FunctionAddress`, and `EvidenceChain` export
//! boundary for downstream consumers (`vein-core`, `compiler-lab`, `octet`,
//! and `mneme`).
//!
//! Nothing in this module touches filesystem, network, environment, process,
//! or clock I/O; every input is a value and every output is a deterministic
//! canonical Preserves encoding or domain-separated BLAKE3 identity.

pub use crate::evidence_chain::{
    EVIDENCE_CHAIN_CANONICAL_CODEC, EVIDENCE_CHAIN_ENVELOPE_SCHEMA_VERSION,
    EVIDENCE_CHAIN_JSON_PROJECTION, EvidenceChainEnvelope, EvidenceChainEnvelopeBody,
    EvidenceChainEnvelopeInput, EvidenceChainJsonProjection, EvidenceChainParentLink,
    EvidenceChainProfileRoot, EvidenceChainProjectionRecord, EvidenceKind, ParentLinkDomain,
    build_evidence_chain_envelope, evidence_chain_canonical_bytes, evidence_chain_collection_root,
    evidence_chain_json_projection, function_address_evidence_chain_input,
    validate_evidence_chain_envelope_input, validate_evidence_chain_json_projection,
};
pub use crate::function_address::{
    FUNCTION_ADDRESS_CANONICAL_CODEC, FUNCTION_ADDRESS_JSON_PROJECTION,
    FUNCTION_ADDRESS_PRODUCER_PROFILE_SCHEMA_VERSION, FUNCTION_ADDRESS_RECEIPT_SCHEMA_VERSION,
    FUNCTION_ADDRESS_VALENCE_PROJECTION_SCHEMA_VERSION, FunctionAddressCaveat,
    FunctionAddressDependencyEdge, FunctionAddressDependencyIdentityKind,
    FunctionAddressJsonProjection, FunctionAddressProducer, FunctionAddressProducerProfile,
    FunctionAddressReceiptBody, FunctionAddressReceiptEnvelope, FunctionAddressReceiptInput,
    FunctionAddressReceiptResult, FunctionAddressReceiptTrustClass, FunctionAddressRecord,
    FunctionAddressSourceEnvelope, FunctionAddressSpan, FunctionAddressValenceArtifact,
    FunctionAddressValenceProjection, classify_function_address_receipt,
    export_function_address_valence_projection, function_address_canonical_bytes,
    function_address_json_projection, function_address_producer_profile,
    function_address_projection_json, validate_function_address_json_projection,
    validate_function_address_producer, validate_function_address_receipt,
};
pub use crate::identity::{
    Blake3Hex, EvidenceChainIdentity, FunctionAddressIdentity, IdentityDomain, ReceiptIdentity,
    SourceIdentity, WireIdentity, compute_identity,
};
pub use crate::preserves_codec::{
    CanonicalPreservesArtifact, PRESERVES_CANONICAL_CODEC, PreservesCodecError, PreservesLimits,
    PreservesSchema, PreservesSyntax, canonicalize_preserves, decode_typed_preserves,
    encode_typed_preserves, verify_typed_preserves,
};
pub use crate::vein::audit::{
    NickelContractBinding, NickelContractsManifest, VEIN_NICKEL_CONTRACTS_SCHEMA_VERSION,
    VeinSourceEnvelope,
};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Deterministic canonical Preserves record paired with its domain-separated
/// BLAKE3 identity, suitable for Vein and Mneme pure-core interchange.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CanonicalVeinRecord {
    pub schema_version: String,
    pub canonical_codec: String,
    pub record_identity: WireIdentity,
    pub packed_bytes: Vec<u8>,
    pub text_projection: String,
}

/// Encodes any serializable Vein/Mneme record into canonical packed Preserves
/// bytes with zero I/O and binds it to a domain-separated BLAKE3 identity.
pub fn encode_vein_preserves_record<T: Serialize>(
    schema_version: &str,
    root_label: &str,
    domain: IdentityDomain,
    value: &T,
) -> Result<CanonicalVeinRecord, PreservesCodecError> {
    let artifact = encode_typed_preserves(
        value,
        PreservesSchema {
            schema_version,
            root_label,
        },
        PreservesLimits::default(),
    )?;
    let record_identity = compute_identity(domain, &artifact.packed_bytes);
    Ok(CanonicalVeinRecord {
        schema_version: artifact.schema_version,
        canonical_codec: artifact.canonical_codec,
        record_identity,
        packed_bytes: artifact.packed_bytes,
        text_projection: artifact.text_projection,
    })
}

/// Verifies and decodes canonical packed Preserves bytes produced by
/// [`encode_vein_preserves_record`] without performing any I/O.
pub fn decode_vein_preserves_record<T: DeserializeOwned>(
    schema_version: &str,
    root_label: &str,
    packed_bytes: &[u8],
) -> Result<T, PreservesCodecError> {
    let artifact = canonicalize_preserves(
        packed_bytes,
        PreservesSyntax::Packed,
        PreservesSchema {
            schema_version,
            root_label,
        },
        PreservesLimits::default(),
    )?;
    decode_typed_preserves(&artifact)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
    #[serde(rename = "vein-mneme-seam-record-v1")]
    struct SampleMnemeSeamRecord {
        schema_version: String,
        source_path: String,
        source_blake3: String,
        symbol: String,
        span: FunctionAddressSpan,
    }

    #[test]
    fn kamacite_core_manifest_has_zero_io_crate_dependencies() {
        const CORE_MANIFEST: &str = include_str!("../../Cargo.toml");
        for forbidden_dep in [
            "tokio",
            "reqwest",
            "rustix",
            "nix",
            "tempfile",
            "async-std",
            "mio",
        ] {
            assert!(
                !CORE_MANIFEST.contains(forbidden_dep),
                "kamacite-core Cargo.toml must not depend on I/O crate `{forbidden_dep}`"
            );
        }
        assert!(
            CORE_MANIFEST.contains("preserves.workspace = true")
                || CORE_MANIFEST.contains("preserves = { workspace = true"),
            "kamacite-core Cargo.toml must inherit preserves from workspace"
        );
        assert!(
            CORE_MANIFEST.contains("blake3.workspace = true")
                || CORE_MANIFEST.contains("blake3 = { workspace = true"),
            "kamacite-core Cargo.toml must inherit blake3 from workspace"
        );
    }

    #[test]
    fn vein_preserves_record_encoding_is_deterministic_and_roundtrips() -> Result<(), String> {
        let envelope = VeinSourceEnvelope::from_bytes(
            "crates/example/src/lib.rs",
            "rust",
            b"pub fn add(a: u32, b: u32) -> u32 { a + b }\n",
        )
        .map_err(|error| error.to_string())?;
        let record = SampleMnemeSeamRecord {
            schema_version: "vein.mneme-seam-record.v1".to_string(),
            source_path: envelope.path.clone(),
            source_blake3: envelope.source_identity.hex.as_str().to_string(),
            symbol: "example::add".to_string(),
            span: FunctionAddressSpan {
                source_key: "crates/example/src/lib.rs".to_string(),
                start_byte: 0,
                end_byte: 44,
            },
        };

        let first = encode_vein_preserves_record(
            "vein.mneme-seam-record.v1",
            "vein-mneme-seam-record-v1",
            IdentityDomain::Receipt,
            &record,
        )
        .map_err(|error| error.to_string())?;
        let second = encode_vein_preserves_record(
            "vein.mneme-seam-record.v1",
            "vein-mneme-seam-record-v1",
            IdentityDomain::Receipt,
            &record,
        )
        .map_err(|error| error.to_string())?;

        assert_eq!(first, second);
        assert_eq!(first.canonical_codec, PRESERVES_CANONICAL_CODEC);
        assert_eq!(
            first.record_identity,
            compute_identity(IdentityDomain::Receipt, &first.packed_bytes)
        );

        let decoded: SampleMnemeSeamRecord = decode_vein_preserves_record(
            "vein.mneme-seam-record.v1",
            "vein-mneme-seam-record-v1",
            &first.packed_bytes,
        )
        .map_err(|error| error.to_string())?;
        assert_eq!(decoded, record);

        let chain_input = EvidenceChainEnvelopeInput {
            evidence_kind: EvidenceKind::FunctionAddress,
            policy_hash: compute_identity(IdentityDomain::Receipt, b"vein-policy-v1"),
            profile_hash: compute_identity(IdentityDomain::Receipt, b"vein-profile-v1"),
            parent_links: vec![EvidenceChainParentLink {
                domain: ParentLinkDomain::SourceRoot,
                identity: envelope.source_identity,
            }],
            profile_payload_roots: vec![EvidenceChainProfileRoot {
                evidence_kind: EvidenceKind::FunctionAddress,
                schema_version: FUNCTION_ADDRESS_RECEIPT_SCHEMA_VERSION.to_string(),
                root_identity: compute_identity(IdentityDomain::EvidenceChain, &first.packed_bytes),
            }],
            projections: Vec::new(),
            non_claims: vec![
                "not release eligibility".to_string(),
                "not verifier soundness".to_string(),
            ],
        };
        let chain = build_evidence_chain_envelope(&chain_input)
            .map_err(|diagnostics| format!("evidence chain rejected: {diagnostics:?}"))?;
        let bytes_first =
            evidence_chain_canonical_bytes(&chain_input).map_err(|error| error.to_string())?;
        let bytes_second =
            evidence_chain_canonical_bytes(&chain_input).map_err(|error| error.to_string())?;
        assert_eq!(bytes_first, bytes_second);
        assert_eq!(
            chain.envelope_identity.to_wire(),
            compute_identity(IdentityDomain::EvidenceChain, &bytes_first)
        );
        Ok(())
    }
}
